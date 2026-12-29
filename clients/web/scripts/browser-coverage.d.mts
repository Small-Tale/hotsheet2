export declare const BROWSER_COVERAGE_ENV: 'HOTSHEET_BROWSER_COVERAGE';
export declare const BROWSER_COVERAGE_DIR_ENV: 'HOTSHEET_BROWSER_COVERAGE_DIR';
export declare const WEB_COVERAGE_INCLUDE: string[];
export declare const WEB_COVERAGE_EXCLUDE: string[];
export declare function browserCoverageEnabled(env: NodeJS.ProcessEnv): boolean;
export declare function browserCoverageDirectory(env: NodeJS.ProcessEnv, packageRoot: string): string;
export declare function isWebCoverageSource(path: string): boolean;
export declare function moduleSourcePath(url: string): string | undefined;
export declare function sourceHash(source: string): string;
export declare function coverageKey(path: string, hash: string): string;
export declare function parseCoverageKey(key: string): { path: string; hash: string } | undefined;
export declare function compactPageCoverage(
  entries: ReadonlyArray<{ url: string; scriptId: string; source?: string; functions: unknown[] }>,
): { result: Array<{ scriptId: string; url: string; functions: unknown[] }>; sources: Map<string, string> };
export declare function inlineSourceMap(code: string): unknown;
export declare function inventorySources(packageRoot: string): string[];
interface CoverageTotal {
  pct: number;
  covered: number;
  total: number;
}
export declare function formatCoverageSummary(summary: {
  lines: CoverageTotal;
  branches: CoverageTotal;
  functions: CoverageTotal;
  statements: CoverageTotal;
}): string;
