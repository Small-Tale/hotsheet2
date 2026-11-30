import { resolve } from 'node:path';

import { nonBlank } from './non-blank.mjs';

/** Cargo builds from the checkout root, even when the caller runs in a web snapshot. */
export function cargoTargetDirectory(root, environment = process.env) {
  return resolve(root, nonBlank(environment.CARGO_TARGET_DIR) ?? 'target');
}

export function cargoExecutableName(name, platform = process.platform) {
  return `${name}${platform === 'win32' ? '.exe' : ''}`;
}

export function cargoDebugBinary(root, name, environment = process.env, platform = process.platform) {
  return resolve(cargoTargetDirectory(root, environment), 'debug', cargoExecutableName(name, platform));
}
