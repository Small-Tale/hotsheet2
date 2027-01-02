// Synthetic source metadata shared by release tests; never reads a real checkout.
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join } from 'node:path';

export function releaseFixture(t) {
  const root = mkdtempSync(join(tmpdir(), 'hs2-release-version-'));
  t.after(() => rmSync(root, { recursive: true, force: true }));
  const write = (path, value) => { mkdirSync(dirname(join(root, path)), { recursive: true }); writeFileSync(join(root, path), typeof value === 'string' ? value : `${JSON.stringify(value, null, 2)}\n`); };
  write('release.json', { version: '2.0.0', repository: 'Small-Tale/hotsheet2', branch: 'main', targets: ['macos-arm64', 'linux-x86_64', 'linux-arm64'] });
  for (const directory of ['', 'clients/web/', 'migrator/']) {
    const name = `${directory || 'root'}synthetic`;
    write(`${directory}package.json`, { name, version: '0.0.0', dependencies: { example: '1.0.0' } });
    write(`${directory}package-lock.json`, { name, version: '0.0.0', lockfileVersion: 3, packages: { '': { name, version: '0.0.0' }, 'node_modules/example': { version: '1.0.0', integrity: 'synthetic' } } });
  }
  write('Cargo.toml', '[workspace]\nmembers = ["crates/synthetic"]\n\n[workspace.package]\nversion = "0.0.0"\nedition = "2024"\n\n[workspace.dependencies]\nexample = "1"\n');
  write('crates/synthetic/Cargo.toml', '[package]\nname = "synthetic"\nversion.workspace = true\n');
  write('Cargo.lock', 'version = 4\n\n[[package]]\nname = "synthetic"\nversion = "0.0.0"\n\n[[package]]\nname = "example"\nversion = "1.0.0"\nsource = "registry+synthetic"\nchecksum = "untouched"\n');
  write('clients/web/src-tauri/Cargo.toml', '[package]\nname = "synthetic-desktop"\nversion = "0.1.0"\n');
  write('clients/web/src-tauri/Cargo.lock', 'version = 4\n\n[[package]]\nname = "synthetic-desktop"\nversion = "0.1.0"\n');
  write('clients/web/src-tauri/tauri.conf.json', { version: '0.1.0', bundle: { macOS: { minimumSystemVersion: '12.0' } } });
  return { root, write, read: (path) => readFileSync(join(root, path), 'utf8') };
}
