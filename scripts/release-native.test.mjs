import assert from 'node:assert/strict';
import test from 'node:test';
import { APPLE_RELEASE_IDENTITY, binaryArchitecture, nativeAcceptanceTemplate, nativePrepareInvocation, nativeReleasePlan, notarizeReleaseDmg, verifyAppleDeveloperId } from './release-native.mjs';
import { ROOT_TEST_OPTIONS } from './root-test-options.mjs';

test('HS2-5KDGMJ Apple signer verification passes an inline requirement and preserves rejection', ROOT_TEST_OPTIONS, () => {
  for (const path of ['Synthetic Hot Sheet.app', 'runtime/bin/hotsheet-cli']) {
    let calls = 0;
    verifyAppleDeveloperId(path, (file, args, options) => {
      calls += 1;
      assert.equal(file, 'codesign');
      assert.deepEqual(args.slice(0, 2), ['--verify', '--strict']);
      assert.equal(args.length, 4);
      assert.equal(args[2], '-R=anchor apple generic and certificate leaf[subject.OU] = "5S45RN2WP9" and certificate leaf[field.1.2.840.113635.100.6.1.13] exists');
      assert.equal(args[3], path, 'paths with spaces remain one argument');
      assert.equal(options.stdio, 'inherit');
    });
    assert.equal(calls, 1);
    const rejected = new Error('Synthetic wrong publisher');
    assert.throws(() => verifyAppleDeveloperId(path, () => { throw rejected; }), (error) => error === rejected);
  }
});

test('HS2-Y17V12 Windows preparation launches npm through Node or the command interpreter', ROOT_TEST_OPTIONS, () => {
  assert.deepEqual(nativePrepareInvocation('linux', {}), { file: 'npm', args: ['run', 'desktop:prepare'] });
  assert.deepEqual(nativePrepareInvocation('win32', { npm_execpath: 'npm-cli.js' }, 'node.exe'), { file: 'node.exe', args: ['npm-cli.js', 'run', 'desktop:prepare'] });
  assert.deepEqual(nativePrepareInvocation('win32', {}), { file: 'cmd.exe', args: ['/d', '/s', '/c', 'npm.cmd run desktop:prepare'] });
});

test('HS2-Y17V12 final DMG notarization must be accepted before stapling and verification', ROOT_TEST_OPTIONS, () => {
  const environment = { APPLE_API_KEY_PATH: 'synthetic.p8', APPLE_API_KEY: 'synthetic-key', APPLE_API_ISSUER: 'synthetic-issuer' };
  const id = 'aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee';
  const calls = [];
  const run = (file, args) => { calls.push([file, ...args]); return JSON.stringify({ status: 'Accepted', id }); };
  assert.equal(notarizeReleaseDmg('synthetic.dmg', environment, run), id);
  assert.deepEqual(calls.map((call) => call.slice(1, 3)), [['notarytool', 'submit'], ['stapler', 'staple'], ['stapler', 'validate']]);
  assert.ok(calls[0].includes('synthetic.p8'));
  for (const result of [{ status: 'Invalid', id }, { status: 'In Progress', id }, { status: 'Accepted' }]) {
    let count = 0;
    assert.throws(() => notarizeReleaseDmg('synthetic.dmg', environment, () => { count += 1; return JSON.stringify(result); }), /not accepted/);
    assert.equal(count, 1, 'a rejected or unfinished submission cannot be stapled');
  }
  assert.throws(() => notarizeReleaseDmg('synthetic.dmg', environment, (_file, args) => { if (args[0] === 'stapler') throw new Error('Synthetic staple failure'); return JSON.stringify({ status: 'Accepted', id }); }), /staple failure/);
});

test('HS2-Y17V12 native release plans require the selected signer and preserve beta upgrade ordering', ROOT_TEST_OPTIONS, () => {
  const environment = { APPLE_SIGNING_IDENTITY: APPLE_RELEASE_IDENTITY, APPLE_API_KEY: 'synthetic', APPLE_API_ISSUER: 'synthetic', APPLE_API_KEY_PATH: 'synthetic' };
  const mac = nativeReleasePlan('2.0.0-beta.2', { platform: 'darwin', arch: 'arm64', environment });
  assert.equal(mac.bundle, 'dmg'); assert.equal(mac.tauriVersion, '2.0.0'); assert.equal(mac.bundleVersion, '2.0.2');
  assert.throws(() => nativeReleasePlan('2.0.0', { platform: 'darwin', arch: 'arm64', environment: {} }), /Small Tale/);
  assert.throws(() => nativeReleasePlan('2.0.0', { platform: 'darwin', arch: 'arm64', environment: { APPLE_SIGNING_IDENTITY: APPLE_RELEASE_IDENTITY } }), /notarization/);
  assert.throws(() => nativeReleasePlan('2.0.0', { platform: 'darwin', arch: 'x64', environment }), /five supported/);
  for (const arch of ['x64', 'arm64']) {
    assert.throws(() => nativeReleasePlan('2.0.0', { platform: 'win32', arch }), /Windows signing/);
    const windows = nativeReleasePlan('2.0.0-beta.2', { platform: 'win32', arch, config: { windowsCertificateThumbprint: 'A'.repeat(40) } });
    assert.equal(windows.bundle, 'nsis'); assert.equal(windows.tauriVersion, '2.0.0-beta.2+2');
    assert.equal(nativeReleasePlan('2.0.0', { platform: 'win32', arch, config: { windowsCertificateThumbprint: 'A'.repeat(40) } }).tauriVersion, '2.0.0+999');
    assert.equal(nativeReleasePlan('2.0.0-beta.2', { platform: 'linux', arch }).tauriVersion, '2.0.0-beta.2');
  }
  const proof = nativeAcceptanceTemplate(mac, 'a'.repeat(40));
  assert.ok(Object.values(proof.checks).every((value) => value === 'pending'), 'preparation never invents install or signing evidence');
  assert.deepEqual(proof.evidence, []);
});

test('HS2-Y17V12 architecture inspection recognizes all target headers and rejects other bytes', ROOT_TEST_OPTIONS, () => {
  const mach = Buffer.alloc(256); mach.writeUInt32LE(0xfeedfacf); mach.writeUInt32LE(0x100000c, 4);
  assert.deepEqual(binaryArchitecture(mach), { os: 'macos', arch: 'arm64' });
  for (const [machine, arch] of [[183, 'arm64'], [62, 'x86_64']]) {
    const elf = Buffer.alloc(256); Buffer.from([0x7f, 0x45, 0x4c, 0x46, 2, 1]).copy(elf); elf.writeUInt16LE(machine, 18);
    assert.deepEqual(binaryArchitecture(elf), { os: 'linux', arch });
  }
  for (const [machine, arch] of [[0xaa64, 'arm64'], [0x8664, 'x86_64']]) {
    const pe = Buffer.alloc(256); pe.write('MZ'); pe.writeUInt32LE(128, 60); pe.write('PE\0\0', 128); pe.writeUInt16LE(machine, 132);
    assert.deepEqual(binaryArchitecture(pe), { os: 'windows', arch });
    pe.writeUInt32LE(0xffffffff, 60); assert.throws(() => binaryArchitecture(pe), /malformed/);
  }
  assert.throws(() => binaryArchitecture(Buffer.alloc(10)), /truncated/);
  assert.throws(() => binaryArchitecture(Buffer.alloc(256)), /malformed/);
});
