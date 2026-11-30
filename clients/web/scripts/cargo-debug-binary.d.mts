export declare function cargoExecutableName(name: string, platform?: NodeJS.Platform): string;

export declare function cargoDebugBinary(
  root: string,
  name: string,
  environment?: Readonly<NodeJS.ProcessEnv>,
  platform?: NodeJS.Platform,
): string;
