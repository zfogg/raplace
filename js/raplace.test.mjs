import assert from "node:assert/strict";
import { mkdtempSync, mkdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import test from "node:test";
import {
  compareSemver,
  platformSpec,
  publishSnapshots,
  snapshotFiles,
  syncSnapshots,
} from "./raplace.mjs";

test("compareSemver orders versions numerically", () => {
  assert.equal(compareSemver("0.2.0", "0.2.0"), 0);
  assert.ok(compareSemver("0.2.1", "0.2.0") > 0);
  assert.ok(compareSemver("0.10.0", "0.2.0") > 0);
  assert.ok(compareSemver("0.1.9", "0.2.0") < 0);
});

test("platformSpec normalizes all 3 platforms x 2 architectures", () => {
  assert.deepEqual(platformSpec("linux", "x64"), {
    key: "linux-amd64",
    archiveExt: "tar.gz",
    binName: "raplace",
  });
  assert.deepEqual(platformSpec("linux", "arm64"), {
    key: "linux-arm64",
    archiveExt: "tar.gz",
    binName: "raplace",
  });
  assert.deepEqual(platformSpec("darwin", "x64"), {
    key: "darwin-amd64",
    archiveExt: "tar.gz",
    binName: "raplace",
  });
  assert.deepEqual(platformSpec("darwin", "arm64"), {
    key: "darwin-arm64",
    archiveExt: "tar.gz",
    binName: "raplace",
  });
  assert.deepEqual(platformSpec("win32", "x64"), {
    key: "windows-amd64",
    archiveExt: "zip",
    binName: "raplace.exe",
  });
  assert.deepEqual(platformSpec("win32", "arm64"), {
    key: "windows-arm64",
    archiveExt: "zip",
    binName: "raplace.exe",
  });
});

test("snapshotFiles selects named groups and deduplicates all", () => {
  const spec = {
    snapshots: {
      web: ["a.ts", "shared.ts"],
      sdk: ["b.rs", "shared.ts"],
    },
  };
  assert.deepEqual(snapshotFiles(spec, "web"), ["a.ts", "shared.ts"]);
  assert.deepEqual(snapshotFiles(spec, "all"), ["a.ts", "shared.ts", "b.rs"]);
  assert.throws(() => snapshotFiles(spec, "missing"));
});

test("publishSnapshots copies only on change and checks EOL-insensitively", () => {
  const dir = mkdtempSync(join(tmpdir(), "raplace-js-test-"));
  try {
    const gen = join(dir, "gen");
    const root = join(dir, "root");
    mkdirSync(gen, { recursive: true });
    mkdirSync(root, { recursive: true });
    writeFileSync(join(gen, "out.txt"), "hello\nworld\n");

    const first = publishSnapshots({ root, generatedDir: gen, files: ["out.txt"] });
    assert.deepEqual(first.updated, ["out.txt"]);
    assert.equal(readFileSync(join(root, "out.txt"), "utf8"), "hello\nworld\n");

    const second = publishSnapshots({ root, generatedDir: gen, files: ["out.txt"] });
    assert.deepEqual(second.updated, []);

    writeFileSync(join(root, "out.txt"), "hello\r\nworld\r\n");
    const checked = publishSnapshots({ root, generatedDir: gen, files: ["out.txt"], check: true });
    assert.deepEqual(checked.stale, []);

    writeFileSync(join(root, "out.txt"), "stale\n");
    const stale = publishSnapshots({ root, generatedDir: gen, files: ["out.txt"], check: true });
    assert.deepEqual(stale.stale, ["out.txt"]);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test("syncSnapshots renders and checks using local raplace binary", async () => {
  const localBin = resolve(
    import.meta.dirname,
    "..",
    "target/release",
    process.platform === "win32" ? "raplace.exe" : "raplace",
  );
  const dir = mkdtempSync(join(tmpdir(), "raplace-js-e2e-"));
  try {
    mkdirSync(join(dir, ".raplace"), { recursive: true });
    mkdirSync(join(dir, "template"), { recursive: true });
    writeFileSync(
      join(dir, ".raplace/config.toml"),
      '[[template]]\nroot = "template"\n\n[value]\ngreeting = "hi"\n',
    );
    writeFileSync(
      join(dir, ".raplace/cmake.json"),
      JSON.stringify({ snapshots: { web: ["hello.txt"] } }),
    );
    writeFileSync(join(dir, "template/hello.txt.j2"), "{{ greeting }} from raplace\n");

    const result = await syncSnapshots({
      root: dir,
      scope: "web",
      executable: localBin,
      cacheBaseDir: join(dir, ".cache"),
    });
    assert.deepEqual(result.updated, ["hello.txt"]);
    assert.equal(readFileSync(join(dir, "hello.txt"), "utf8"), "hi from raplace\n");

    await syncSnapshots({
      root: dir,
      scope: "web",
      check: true,
      executable: localBin,
      cacheBaseDir: join(dir, ".cache"),
    });
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});
