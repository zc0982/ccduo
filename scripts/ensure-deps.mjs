#!/usr/bin/env node

import { spawnSync } from "node:child_process";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const __filename = fileURLToPath(import.meta.url);
const __dirname = path.dirname(__filename);
export const DEFAULT_ROOT_DIR = path.resolve(__dirname, "..");

/**
 * Normalize CRLF/LF so Windows checkouts with autocrlf do not cause false lockfile diffs.
 */
export function normalizeLineEndings(text) {
  return text.replace(/\r\n/g, "\n");
}

/**
 * Collect required direct dependency names from package.json.
 * Optional dependencies are intentionally excluded because they may legitimately be skipped per platform.
 */
export function getDirectDependencies(pkg) {
  const names = new Set([
    ...Object.keys(pkg?.dependencies ?? {}),
    ...Object.keys(pkg?.devDependencies ?? {}),
  ]);
  return [...names].sort();
}

/**
 * Check whether node_modules is initialized and matches pnpm-lock.yaml + package.json.
 */
export function checkDepsSync(rootDir = DEFAULT_ROOT_DIR) {
  const pkgPath = path.join(rootDir, "package.json");
  const lockPath = path.join(rootDir, "pnpm-lock.yaml");
  const nodeModulesDir = path.join(rootDir, "node_modules");
  const modulesYamlPath = path.join(nodeModulesDir, ".modules.yaml");
  const binDir = path.join(nodeModulesDir, ".bin");
  const installedLockPath = path.join(nodeModulesDir, ".pnpm", "lock.yaml");

  if (!fs.existsSync(pkgPath)) {
    return { inSync: false, reason: "缺少 package.json", missingDeps: [] };
  }

  if (!fs.existsSync(nodeModulesDir) || !fs.existsSync(modulesYamlPath)) {
    return { inSync: false, reason: "node_modules 未初始化", missingDeps: [] };
  }

  if (!fs.existsSync(binDir)) {
    return { inSync: false, reason: "node_modules/.bin 缺失", missingDeps: [] };
  }

  const hasRootLock = fs.existsSync(lockPath);
  if (hasRootLock) {
    if (!fs.existsSync(installedLockPath)) {
      return { inSync: false, reason: "node_modules/.pnpm/lock.yaml 缺失", missingDeps: [] };
    }

    const rootLock = normalizeLineEndings(fs.readFileSync(lockPath, "utf8"));
    const installedLock = normalizeLineEndings(fs.readFileSync(installedLockPath, "utf8"));
    if (rootLock !== installedLock) {
      return {
        inSync: false,
        reason: "pnpm-lock.yaml 与当前 node_modules 不一致",
        missingDeps: [],
      };
    }
  }

  const pkg = JSON.parse(fs.readFileSync(pkgPath, "utf8"));
  const directDeps = getDirectDependencies(pkg);
  const missingDeps = directDeps.filter((dep) => {
    const depPkgJson = path.join(nodeModulesDir, ...dep.split("/"), "package.json");
    return !fs.existsSync(depPkgJson);
  });

  if (missingDeps.length > 0) {
    return {
      inSync: false,
      reason: `缺少依赖：${missingDeps.join(", ")}`,
      missingDeps,
    };
  }

  return { inSync: true, reason: null, missingDeps: [] };
}

/**
 * Resolve how to invoke pnpm reliably on macOS, Linux, and Windows.
 */
export function resolvePnpmCommand({
  env = process.env,
  platform = process.platform,
  execPath = process.execPath,
  existsSync = fs.existsSync,
} = {}) {
  const npmExecPath = env.npm_execpath;
  if (npmExecPath && existsSync(npmExecPath)) {
    const baseName = path.basename(npmExecPath).toLowerCase();
    if (baseName.includes("pnpm")) {
      if (/\.[cm]?js$/i.test(npmExecPath)) {
        return { command: execPath, argsPrefix: [npmExecPath], shell: false };
      }
      return { command: npmExecPath, argsPrefix: [], shell: false };
    }
  }

  if (platform === "win32") {
    return { command: "pnpm.cmd", argsPrefix: [], shell: true };
  }

  return { command: "pnpm", argsPrefix: [], shell: false };
}

/**
 * Ensure node_modules matches pnpm-lock.yaml before running frontend/Tauri scripts.
 */
export function ensureDeps({
  rootDir = DEFAULT_ROOT_DIR,
  env = process.env,
  platform = process.platform,
  execPath = process.execPath,
  spawnSyncImpl = spawnSync,
  log = console.log,
  errorLog = console.error,
} = {}) {
  if (env.CCDUO_SKIP_DEPS_CHECK === "1" || env.CCDUO_SKIP_DEPS_CHECK === "true") {
    return { synced: false, skipped: true, reason: null };
  }

  const status = checkDepsSync(rootDir);
  if (status.inSync) {
    return { synced: false, skipped: false, reason: null };
  }

  const hasRootLock = fs.existsSync(path.join(rootDir, "pnpm-lock.yaml"));
  const installArgs = hasRootLock
    ? ["install", "--frozen-lockfile", "--config.confirm-modules-purge=false"]
    : ["install", "--config.confirm-modules-purge=false"];
  const pnpmCmd = resolvePnpmCommand({ env, platform, execPath });

  log(`[deps] 检测到前端依赖需要同步（${status.reason}），正在执行 pnpm ${installArgs.join(" ")}...`);

  const result = spawnSyncImpl(pnpmCmd.command, [...pnpmCmd.argsPrefix, ...installArgs], {
    cwd: rootDir,
    stdio: "inherit",
    shell: pnpmCmd.shell,
    env: {
      ...env,
      npm_config_confirm_modules_purge: "false",
    },
  });

  if (result.error) {
    errorLog(`[deps] 执行 pnpm 失败：${result.error.message}`);
    return { synced: false, skipped: false, reason: status.reason, exitCode: 1 };
  }

  if (result.status !== 0) {
    errorLog(
      `[deps] 自动同步依赖失败（exit ${result.status ?? 1}）。如果刚刚手动修改了 package.json，请先运行 pnpm install 更新 pnpm-lock.yaml。`,
    );
    return { synced: false, skipped: false, reason: status.reason, exitCode: result.status ?? 1 };
  }

  const afterStatus = checkDepsSync(rootDir);
  if (!afterStatus.inSync) {
    errorLog(`[deps] 依赖同步完成后校验仍未通过（${afterStatus.reason}），请手动执行 pnpm install 排查。`);
    return { synced: false, skipped: false, reason: afterStatus.reason, exitCode: 1 };
  }

  return { synced: true, skipped: false, reason: status.reason, exitCode: 0 };
}

const isDirectExecution =
  process.argv[1] && path.resolve(process.argv[1]) === path.resolve(__filename);

if (isDirectExecution) {
  const outcome = ensureDeps();
  if (outcome.exitCode && outcome.exitCode !== 0) {
    process.exit(outcome.exitCode);
  }
}
