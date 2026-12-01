import { describe, expect, it } from 'vitest';

import { HOST_FEATURES_ENVIRONMENT, isUxDemoPath, parseHostFeatures } from './host-features';

const features = (argv: string[], environment: Record<string, string | undefined> = {}) => [
  ...parseHostFeatures(argv, environment),
];

describe('legacy host feature options (HS2-ZF70Y9, HS2-EF4BGZ)', () => {
  it('records no explicit legacy options by default and ignores other arguments', () => {
    expect(features([])).toEqual([]);
    expect(features(['--host', '127.0.0.1', '--port', '0'])).toEqual([]);
    expect(features([], { [HOST_FEATURES_ENVIRONMENT]: '' })).toEqual([]);
    expect(features([], { [HOST_FEATURES_ENVIRONMENT]: '  ' })).toEqual([]);
  });

  it('accepts every flag spelling, repeated, alongside other arguments', () => {
    expect(features(['--feature', 'ux-demo'])).toEqual(['ux-demo']);
    expect(features(['--feature=ux-demo'])).toEqual(['ux-demo']);
    expect(features(['--feature:ux-demo'])).toEqual(['ux-demo']);
    expect(features(['--port', '0', '--feature:UX-Demo', '--feature', 'ux-demo', '--host', 'localhost'])).toEqual([
      'ux-demo',
    ]);
    expect(features(['--feature', 'ux-demo,ux-demo'])).toEqual(['ux-demo']);
  });

  it('reads the environment list and merges it with the flags', () => {
    expect(features([], { [HOST_FEATURES_ENVIRONMENT]: 'ux-demo' })).toEqual(['ux-demo']);
    expect(features([], { [HOST_FEATURES_ENVIRONMENT]: ' ux-demo , ' })).toEqual(['ux-demo']);
    expect(features(['--feature', 'ux-demo'], { [HOST_FEATURES_ENVIRONMENT]: 'ux-demo' })).toEqual(['ux-demo']);
  });

  it('rejects an unknown or missing feature name instead of ignoring it', () => {
    expect(() => features(['--feature', 'ux-dmeo'])).toThrow('Unknown Hot Sheet feature "ux-dmeo" in --feature');
    expect(() => features(['--feature:nope'])).toThrow('Unknown Hot Sheet feature "nope" in --feature:nope');
    expect(() => features([], { [HOST_FEATURES_ENVIRONMENT]: 'ux-demo,nope' })).toThrow(
      `Unknown Hot Sheet feature "nope" in ${HOST_FEATURES_ENVIRONMENT}`,
    );
    expect(() => features(['--feature'])).toThrow('--feature needs a feature name. Known features: ux-demo.');
    expect(() => features(['--feature', '--port', '0'])).toThrow('--feature needs a feature name');
    expect(() => features(['--feature='])).toThrow('--feature= names no feature');
    expect(() => features(['--feature:,'])).toThrow('--feature:, names no feature');
  });

  it('matches only the catalog route', () => {
    for (const path of ['/ux-demo', '/ux-demo/', '/ux-demo/anything']) expect(isUxDemoPath(path)).toBe(true);
    for (const path of ['/', '/ux-demos', '/ux-demo.html', '/settings/ux-demo', '/UX-DEMO'])
      expect(isUxDemoPath(path)).toBe(false);
  });
});
