import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { afterEach, describe, expect, it, vi } from "vitest";
import {
  checkDepsSync,
  ensureDeps,
  getDirectDependencies,
  normalizeLineEndings,
  resolvePnpmCommand,
} from "../ensure-deps.mjs";

const tempDirs = [];

function createFixture({
  pkg = {
    name: "fixture",
    dependencies: { "@base-ui/react": "^1.9.0", react: "^18.3.1" },
    devDependencies: { vite: "^8.3.5" },
  },
  rootLock = "lockfileVersion: '9.0'\nimporters:\n  .:\n",
  installedLock = "lockfileVersion: '9.0'\nimporters:\n  .:\n",
  withModulesYaml = true,
  withBinDir = true,
  installedDeps = ["@base-ui/react", "react", "vite"],
} = {}) {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), "ccduo-ensure-deps-"));
  tempDirs.push(dir);

  if (pkg !== null) {
    fs.writeFileSync(path.join(dir, "package.json"), JSON.stringify(pkg, null, 2));
  }
  if (rootLock !== null) {
    fs.writeFileSync(path.join(dir, "pnpm-lock.yaml"), rootLock);
  }
  if (withModulesYaml) {
    fs.mkdirSync(path.join(dir, "node_modules"), { recursive: true });
    fs.writeFileSync(path.join(dir, "node_modules", ".modules.yaml"), "hoistPattern:\n  - '*'\n");
  }
  if (withBinDir) {
    fs.mkdirSync(path.join(dir, "node_modules", ".bin"), { recursive: true });
  }
  if (installedLock !== null) {
    fs.mkdirSync(path.join(dir, "node_modules", ".pnpm"), { recursive: true });
    fs.writeFileSync(path.join(dir, "node_modules", ".pnpm", "lock.yaml"), installedLock);
  }
  for (const dep of installedDeps) {
    const depDir = path.join(dir, "node_modules", ...dep.split("/"));
    fs.mkdirSync(depDir, { recursive: true });
    fs.writeFileSync(path.join(depDir, "package.json"), JSON.stringify({ name: dep, version: "1.0.0" }));
  }

  return dir;
}

afterEach(() => {
  while (tempDirs.length > 0) {
    const dir = tempDirs.pop();
    fs.rmSync(dir, { recursive: true, force: true });
  }
});

describe("ensure-deps", () => {
  it("passes fast-path check when lockfile and direct dependencies match", () => {
    const dir = createFixture();
    expect(checkDepsSync(dir)).toEqual({ inSync: true, reason: null, missingDeps: [] });
  });

  it("ignores CRLF vs LF differences between pnpm-lock.yaml and node_modules/.pnpm/lock.yaml", () => {
    const dir = createFixture({
      rootLock: "lockfileVersion: '9.0'\r\nimporters:\r\n  .:\r\n",
      installedLock: "lockfileVersion: '9.0'\nimporters:\n  .:\n",
    });
    expect(normalizeLineEndings("a\r\nb\r\n")).toBe("a\nb\n");
    expect(checkDepsSync(dir)).toEqual({ inSync: true, reason: null, missingDeps: [] });
  });

  it("detects uninitialized node_modules", () => {
    const dir = createFixture({
      withModulesYaml: false,
      withBinDir: false,
      installedLock: null,
      installedDeps: [],
    });
    const status = checkDepsSync(dir);
    expect(status.inSync).toBe(false);
    expect(status.reason).toContain("未初始化");
  });

  it("detects stale lockfile after git pull or branch switch", () => {
    const dir = createFixture({
      rootLock: "lockfileVersion: '9.0'\n# updated\n",
      installedLock: "lockfileVersion: '9.0'\n# old\n",
    });
    const status = checkDepsSync(dir);
    expect(status.inSync).toBe(false);
    expect(status.reason).toContain("不一致");
  });

  it("detects missing scoped or unscoped direct dependencies", () => {
    const dir = createFixture({
      installedDeps: ["react", "vite"],
    });
    const status = checkDepsSync(dir);
    expect(status.inSync).toBe(false);
    expect(status.missingDeps).toEqual(["@base-ui/react"]);
  });

  it("ignores optionalDependencies when collecting required dependencies", () => {
    expect(
      getDirectDependencies({
        dependencies: { react: "^18.3.1" },
        devDependencies: { vite: "^8.3.5" },
        optionalDependencies: { fsevents: "^2.3.3" },
      }),
    ).toEqual(["react", "vite"]);
  });

  it("resolves pnpm command cleanly across platforms and ignores non-pnpm npm_execpath", () => {
    expect(
      resolvePnpmCommand({
        env: { npm_execpath: "/fake/pnpm.cjs" },
        execPath: "/fake/node",
        existsSync: () => true,
      }),
    ).toEqual({ command: "/fake/node", argsPrefix: ["/fake/pnpm.cjs"], shell: false });

    expect(
      resolvePnpmCommand({
        env: { npm_execpath: "/fake/npm-cli.js" },
        platform: "darwin",
        existsSync: () => true,
      }),
    ).toEqual({ command: "pnpm", argsPrefix: [], shell: false });

    expect(
      resolvePnpmCommand({
        env: {},
        platform: "win32",
        existsSync: () => false,
      }),
    ).toEqual({ command: "pnpm.cmd", argsPrefix: [], shell: true });
  });

  it("skips check when CCDUO_SKIP_DEPS_CHECK is enabled", () => {
    const dir = createFixture({ withModulesYaml: false, installedDeps: [], installedLock: null });
    const spawnMock = vi.fn();
    const outcome = ensureDeps({
      rootDir: dir,
      env: { CCDUO_SKIP_DEPS_CHECK: "1" },
      spawnSyncImpl: spawnMock,
    });
    expect(outcome).toEqual({ synced: false, skipped: true, reason: null });
    expect(spawnMock).not.toHaveBeenCalled();
  });

  it("runs frozen-lockfile install with confirm-modules-purge disabled when drift is detected", () => {
    const dir = createFixture({
      installedLock: "lockfileVersion: '9.0'\n# stale\n",
      installedDeps: ["react", "vite"],
    });
    const logs = [];
    const spawnMock = vi.fn(() => {
      // Simulate pnpm install bringing node_modules in sync.
      fs.copyFileSync(
        path.join(dir, "pnpm-lock.yaml"),
        path.join(dir, "node_modules", ".pnpm", "lock.yaml"),
      );
      const baseUiDir = path.join(dir, "node_modules", "@base-ui", "react");
      fs.mkdirSync(baseUiDir, { recursive: true });
      fs.writeFileSync(
        path.join(baseUiDir, "package.json"),
        JSON.stringify({ name: "@base-ui/react", version: "1.9.0" }),
      );
      return { status: 0 };
    });

    const outcome = ensureDeps({
      rootDir: dir,
      env: {},
      platform: "darwin",
      spawnSyncImpl: spawnMock,
      log: (msg) => logs.push(msg),
      errorLog: vi.fn(),
    });

    expect(outcome.synced).toBe(true);
    expect(outcome.exitCode).toBe(0);
    expect(logs.length).toBe(1);
    expect(spawnMock).toHaveBeenCalledWith(
      "pnpm",
      ["install", "--frozen-lockfile", "--config.confirm-modules-purge=false"],
      expect.objectContaining({
        cwd: dir,
        stdio: "inherit",
        env: expect.objectContaining({
          npm_config_confirm_modules_purge: "false",
        }),
      }),
    );
  });

  it("returns non-zero exitCode when pnpm install fails", () => {
    const dir = createFixture({ installedLock: "old" });
    const errors = [];
    const spawnMock = vi.fn(() => ({ status: 1 }));

    const outcome = ensureDeps({
      rootDir: dir,
      env: {},
      platform: "darwin",
      spawnSyncImpl: spawnMock,
      log: vi.fn(),
      errorLog: (msg) => errors.push(msg),
    });

    expect(outcome.synced).toBe(false);
    expect(outcome.exitCode).toBe(1);
    expect(errors.some((line) => line.includes("pnpm install"))).toBe(true);
  });
});
