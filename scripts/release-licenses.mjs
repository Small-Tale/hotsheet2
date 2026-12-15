// HS2-Y17V12: inventory actual locked packages and their shipped license notices.
import { existsSync, readFileSync, readdirSync } from 'node:fs';
import { dirname, join } from 'node:path';

function notices(directory) {
  return readdirSync(directory, { withFileTypes: true }).filter((entry) => entry.isFile() && /^(?:licen[cs]e|copying|notice)(?:[._-].*)?$/i.test(entry.name)).map((entry) => ({ name: entry.name, text: readFileSync(join(directory, entry.name), 'utf8') }));
}

export function releaseLicenseInventory(root, cargoMetadata, desktopMetadata, nodeLicense) {
  if (!nodeLicense?.trim()) throw new Error('The bundled standalone Node license notice is required.');
  const packages = new Map();
  for (const metadata of [cargoMetadata, desktopMetadata]) {
    if (!Array.isArray(metadata?.packages)) throw new Error('Cargo metadata must include its package inventory.');
    for (const entry of metadata.packages) {
      const directory = dirname(entry.manifest_path);
      const files = notices(directory);
      if (entry.license_file && !files.some((file) => file.name === entry.license_file)) files.push({ name: 'declared-license-file', text: readFileSync(join(directory, entry.license_file), 'utf8') });
      packages.set(`cargo:${entry.name}@${entry.version}`, { ecosystem: 'cargo', name: entry.name, version: entry.version, license: entry.license ?? null, notices: files });
    }
  }
  for (const project of ['clients/web', 'migrator']) {
    const lock = JSON.parse(readFileSync(join(root, project, 'package-lock.json'), 'utf8'));
    for (const [location, entry] of Object.entries(lock.packages)) {
      if (!location || entry.dev || !location.startsWith('node_modules/')) continue;
      const directory = join(root, project, location);
      if (!existsSync(join(directory, 'package.json'))) {
        if (entry.optional) continue; // This native target did not ship the optional package.
        throw new Error(`Missing installed production package: ${project}/${location}`);
      }
      const manifest = JSON.parse(readFileSync(join(directory, 'package.json'), 'utf8'));
      packages.set(`npm:${manifest.name}@${manifest.version}`, { ecosystem: 'npm', name: manifest.name, version: manifest.version, license: manifest.license ?? entry.license ?? null, notices: notices(directory) });
    }
  }
  packages.set('runtime:node', { ecosystem: 'runtime', name: 'Node.js', version: null, license: 'MIT and bundled third-party notices', notices: [{ name: 'LICENSE', text: nodeLicense }] });
  const entries = [...packages.values()].sort((a, b) => `${a.ecosystem}:${a.name}@${a.version}`.localeCompare(`${b.ecosystem}:${b.name}@${b.version}`));
  return { schema: 1, packages: entries, review_required: entries.filter((entry) => !entry.license || !entry.notices.length).map((entry) => `${entry.ecosystem}:${entry.name}@${entry.version ?? 'bundled'}`), native_library_review: 'pending: confirm system/vendored native-library notices and distribution obligations for this target' };
}
