import { execFile, spawn } from 'node:child_process';
import { once } from 'node:events';
import { existsSync } from 'node:fs';
import { mkdir, mkdtemp, readdir, readFile, rm } from 'node:fs/promises';
import http from 'node:http';
import https from 'node:https';
import type { AddressInfo } from 'node:net';
import net from 'node:net';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import tls from 'node:tls';
import { fileURLToPath } from 'node:url';
import { promisify } from 'node:util';

import { expect, type Page, test } from '@playwright/test';

import { withoutGitRepositoryEnv } from '../scripts/repository-env.mjs';
import { defined } from '../src/test-defined';
import { openDemoProject } from './mobile-project-fixture';

const execute = promisify(execFile);
const NAME = 'synthetic-browser';

interface Identity {
  cert: string;
  key: string;
}

/**
 * HS2-9RNVS5: an isolated store with mTLS material, one synthetic device certificate and a real
 * `hotsheet-server` serving only the mTLS listener. The device routes answer a real client
 * certificate handshake; the host approves with the fixture CLI, which writes the same files the
 * running server reads. No customer content: every name is synthetic.
 */
async function mtlsSite() {
  const repo = fileURLToPath(new URL('../../../', import.meta.url)),
    target = resolve(repo, process.env.CARGO_TARGET_DIR ?? 'target'),
    suffix = process.platform === 'win32' ? '.exe' : '',
    cli = process.env.HOTSHEET_TEST_CLI_BIN ?? resolve(target, `debug/hotsheet-cli${suffix}`),
    binary = process.env.HOTSHEET_TEST_SERVER_BIN ?? resolve(target, `debug/hotsheet-server${suffix}`);
  if (!existsSync(cli) || !existsSync(binary))
    throw new Error('Build the isolated browser test binaries with npm run test:e2e.');
  const directory = await mkdtemp(resolve(tmpdir(), 'hotsheet-browser-cert-')),
    store = resolve(directory, 'tickets'),
    root = resolve(directory, 'project'),
    env = {
      ...withoutGitRepositoryEnv(process.env),
      HOTSHEET_NO_AUTOCOMMIT: '1',
      GIT_AUTHOR_NAME: 'Hot Sheet browser test',
      GIT_AUTHOR_EMAIL: 'browser@example.invalid',
      GIT_COMMITTER_NAME: 'Hot Sheet browser test',
      GIT_COMMITTER_EMAIL: 'browser@example.invalid',
      HOTSHEET_TEST_REFUSE_HOST_LAUNCHERS: '1',
      ...(process.platform === 'win32' ? {} : { HOTSHEET_TEST_SERVER_OWNER_PID: String(process.pid) }),
      HOTSHEET_HOME: resolve(directory, 'home'),
    };
  await mkdir(root);
  const run = (...args: string[]) => execute(cli, args, { cwd: root, env, timeout: 60_000 });
  const cert = (...args: string[]) => run('-C', store, 'cert', ...args);
  await run('--test-fixture-credentials', 'init', '--standalone', '--at', store, '--prefix', 'HS2');
  await cert('init');
  const bundleFile = join(directory, 'device.json');
  await cert('issue', NAME, '--bundle', bundleFile);
  const bundle = JSON.parse(await readFile(bundleFile, 'utf8')) as {
    credentials: { client_certificate_pem: string; client_key_pem: string; ca_pem: string };
  };
  await rm(bundleFile);
  const [project] = await readdir(join(env.HOTSHEET_HOME, 'tls'));
  const material = join(env.HOTSHEET_HOME, 'tls', defined(project));
  const child = spawn(
    binary,
    [
      '-C',
      store,
      '--bind',
      '127.0.0.1:0',
      '--secret',
      'isolated-browser-cert-test',
      '--remote-transport',
      'mtls',
      '--no-terminal-broker',
      '--exit-on-stdin-eof',
    ],
    { cwd: root, env, stdio: ['pipe', 'pipe', 'pipe'] },
  );
  let output = '';
  const stop = async () => {
    if (child.pid && child.exitCode === null && child.signalCode === null) {
      const exited = once(child, 'exit');
      child.kill('SIGTERM');
      await exited;
    }
    await rm(directory, { recursive: true, force: true, maxRetries: 5 });
  };
  try {
    const url = await new Promise<string>((ready, reject) => {
      const timer = setTimeout(() => {
          reject(new Error(`mTLS server did not start: ${output}`));
        }, 20_000),
        inspect = (chunk: Buffer) => {
          output = `${output}${chunk.toString()}`.slice(-16_384);
          const address = /listening on (https:\/\/127\.0\.0\.1:\d+)/.exec(output)?.[1];
          if (address) {
            clearTimeout(timer);
            ready(address);
          }
        };
      child.stdout.on('data', inspect);
      child.stderr.on('data', inspect);
      child.once('exit', () => {
        clearTimeout(timer);
        reject(new Error(`mTLS server stopped: ${output}`));
      });
    });
    const port = Number(new URL(url).port);
    const ca = bundle.credentials.ca_pem;
    /** One request over a fresh mTLS handshake presenting `identity`. */
    const device = (identity: Identity, method: string, path: string) =>
      new Promise<{ status: number; headers: http.IncomingHttpHeaders; body: string }>((done, fail) => {
        const request = https.request(
          {
            host: '127.0.0.1',
            port,
            method,
            path,
            ...identity,
            ca,
            agent: false,
            // The CA is verified; the host leaf names the machine, not this loopback address.
            checkServerIdentity: () => undefined,
            headers: { 'content-length': '0' },
          },
          (response) => {
            const chunks: Buffer[] = [];
            response.on('data', (chunk: Buffer) => chunks.push(chunk));
            response.on('end', () => {
              done({
                status: response.statusCode ?? 0,
                headers: response.headers,
                body: Buffer.concat(chunks).toString('utf8'),
              });
            });
          },
        );
        request.once('error', fail);
        request.end();
      });
    return {
      device,
      old: { cert: bundle.credentials.client_certificate_pem, key: bundle.credentials.client_key_pem },
      ca,
      serverIdentity: {
        cert: await readFile(join(material, 'server.crt'), 'utf8'),
        key: await readFile(join(material, 'server.key'), 'utf8'),
      },
      /** The host's Renew Certificate, headless. */
      approve: () => cert('renew', NAME),
      stop,
    };
  } catch (error) {
    await stop();
    throw error;
  }
}

type Site = Awaited<ReturnType<typeof mtlsSite>>;

/**
 * The page's own origin over HTTPS, as a page served from the mTLS origin is: the web client comes
 * from the shared Vite server, and this browser's device requests (`/cert-renewal…`) reach the real
 * mTLS listener over a handshake presenting the device certificate in `identity`, which stands in
 * for the system certificate store. Every device answer passes through unchanged.
 */
async function httpsOrigin(appBase: string, site: Site, identity: { current: Identity }) {
  const app = new URL(appBase);
  const devicePaths: string[] = [];
  const server = https.createServer(site.serverIdentity, (incoming, outgoing) => {
    const path = incoming.url ?? '/';
    if (path.startsWith('/cert-renewal')) {
      devicePaths.push(`${incoming.method ?? 'GET'} ${path}`);
      incoming.resume();
      site.device(identity.current, incoming.method ?? 'GET', path).then(
        (answer) => {
          outgoing.writeHead(answer.status, answer.headers);
          outgoing.end(answer.body);
        },
        () => {
          outgoing.writeHead(502).end();
        },
      );
      return;
    }
    const upstream = http.request(
      {
        host: app.hostname,
        port: app.port,
        method: incoming.method,
        path,
        headers: { ...incoming.headers, host: app.host },
      },
      (answer) => {
        outgoing.writeHead(answer.statusCode ?? 502, answer.headers);
        answer.pipe(outgoing);
      },
    );
    upstream.once('error', () => {
      if (!outgoing.headersSent) outgoing.writeHead(502);
      outgoing.end();
    });
    incoming.pipe(upstream);
  });
  // Vite's module and HMR sockets pass straight through.
  server.on('upgrade', (incoming: http.IncomingMessage, socket: net.Socket, head: Buffer) => {
    const upstream = net.connect(Number(app.port), app.hostname, () => {
      const lines = [`${incoming.method ?? 'GET'} ${incoming.url ?? '/'} HTTP/1.1`];
      for (let index = 0; index < incoming.rawHeaders.length; index += 2)
        lines.push(`${defined(incoming.rawHeaders[index])}: ${defined(incoming.rawHeaders[index + 1])}`);
      upstream.write(`${lines.join('\r\n')}\r\n\r\n`);
      upstream.write(head);
      upstream.pipe(socket);
      socket.pipe(upstream);
    });
    upstream.once('error', () => socket.destroy());
    socket.once('error', () => upstream.destroy());
  });
  server.listen(0, '127.0.0.1');
  await once(server, 'listening');
  const { port } = server.address() as AddressInfo;
  return {
    url: `https://127.0.0.1:${String(port)}`,
    devicePaths,
    close: () =>
      new Promise<void>((done) => {
        server.closeAllConnections();
        server.close(() => {
          done();
        });
      }),
  };
}

const banner = (page: Page) => page.locator('[data-component="device-certificate-banner"]');
/** The banner's stage, on its StateBanner root. */
const stage = (page: Page) => banner(page).locator('[data-device-certificate-stage]');
const dialog = (page: Page) => page.getByRole('dialog', { name: 'Download Renewed Certificate' });

/** Reload the page: it reads its own certificate once, when it loads. */
async function reload(page: Page) {
  await page.reload();
  await expect(page.getByRole('tab', { name: /demo/ })).toBeVisible();
}

test('HS2-9RNVS5 a browser collects its renewed certificate once as a .p12 through a real mTLS handshake', async ({
  browser,
  baseURL,
}) => {
  test.setTimeout(180_000);
  const site = await mtlsSite();
  const identity = { current: site.old };
  const origin = await httpsOrigin(defined(baseURL), site, identity);
  const context = await browser.newContext({
    baseURL: origin.url,
    ignoreHTTPSErrors: true,
    acceptDownloads: true,
    viewport: { width: 1440, height: 900 },
  });
  const page = await context.newPage();
  try {
    // A fresh certificate is outside its reminder days: one read, and no banner.
    await openDemoProject(page);
    await expect(page.getByRole('tab', { name: /demo/ })).toBeVisible();
    await expect.poll(() => origin.devicePaths).toContain('GET /cert-renewal');
    await expect(banner(page)).toHaveCount(0);

    // The device asked earlier (for example before its reminder was dismissed): the banner says the
    // host approves it, with nothing to click here.
    expect((await site.device(site.old, 'POST', '/cert-renewal')).status).toBe(202);
    await reload(page);
    await expect(stage(page)).toHaveAttribute('data-device-certificate-stage', 'requested');
    await expect(banner(page)).toContainText('Certificate renewal requested');
    await expect(banner(page)).toContainText('App Settings → Devices');
    await expect(banner(page).getByRole('button')).toHaveCount(0);

    // The host approves; the next load offers the download.
    await site.approve();
    await reload(page);
    await expect(stage(page)).toHaveAttribute('data-device-certificate-stage', 'ready');
    await expect(banner(page)).toContainText(NAME);
    await banner(page).getByRole('button', { name: 'Download Renewed Certificate…' }).click();
    await expect(dialog(page)).toBeVisible();
    await expect(dialog(page)).toContainText(`${NAME}-renewal.p12`);
    await expect(dialog(page).locator('[data-renewal-passphrase]')).toHaveCount(0);

    // The one download: the server's archive, saved under its own name, and the passphrase shown
    // once in the dialog only.
    const downloading = page.waitForEvent('download');
    await dialog(page).getByRole('button', { name: 'Download', exact: true }).click();
    const download = await downloading;
    expect(download.suggestedFilename()).toBe(`${NAME}-renewal.p12`);
    const archive = await readFile(await download.path());
    const field = dialog(page).getByRole('textbox', { name: 'Passphrase' });
    await expect(field).toBeVisible();
    await expect(field).toHaveJSProperty('readOnly', true);
    const passphrase = await field.inputValue();
    expect(passphrase).toMatch(/^[a-z0-9]{4}(?:-[a-z0-9]{4}){5}$/);
    await expect(dialog(page)).toContainText('restart the browser');
    expect(origin.devicePaths).toContain('POST /cert-renewal/fetch-p12');
    // The archive opens with that passphrase only, and holds the renewed identity.
    expect(() => tls.createSecureContext({ pfx: archive, passphrase })).not.toThrow();
    expect(() => tls.createSecureContext({ pfx: archive, passphrase: 'wrong passphrase' })).toThrow();
    // The passphrase never reaches the banner, a toast or the page outside the dialog.
    await expect(stage(page)).toHaveAttribute('data-device-certificate-stage', 'downloaded');
    await expect(banner(page)).not.toContainText(passphrase);

    await dialog(page).getByRole('button', { name: 'Done' }).click();
    await expect(dialog(page)).toBeHidden();
    expect(await page.content()).not.toContain(passphrase);

    // One-time: the server refuses a repeat, and a reload says what to do instead of offering it.
    const repeat = await site.device(site.old, 'POST', '/cert-renewal/fetch-p12');
    expect(repeat.status).toBe(409);
    expect(JSON.parse(repeat.body)).toMatchObject({ code: 'already_collected' });
    await reload(page);
    await expect(stage(page)).toHaveAttribute('data-device-certificate-stage', 'downloaded');
    await expect(banner(page)).toContainText('Import the renewed certificate');
    await expect(banner(page).getByRole('button')).toHaveCount(0);

    // The host renews again (the downloaded, unused certificate is revoked), and this time a desktop
    // binding's PEM fetch takes the key before the page downloads: the dialog shows the refusal.
    await site.approve();
    await reload(page);
    await expect(stage(page)).toHaveAttribute('data-device-certificate-stage', 'ready');
    const pem = await site.device(site.old, 'POST', '/cert-renewal/fetch');
    expect(pem.status).toBe(200);
    await banner(page).getByRole('button', { name: 'Download Renewed Certificate…' }).click();
    await dialog(page).getByRole('button', { name: 'Download', exact: true }).click();
    await expect(dialog(page).getByRole('alert')).toContainText('already downloaded');
    await expect(dialog(page).getByRole('alert')).toContainText('renew the certificate again');
    await expect(dialog(page).locator('[data-renewal-passphrase]')).toHaveCount(0);
    await page.keyboard.press('Escape');
    await expect(dialog(page)).toBeHidden();

    // The first handshake with the renewed certificate retires the old one: the system store now
    // holds the new identity, and the old one no longer connects.
    const renewed = JSON.parse(pem.body) as { cert_pem: string; key_pem: string };
    identity.current = { cert: renewed.cert_pem, key: renewed.key_pem };
    await reload(page);
    await expect(banner(page)).toHaveCount(0);
    await expect(site.device(site.old, 'GET', '/cert-renewal')).rejects.toThrow();
  } finally {
    await context.close();
    await origin.close();
    await site.stop();
  }
});
