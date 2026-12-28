#!/usr/bin/env node
import { Buffer } from "node:buffer";
import { execFileSync, spawnSync } from "node:child_process";
import console from "node:console";
import { createHash } from "node:crypto";
import {
  chmodSync,
  copyFileSync,
  existsSync,
  mkdirSync,
  readFileSync,
  realpathSync,
  renameSync,
  rmSync,
  writeFileSync,
} from "node:fs";
import { homedir } from "node:os";
import { dirname, delimiter, join, resolve } from "node:path";
import process from "node:process";
import { fileURLToPath } from "node:url";

export const DEFAULT_REPO = "zfogg/raplace";
export const DEFAULT_VERSION = "0.2.1";

const NATIVE_COMMANDS = new Set([
  "render",
  "cmake",
  "hook",
  "help",
  "--version",
  "-V",
  "--create-config",
]);

export function compareSemver(a, b) {
  const pa = String(a).split(".").map((n) => Number.parseInt(n, 10));
  const pb = String(b).split(".").map((n) => Number.parseInt(n, 10));
  for (let i = 0; i < Math.max(pa.length, pb.length); i += 1) {
    const diff = (pa[i] || 0) - (pb[i] || 0);
    if (diff !== 0) return diff;
  }
  return 0;
}

export function platformSpec(platform = process.platform, arch = process.arch) {
  const osMap = { linux: "linux", darwin: "darwin", win32: "windows" };
  const archMap = { x64: "amd64", arm64: "arm64" };
  const os = osMap[platform];
  const mappedArch = archMap[arch];
  if (!os || !mappedArch) {
    throw new Error(
      `Unsupported host platform for prebuilt raplace: ${platform}/${arch}`,
    );
  }
  return {
    key: `${os}-${mappedArch}`,
    archiveExt: os === "windows" ? "zip" : "tar.gz",
    binName: os === "windows" ? "raplace.exe" : "raplace",
  };
}

const SELF_REALPATH = (() => {
  try {
    return realpathSync(fileURLToPath(import.meta.url));
  } catch {
    return fileURLToPath(import.meta.url);
  }
})();

function isSelfShim(executable) {
  try {
    return realpathSync(executable) === SELF_REALPATH;
  } catch {
    return false;
  }
}

function findOnPath(binName, env = process.env) {
  const pathVar = env.PATH || env.Path || "";
  const matches = [];
  for (const dir of pathVar.split(delimiter)) {
    if (!dir) continue;
    const candidate = join(dir, binName);
    if (existsSync(candidate) && !isSelfShim(candidate)) {
      matches.push(candidate);
    }
  }
  return matches;
}

export function checkBinary(executable, minVersion = DEFAULT_VERSION, env = process.env) {
  if (!executable || isSelfShim(executable)) return null;
  const probeEnv = { ...env, RAPLACE_JS_PROBING: "1" };
  const versionRun = spawnSync(executable, ["--version"], {
    encoding: "utf8",
    env: probeEnv,
    stdio: ["ignore", "pipe", "ignore"],
  });
  if (versionRun.error || versionRun.status !== 0) return null;
  const match = versionRun.stdout.trim().match(/^raplace\s+(\d+\.\d+\.\d+)/);
  if (!match) return null;
  if (minVersion && compareSemver(match[1], minVersion) < 0) return null;

  const helpRun = spawnSync(executable, ["render", "--help"], {
    encoding: "utf8",
    env: probeEnv,
    stdio: ["ignore", "pipe", "ignore"],
  });
  if (
    helpRun.error
    || helpRun.status !== 0
    || !helpRun.stdout.includes("--cache-dir")
    || !helpRun.stdout.includes("--config-types")
  ) {
    return null;
  }
  return { path: executable, version: match[1] };
}

export function loadReleaseManifest(root = process.cwd(), manifestPath) {
  const path = manifestPath
    ? resolve(root, manifestPath)
    : resolve(root, ".raplace/release.json");
  if (!existsSync(path)) {
    return { repo: DEFAULT_REPO, version: DEFAULT_VERSION, sha256: {} };
  }
  const parsed = JSON.parse(readFileSync(path, "utf8"));
  return {
    repo: parsed.repo || DEFAULT_REPO,
    version: parsed.version || DEFAULT_VERSION,
    sha256: parsed.sha256 ?? {},
  };
}

export function loadProjectSpec(root = process.cwd(), specPath) {
  const path = specPath
    ? resolve(root, specPath)
    : resolve(root, ".raplace/cmake.json");
  if (!existsSync(path)) {
    throw new Error(`Raplace project spec not found: ${path}`);
  }
  return JSON.parse(readFileSync(path, "utf8"));
}

export function defaultCacheDir(root = process.cwd(), env = process.env) {
  if (env.RAPLACE_BIN_CACHE_DIR) {
    return resolve(env.RAPLACE_BIN_CACHE_DIR);
  }
  if (existsSync(resolve(root, "node_modules"))) {
    return resolve(root, "node_modules/.cache/raplace");
  }
  return resolve(homedir(), ".cache/raplace");
}

function authHeaders(env = process.env) {
  const token = env.GITHUB_TOKEN || env.GH_TOKEN;
  const headers = { "User-Agent": "raplace-js" };
  if (token) headers.Authorization = `Bearer ${token}`;
  return headers;
}

async function fetchBuffer(url, env = process.env) {
  const response = await fetch(url, { headers: authHeaders(env), redirect: "follow" });
  if (!response.ok) {
    const error = new Error(`HTTP ${response.status} fetching ${url}`);
    error.status = response.status;
    throw error;
  }
  return Buffer.from(await response.arrayBuffer());
}

async function resolveExpectedSha256(platformKey, assetName, baseUrl, sha256Map, env) {
  const pinned = sha256Map?.[platformKey];
  if (typeof pinned === "string" && /^[0-9a-f]{64}$/i.test(pinned)) {
    return pinned.toLowerCase();
  }
  const sumsText = (await fetchBuffer(`${baseUrl}/SHA256SUMS.txt`, env)).toString("utf8");
  for (const line of sumsText.split(/\r?\n/)) {
    const match = line.trim().match(/^([0-9a-f]{64})\s+\*?(.+)$/i);
    if (match && match[2].trim() === assetName) {
      return match[1].toLowerCase();
    }
  }
  throw new Error(`Checksum for ${assetName} not found in ${baseUrl}/SHA256SUMS.txt`);
}

function tryBuildBundled(packageDir, cacheDir, minVersion, env) {
  if (!packageDir) return null;
  const manifestPath = resolve(packageDir, "Cargo.toml");
  if (!existsSync(manifestPath)) return null;
  const cargoCheck = spawnSync("cargo", ["--version"], { env, stdio: "ignore" });
  if (cargoCheck.error || cargoCheck.status !== 0) return null;

  const targetDir = resolve(cacheDir, "cargo-target");
  console.log(`Building bundled raplace from ${packageDir}...`);
  const build = spawnSync(
    "cargo",
    ["build", "--release", "--locked", "--manifest-path", manifestPath, "--target-dir", targetDir],
    { env, stdio: "inherit" },
  );
  if (build.error || build.status !== 0) return null;
  const binName = process.platform === "win32" ? "raplace.exe" : "raplace";
  return checkBinary(resolve(targetDir, "release", binName), minVersion, env);
}

async function downloadRelease({ repo, version, sha256, cacheDir, spec, env }) {
  const tag = `v${version}`;
  const baseUrl = `https://github.com/${repo}/releases/download/${tag}`;
  const assetName = `raplace-${tag}-${spec.key}.${spec.archiveExt}`;
  const assetUrl = `${baseUrl}/${assetName}`;

  const destDir = resolve(cacheDir, "bin", version, spec.key);
  const destBin = resolve(destDir, spec.binName);
  const cached = checkBinary(destBin, version, env);
  if (cached) return cached;

  console.log(`Downloading ${assetUrl}...`);
  const archiveBytes = await fetchBuffer(assetUrl, env);
  const expectedSha = await resolveExpectedSha256(spec.key, assetName, baseUrl, sha256, env);
  const actualSha = createHash("sha256").update(archiveBytes).digest("hex");
  if (actualSha !== expectedSha) {
    throw new Error(
      `SHA-256 mismatch for ${assetName}: expected ${expectedSha}, got ${actualSha}`,
    );
  }

  mkdirSync(destDir, { recursive: true });
  const stageDir = resolve(destDir, `.tmp-${process.pid}-${Date.now()}`);
  mkdirSync(stageDir, { recursive: true });
  try {
    const archivePath = resolve(stageDir, assetName);
    writeFileSync(archivePath, archiveBytes);
    if (spec.archiveExt === "zip") {
      execFileSync(
        "powershell",
        [
          "-NoProfile",
          "-NonInteractive",
          "-Command",
          `Expand-Archive -LiteralPath '${archivePath.replaceAll("'", "''")}' -DestinationPath '${
            stageDir.replaceAll("'", "''")
          }' -Force`,
        ],
        { env, stdio: "inherit" },
      );
    } else {
      execFileSync("tar", ["-xzf", archivePath, "-C", stageDir], { env, stdio: "inherit" });
    }
    const extracted = resolve(stageDir, spec.binName);
    if (!existsSync(extracted)) {
      throw new Error(`Downloaded archive ${assetName} did not contain ${spec.binName}`);
    }
    if (process.platform !== "win32") chmodSync(extracted, 0o755);
    renameSync(extracted, destBin);
  } finally {
    rmSync(stageDir, { recursive: true, force: true });
  }

  const verified = checkBinary(destBin, version, env);
  if (!verified) {
    throw new Error(`Downloaded raplace binary at ${destBin} failed verification`);
  }
  return verified;
}

export async function resolveBinary(options = {}) {
  const root = resolve(options.root ?? process.cwd());
  const env = options.env ?? process.env;
  const manifest = loadReleaseManifest(root, options.manifestPath);
  const repo = options.repo ?? manifest.repo;
  const version = options.version ?? manifest.version;
  const sha256 = options.sha256 ?? manifest.sha256;
  const cacheDir = options.cacheDir ? resolve(options.cacheDir) : defaultCacheDir(root, env);
  const packageDir = options.packageDir !== undefined
    ? options.packageDir
    : existsSync(resolve(root, "deps/raplace/Cargo.toml"))
    ? resolve(root, "deps/raplace")
    : null;

  const explicitPath = options.executable ?? env.RAPLACE_EXECUTABLE;
  if (explicitPath) {
    const explicit = checkBinary(explicitPath, version, env);
    if (!explicit) {
      throw new Error(
        `RAPLACE_EXECUTABLE (${explicitPath}) is missing or older than ${version}`,
      );
    }
    return explicit;
  }

  const spec = platformSpec();
  const home = env.HOME || env.USERPROFILE || homedir();
  const candidates = [
    resolve(cacheDir, "bin", version, spec.key, spec.binName),
    ...(options.ignoreInstalled
      ? []
      : [
        ...(process.platform === "win32"
          ? [resolve(home, "bin/raplace.exe")]
          : [resolve(home, ".local/bin/raplace")]),
        ...findOnPath(spec.binName, env),
      ]),
  ];

  for (const candidate of candidates) {
    const found = checkBinary(candidate, version, env);
    if (found) return found;
  }

  if (!options.noDownload) {
    try {
      return await downloadRelease({ repo, version, sha256, cacheDir, spec, env });
    } catch (downloadError) {
      const built = tryBuildBundled(packageDir, cacheDir, version, env);
      if (built) return built;
      throw new Error(
        `Unable to obtain raplace >= ${version}: ${downloadError.message}. `
          + `Install raplace on PATH, set RAPLACE_EXECUTABLE, or publish ${repo} tag v${version}.`,
        { cause: downloadError },
      );
    }
  }

  const built = tryBuildBundled(packageDir, cacheDir, version, env);
  if (built) return built;
  throw new Error(
    `raplace >= ${version} not found locally and noDownload was specified.`,
  );
}

export async function render(options = {}) {
  const root = resolve(options.root ?? process.cwd());
  const env = options.env ?? process.env;
  const cacheBase = options.cacheBaseDir
    ? resolve(options.cacheBaseDir)
    : defaultCacheDir(root, env);
  const binary = options.binary ?? (await resolveBinary({ ...options, root, cacheDir: cacheBase }));
  const binPath = typeof binary === "string" ? binary : binary.path;

  const outputDir = options.outputDir
    ? resolve(root, options.outputDir)
    : join(cacheBase, "render", "generated");
  const args = ["render", "--root", root, "--output", outputDir];

  if (options.cacheFile) {
    args.push("--cache-file", resolve(root, options.cacheFile));
  } else {
    const renderCacheDir = options.renderCacheDir
      ? resolve(root, options.renderCacheDir)
      : join(cacheBase, "render", "cache");
    mkdirSync(renderCacheDir, { recursive: true });
    args.push("--cache-dir", renderCacheDir);
  }
  if (options.configTypes !== undefined) {
    args.push(`--config-types=${options.configTypes}`);
  }
  if (options.configFile) {
    args.push("--config-file", resolve(root, options.configFile));
  }
  if (options.configDir) {
    args.push("--config-dir", resolve(root, options.configDir));
  }
  if (options.encoding) {
    args.push(`--encoding=${options.encoding}`);
  }
  if (options.jobs) {
    args.push("--jobs", String(options.jobs));
  }
  for (const envFile of options.envFiles ?? []) {
    args.push("--env", resolve(root, envFile));
  }
  if (options.verifyContent) args.push("--verify-content");
  if (options.allowOverwrite) args.push("--allow-overwrite");
  if (options.check) args.push("--check");
  if (options.manifest) args.push("--manifest", resolve(root, options.manifest));
  if (options.extraArgs?.length) args.push(...options.extraArgs);

  mkdirSync(dirname(outputDir), { recursive: true });
  execFileSync(binPath, args, { env, stdio: options.stdio ?? "inherit" });
  return { binary: binPath, outputDir };
}

export function snapshotFiles(spec, scope = "all") {
  const groups = spec.snapshots ?? {};
  if (scope === "all") {
    const seen = new Set();
    for (const items of Object.values(groups)) {
      for (const item of items) seen.add(item);
    }
    return [...seen];
  }
  if (!Object.hasOwn(groups, scope)) {
    throw new Error(
      `Unknown snapshot scope "${scope}". Available: all, ${Object.keys(groups).join(", ")}`,
    );
  }
  return groups[scope];
}

function normalizeEol(bytes) {
  return bytes.toString("utf8").replaceAll("\r\n", "\n");
}

export function publishSnapshots({ root = process.cwd(), generatedDir, files, check = false }) {
  const resolvedRoot = resolve(root);
  const resolvedGen = resolve(generatedDir);
  const stale = [];
  const updated = [];

  for (const rel of files) {
    const src = resolve(resolvedGen, rel);
    const dst = resolve(resolvedRoot, rel);
    if (!existsSync(src)) {
      throw new Error(`Expected rendered template output missing: ${src}`);
    }
    const srcBytes = readFileSync(src);
    if (check) {
      if (!existsSync(dst) || normalizeEol(srcBytes) !== normalizeEol(readFileSync(dst))) {
        stale.push(rel);
      }
      continue;
    }
    if (existsSync(dst) && srcBytes.equals(readFileSync(dst))) {
      continue;
    }
    mkdirSync(dirname(dst), { recursive: true });
    copyFileSync(src, dst);
    updated.push(rel);
  }

  return { stale, updated };
}

export async function syncSnapshots(options = {}) {
  const root = resolve(options.root ?? process.cwd());
  const scope = options.scope ?? "all";
  const check = Boolean(options.check);
  const spec = loadProjectSpec(root, options.specPath);
  const files = snapshotFiles(spec, scope);
  const { binary, outputDir } = await render({
    ...options,
    root,
    configTypes: options.configTypes ?? "project",
    verifyContent: options.verifyContent ?? true,
    allowOverwrite: options.allowOverwrite ?? true,
    check: false,
  });
  const result = publishSnapshots({ root, generatedDir: outputDir, files, check });
  if (check && result.stale.length > 0) {
    const error = new Error(
      `Stale Raplace generated files (${scope}):\n${result.stale.map((f) => `  - ${f}`).join("\n")}`,
    );
    error.stale = result.stale;
    throw error;
  }
  return { binary, outputDir, ...result };
}

function printUsage() {
  console.log(
    [
      "Usage:",
      "  raplace --scope <all|web|...> [--root DIR] [--check] [--no-download] [--print-binary]",
      "  raplace <render|cmake|hook|help|--version|--create-config> [args...]",
    ].join("\n"),
  );
}

export async function runCli(argv = process.argv.slice(2)) {
  if (argv.length === 0) {
    printUsage();
    return;
  }

  if (NATIVE_COMMANDS.has(argv[0])) {
    const resolved = await resolveBinary();
    const res = spawnSync(resolved.path, argv, { stdio: "inherit" });
    if (res.error) throw res.error;
    process.exit(res.status ?? 0);
  }

  let root = process.cwd();
  let scope = "all";
  let check = false;
  let printBinary = false;
  let noDownload = false;
  let manifestPath;
  let configTypes = "project";

  for (let i = 0; i < argv.length; i += 1) {
    const arg = argv[i];
    if (arg === "--root") {
      root = argv[++i] ?? "";
      if (!root) throw new Error("--root requires a directory");
    } else if (arg.startsWith("--root=")) {
      root = arg.slice("--root=".length);
    } else if (arg === "--scope") {
      scope = argv[++i] ?? "";
      if (!scope) throw new Error("--scope requires a snapshot group name");
    } else if (arg.startsWith("--scope=")) {
      scope = arg.slice("--scope=".length);
    } else if (arg === "--config-types") {
      configTypes = argv[++i] ?? "";
    } else if (arg.startsWith("--config-types=")) {
      configTypes = arg.slice("--config-types=".length);
    } else if (arg === "--release-manifest") {
      manifestPath = argv[++i] ?? "";
    } else if (arg.startsWith("--release-manifest=")) {
      manifestPath = arg.slice("--release-manifest=".length);
    } else if (arg === "--check") {
      check = true;
    } else if (arg === "--print-binary") {
      printBinary = true;
    } else if (arg === "--no-download") {
      noDownload = true;
    } else if (arg === "--help" || arg === "-h") {
      printUsage();
      return;
    } else {
      throw new Error(`Unknown argument: ${arg}`);
    }
  }

  if (printBinary) {
    const resolved = await resolveBinary({ root, noDownload, manifestPath });
    console.log(resolved.path);
    return;
  }

  await syncSnapshots({
    root,
    scope,
    check,
    noDownload,
    manifestPath,
    configTypes,
  });
}

function isDirectInvocation() {
  if (!process.argv[1]) return false;
  try {
    return realpathSync(process.argv[1]) === realpathSync(fileURLToPath(import.meta.url));
  } catch {
    return false;
  }
}

if (isDirectInvocation()) {
  if (process.env.RAPLACE_JS_PROBING === "1") {
    process.exit(127);
  }
  runCli().catch((error) => {
    console.error(error instanceof Error ? error.message : String(error));
    process.exit(1);
  });
}
