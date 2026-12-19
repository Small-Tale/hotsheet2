/** The host accepts the former opt-in as a compatibility option (HS2-EF4BGZ). */
export const HOST_FEATURES = ['ux-demo'] as const;
export type HostFeature = (typeof HOST_FEATURES)[number];

/** The environment equivalent of `--feature`, a comma- or whitespace-separated list. */
export const HOST_FEATURES_ENVIRONMENT = 'HOTSHEET_FEATURES';

const FEATURE_FLAG = '--feature';

function isHostFeature(name: string): name is HostFeature {
  return (HOST_FEATURES as readonly string[]).includes(name);
}

function featureNames(list: string, source: string): HostFeature[] {
  const names = list.split(/[\s,]+/u).filter((name) => name !== '');
  if (names.length === 0) throw new Error(`${source} names no feature. Known features: ${HOST_FEATURES.join(', ')}.`);
  return names.map((name) => {
    const normalized = name.toLowerCase();
    if (!isHostFeature(normalized))
      throw new Error(`Unknown Hot Sheet feature "${name}" in ${source}. Known features: ${HOST_FEATURES.join(', ')}.`);
    return normalized;
  });
}

/**
 * The compatibility feature names requested in host arguments (`process.argv.slice(2)`) and environment.
 * Arguments other than `--feature` are ignored; they belong to the host's other options.
 */
export function parseHostFeatures(
  argv: readonly string[],
  environment: Readonly<Record<string, string | undefined>> = {},
): Set<HostFeature> {
  const features = new Set<HostFeature>();
  const fromEnvironment = environment[HOST_FEATURES_ENVIRONMENT];
  if (fromEnvironment !== undefined && fromEnvironment.trim() !== '')
    for (const name of featureNames(fromEnvironment, HOST_FEATURES_ENVIRONMENT)) features.add(name);
  for (let index = 0; index < argv.length; index += 1) {
    const argument = argv[index];
    if (argument === undefined) continue;
    let value: string | undefined;
    if (argument === FEATURE_FLAG) {
      value = argv.at(index + 1);
      if (value === undefined || value.startsWith('--'))
        throw new Error(`${FEATURE_FLAG} needs a feature name. Known features: ${HOST_FEATURES.join(', ')}.`);
      index += 1;
    } else if (argument.startsWith(`${FEATURE_FLAG}=`) || argument.startsWith(`${FEATURE_FLAG}:`)) {
      value = argument.slice(FEATURE_FLAG.length + 1);
    } else continue;
    for (const name of featureNames(value, argument)) features.add(name);
  }
  return features;
}

/** The `/ux-demo` catalog route, with or without a trailing path. A query string is not part of a path. */
export function isUxDemoPath(pathname: string): boolean {
  return /^\/ux-demo(?:\/|$)/u.test(pathname);
}
