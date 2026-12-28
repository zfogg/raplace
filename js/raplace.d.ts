export const DEFAULT_REPO: string;
export const DEFAULT_VERSION: string;

export interface PlatformSpec {
  key: string;
  archiveExt: "tar.gz" | "zip";
  binName: "raplace" | "raplace.exe";
}

export interface ResolvedBinary {
  path: string;
  version: string;
}

export interface ReleaseManifest {
  repo: string;
  version: string;
  sha256: Record<string, string>;
}

export interface ProjectSpec {
  outputs?: string[];
  configureDepends?: string[];
  snapshots?: Record<string, string[]>;
}

export interface ResolveBinaryOptions {
  root?: string;
  repo?: string;
  version?: string;
  sha256?: Record<string, string>;
  manifestPath?: string;
  cacheDir?: string;
  packageDir?: string | null;
  executable?: string;
  noDownload?: boolean;
  ignoreInstalled?: boolean;
  env?: NodeJS.ProcessEnv;
}

export interface RenderOptions extends ResolveBinaryOptions {
  binary?: string | ResolvedBinary;
  outputDir?: string;
  cacheBaseDir?: string;
  renderCacheDir?: string;
  cacheFile?: string;
  configTypes?: string;
  configFile?: string;
  configDir?: string;
  envFiles?: string[];
  encoding?: "utf8" | "ascii" | "binary";
  jobs?: number;
  verifyContent?: boolean;
  allowOverwrite?: boolean;
  check?: boolean;
  manifest?: string;
  extraArgs?: string[];
  stdio?: "inherit" | "pipe" | "ignore";
}

export interface PublishSnapshotsOptions {
  root?: string;
  generatedDir: string;
  files: string[];
  check?: boolean;
}

export interface PublishSnapshotsResult {
  stale: string[];
  updated: string[];
}

export interface SyncSnapshotsOptions extends RenderOptions {
  scope?: string;
  specPath?: string;
}

export interface SyncSnapshotsResult extends PublishSnapshotsResult {
  binary: string;
  outputDir: string;
}

export function compareSemver(a: string, b: string): number;
export function platformSpec(platform?: NodeJS.Platform, arch?: string): PlatformSpec;
export function checkBinary(
  executable: string,
  minVersion?: string,
  env?: NodeJS.ProcessEnv,
): ResolvedBinary | null;
export function loadReleaseManifest(root?: string, manifestPath?: string): ReleaseManifest;
export function loadProjectSpec(root?: string, specPath?: string): ProjectSpec;
export function defaultCacheDir(root?: string, env?: NodeJS.ProcessEnv): string;
export function resolveBinary(options?: ResolveBinaryOptions): Promise<ResolvedBinary>;
export function render(options?: RenderOptions): Promise<{ binary: string; outputDir: string }>;
export function snapshotFiles(spec: ProjectSpec, scope?: string): string[];
export function publishSnapshots(options: PublishSnapshotsOptions): PublishSnapshotsResult;
export function syncSnapshots(options?: SyncSnapshotsOptions): Promise<SyncSnapshotsResult>;
export function runCli(argv?: string[]): Promise<void>;
