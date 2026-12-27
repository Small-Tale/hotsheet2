import { mkdirSync, mkdtempSync, realpathSync, rmSync, symlinkSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, resolve } from 'node:path';
import { pathToFileURL } from 'node:url';

import { expect, it } from 'vitest';

import {
  packagedAiDrives,
  packagedClaimBackends,
  packagedNotifiers,
  packagedTicketSources,
} from './desktop-ticket-sources';

it('HS2-5P32MR derives the bundled root from the running bridge and its own Node', () => {
  const temp = mkdtempSync(resolve(realpathSync(tmpdir()), 'hs-package-'));
  try {
    const contents = resolve(temp, 'Hot Sheet 2.app/Contents');
    const bridge = resolve(contents, 'Resources/dist-host/local-host.mjs');
    const node = resolve(contents, 'MacOS/node');
    const outside = resolve(temp, 'node');
    const root = resolve(contents, 'Resources/ticket-sources');
    for (const file of [bridge, node, outside]) {
      mkdirSync(dirname(file), { recursive: true });
      writeFileSync(file, 'fixture');
    }
    const bridgeUrl = pathToFileURL(bridge).href;
    expect(packagedTicketSources(bridgeUrl, node, 'darwin')).toBeUndefined();
    mkdirSync(root);
    expect(packagedTicketSources(bridgeUrl, node, 'darwin')).toBe(root);
    expect(packagedTicketSources(bridgeUrl, outside, 'darwin')).toBeUndefined();
    expect(packagedTicketSources(pathToFileURL(outside).href, node, 'darwin')).toBeUndefined();
    expect(packagedTicketSources(bridgeUrl, node, 'linux')).toBeUndefined();
    rmSync(root, { recursive: true });
    symlinkSync(temp, root, 'junction');
    expect(packagedTicketSources(bridgeUrl, node, 'darwin')).toBeUndefined();
  } finally {
    rmSync(temp, { recursive: true, force: true });
  }
});

it('HS2-FDNC72 derives the packaged ai_drive root the same way, independently', () => {
  const temp = mkdtempSync(resolve(realpathSync(tmpdir()), 'hs-package-'));
  try {
    const contents = resolve(temp, 'Hot Sheet 2.app/Contents');
    const bridge = resolve(contents, 'Resources/dist-host/local-host.mjs');
    const node = resolve(contents, 'MacOS/node');
    const outside = resolve(temp, 'node');
    const drives = resolve(contents, 'Resources/ai-drives');
    for (const file of [bridge, node, outside]) {
      mkdirSync(dirname(file), { recursive: true });
      writeFileSync(file, 'fixture');
    }
    const bridgeUrl = pathToFileURL(bridge).href;
    mkdirSync(resolve(contents, 'Resources/ticket-sources'));
    expect(packagedAiDrives(bridgeUrl, node, 'darwin')).toBeUndefined();
    mkdirSync(drives);
    expect(packagedAiDrives(bridgeUrl, node, 'darwin')).toBe(drives);
    expect(packagedAiDrives(bridgeUrl, outside, 'darwin')).toBeUndefined();
    expect(packagedAiDrives(bridgeUrl, node, 'win32')).toBeUndefined();
    rmSync(drives, { recursive: true });
    symlinkSync(temp, drives, 'junction');
    expect(packagedAiDrives(bridgeUrl, node, 'darwin')).toBeUndefined();
  } finally {
    rmSync(temp, { recursive: true, force: true });
  }
});

it('HS2-4JVJEV derives the packaged notifier root the same way, independently', () => {
  const temp = mkdtempSync(resolve(realpathSync(tmpdir()), 'hs-package-'));
  try {
    const contents = resolve(temp, 'Hot Sheet 2.app/Contents');
    const bridge = resolve(contents, 'Resources/dist-host/local-host.mjs');
    const node = resolve(contents, 'MacOS/node');
    const outside = resolve(temp, 'node');
    const notifiers = resolve(contents, 'Resources/notifiers');
    for (const file of [bridge, node, outside]) {
      mkdirSync(dirname(file), { recursive: true });
      writeFileSync(file, 'fixture');
    }
    const bridgeUrl = pathToFileURL(bridge).href;
    mkdirSync(resolve(contents, 'Resources/ai-drives'));
    expect(packagedNotifiers(bridgeUrl, node, 'darwin')).toBeUndefined();
    mkdirSync(notifiers);
    expect(packagedNotifiers(bridgeUrl, node, 'darwin')).toBe(notifiers);
    expect(packagedNotifiers(bridgeUrl, outside, 'darwin')).toBeUndefined();
    expect(packagedNotifiers(bridgeUrl, node, 'win32')).toBeUndefined();
    rmSync(notifiers, { recursive: true });
    symlinkSync(temp, notifiers, 'junction');
    expect(packagedNotifiers(bridgeUrl, node, 'darwin')).toBeUndefined();
  } finally {
    rmSync(temp, { recursive: true, force: true });
  }
});

it('HS2-EPAEFN derives the packaged claim-backends root the same way, independently', () => {
  const temp = mkdtempSync(resolve(realpathSync(tmpdir()), 'hs-package-'));
  try {
    const contents = resolve(temp, 'Hot Sheet 2.app/Contents');
    const bridge = resolve(contents, 'Resources/dist-host/local-host.mjs');
    const node = resolve(contents, 'MacOS/node');
    const outside = resolve(temp, 'node');
    const claimBackends = resolve(contents, 'Resources/claim-backends');
    for (const file of [bridge, node, outside]) {
      mkdirSync(dirname(file), { recursive: true });
      writeFileSync(file, 'fixture');
    }
    const bridgeUrl = pathToFileURL(bridge).href;
    mkdirSync(resolve(contents, 'Resources/notifiers'));
    expect(packagedClaimBackends(bridgeUrl, node, 'darwin')).toBeUndefined();
    mkdirSync(claimBackends);
    expect(packagedClaimBackends(bridgeUrl, node, 'darwin')).toBe(claimBackends);
    expect(packagedClaimBackends(bridgeUrl, outside, 'darwin')).toBeUndefined();
    expect(packagedClaimBackends(bridgeUrl, node, 'win32')).toBeUndefined();
    rmSync(claimBackends, { recursive: true });
    symlinkSync(temp, claimBackends, 'junction');
    expect(packagedClaimBackends(bridgeUrl, node, 'darwin')).toBeUndefined();
  } finally {
    rmSync(temp, { recursive: true, force: true });
  }
});
