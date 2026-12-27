export declare function pathKey(env: Record<string, string | undefined>): string;
export declare function aiFreePathEnv(
  env?: Record<string, string | undefined>,
  platform?: NodeJS.Platform,
  exists?: (path: string) => boolean,
): Record<string, string>;
