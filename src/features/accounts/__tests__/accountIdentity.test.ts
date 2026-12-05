import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import { InlineNote } from "@/components/ui/InlineNote";
import { api } from "@/lib/api";
import { defaultBrowserProfile, defaultProviderRuntime, systemProxy } from "@/lib/defaults";
import type { Account, AppSnapshot, IdentityRefreshResult, RuntimeLaunchInfo } from "@/lib/types";
import {
  createIdentityRefreshController,
  createRuntimeSwitchController,
  formatRefreshErrorNotice,
  formatRefreshResultNotice,
  type RefreshNotice,
  type RuntimeLaunchState,
} from "../accountRefresh";
import { identityLabel } from "../AccountTable";

function makeAccount(patch: Partial<Account> = {}): Account {
  return {
    id: "acc-test",
    name: "测试账号",
    source: "local",
    identity: null,
    proxy: null,
    browser: null,
    runtime: null,
    status: "empty",
    createdAt: 1,
    ...patch,
  };
}

function makeLaunchInfo(configDir: string, extraCommand: string): RuntimeLaunchInfo {
  return {
    configDir,
    binary: "claude",
    defaultShell: "posix",
    posixCommand: `CLAUDE_CONFIG_DIR='${configDir}' ${extraCommand}`,
    powershellCommand: `$env:CLAUDE_CONFIG_DIR='${configDir}'; ${extraCommand}`,
    cmdCommand: `set "CLAUDE_CONFIG_DIR=${configDir}" && ${extraCommand}`,
    envKeys: ["CLAUDE_CONFIG_DIR"],
    proxyApplied: false,
    browserApplied: false,
    linkOutcomes: [],
  };
}

describe("Account identity formatting, runtime command scrubbing, and mock sync", () => {
  it("formats empty, pendingLogin, unverified external, and active identities cleanly", () => {
    expect(identityLabel(makeAccount({ status: "empty", identity: null }))).toBe("空身份");
    expect(identityLabel(makeAccount({ status: "pendingLogin", identity: null }))).toBe("等待登录");
    expect(
      identityLabel(
        makeAccount({
          source: "t3Code",
          runtime: {
            t3InstanceId: "claudeAgent_2",
            configDir: "",
            binaryPath: "",
            defaultModel: "",
            effort: null,
            fastMode: false,
            injectProxyEnv: true,
            extraEnv: {},
            workspaceMode: "sharedAssets",
            externalConfig: true,
            configBindMode: "unverifiedExternal",
          },
        }),
      ),
    ).toBe("外部实例 · 无法自动验证");

    expect(
      identityLabel(
        makeAccount({
          status: "active",
          identity: {
            label: "demo · demo@example.com",
            email: "demo@example.com",
            plan: "Claude Pro",
            authMethod: "claude.ai",
          },
        }),
      ),
    ).toBe("身份 · demo · demo@example.com · Claude Pro");

    expect(
      identityLabel(
        makeAccount({
          status: "active",
          identity: {
            label: "Claude · API 密钥",
            plan: "API 密钥",
          },
        }),
      ),
    ).toBe("身份 · Claude · API 密钥");
  });

  it("returns structured IdentityRefreshResult, scrubs CLAUDE_CONFIG_DIR & auth env across shells, and blocks unverifiedExternal launch", async () => {
    const refreshed = await api.refreshAccountsIdentity();
    expect(refreshed.checked).toBe(refreshed.snapshot.accounts.length);
    expect(refreshed.unavailable).toBe(0);
    expect(refreshed.unavailableReason).toBeNull();

    const def = refreshed.snapshot.accounts.find((a) => a.id === "default");
    expect(def?.status).toBe("active");
    expect(def?.identity?.email).toBe("demo@example.com");
    expect(def?.identity?.plan).toBe("Claude Pro");

    const backup = refreshed.snapshot.accounts.find((a) => a.id === "backup");
    expect(backup?.status).toBe("empty");
    expect(backup?.identity).toBeNull();

    // Default slot omits CLAUDE_CONFIG_DIR and explicitly unsets inherited env & auth vars across all 3 shells
    const defRuntime = await api.getRuntimeLaunchInfo("default");
    expect(defRuntime.posixCommand).toContain("env -u CLAUDE_CONFIG_DIR");
    expect(defRuntime.posixCommand).toContain("-u ANTHROPIC_API_KEY");
    expect(defRuntime.posixCommand).toContain("-u CLAUDE_CODE_USE_FOUNDRY");
    expect(defRuntime.powershellCommand).toContain("Remove-Item Env:CLAUDE_CONFIG_DIR -ErrorAction SilentlyContinue");
    expect(defRuntime.powershellCommand).toContain("Remove-Item Env:ANTHROPIC_API_KEY -ErrorAction SilentlyContinue");
    expect(defRuntime.cmdCommand).toContain('set "CLAUDE_CONFIG_DIR="');
    expect(defRuntime.cmdCommand).toContain('set "ANTHROPIC_API_KEY="');
    expect(defRuntime.updatedAccount?.id).toBe("default");
    expect(defRuntime.updatedAccount?.identity?.email).toBe("demo@example.com");

    // Isolated account keeps explicit CLAUDE_CONFIG_DIR while still unsetting unconfigured auth vars
    const personalRuntime = await api.getRuntimeLaunchInfo("personal");
    expect(personalRuntime.posixCommand).toContain("CLAUDE_CONFIG_DIR='");
    expect(personalRuntime.posixCommand).not.toContain("-u CLAUDE_CONFIG_DIR");
    expect(personalRuntime.posixCommand).toContain("-u ANTHROPIC_API_KEY");

    // Account with unverifiedExternal bindMode (even with non-empty dir) is refused on launch command generation
    const unverifiedAcc = await api.createAccount({
      name: "未验证外部实例",
      proxy: systemProxy(),
      browser: defaultBrowserProfile("外部测试窗口"),
      runtime: defaultProviderRuntime({
        configDir: "/Users/demo/.claude-unverified",
        externalConfig: true,
        configBindMode: "unverifiedExternal",
      }),
    });
    try {
      await expect(api.getRuntimeLaunchInfo(unverifiedAcc.id)).rejects.toContain("完善配置");
    } finally {
      await api.deleteAccount(unverifiedAcc.id, false);
    }
  });

  it("assigns DefaultUnset to primary T3 instance without leaking configDir on launch", async () => {
    const snap = await api.importT3Instances(["claudeAgent"]);
    const imported = snap.accounts.find((a) => a.runtime?.t3InstanceId === "claudeAgent");
    expect(imported?.runtime?.configBindMode).toBe("defaultUnset");

    const launchInfo = await api.getRuntimeLaunchInfo(imported!.id);
    expect(launchInfo.posixCommand).toContain("env -u CLAUDE_CONFIG_DIR");
  });

  it("enforces focus 3s throttle, in-flight deduplication, and accessible ARIA feedback for refresh outcomes", async () => {
    let clock = 10_000;
    let calls = 0;
    let resolvePending!: (value: IdentityRefreshResult) => void;
    let nextReject: Error | null = null;
    const notices: RefreshNotice[] = [];
    const busyStates: boolean[] = [];

    const mockSnap: AppSnapshot = { accounts: [], currentAccountId: "default", proxies: [], windows: [] };

    const controller = createIdentityRefreshController(() => ({
      now: () => clock,
      throttleMs: 3000,
      run: () => {
        calls += 1;
        if (nextReject) {
          const err = nextReject;
          nextReject = null;
          return Promise.reject(err);
        }
        return new Promise<IdentityRefreshResult>((resolve) => {
          resolvePending = resolve;
        });
      },
      onBusyChange: (b) => busyStates.push(b),
      onSuccess: (res, { silent }) => {
        if (!silent) notices.push(formatRefreshResultNotice(res));
      },
      onError: (err, { silent }) => {
        if (!silent) notices.push(formatRefreshErrorNotice(err));
      },
    }));

    controller.seedLastRefresh(10_000);
    // Focus triggers within 3s cooldown are silently skipped
    expect(await controller.trigger({ silent: true })).toBe(false);
    expect(calls).toBe(0);

    // Advance past 3s -> focus refresh runs, while concurrent manual trigger during in-flight is deduplicated
    clock = 13_500;
    const silentRun = controller.trigger({ silent: true });
    expect(controller.isInFlight()).toBe(true);
    expect(await controller.trigger({ silent: false })).toBe(false);
    expect(calls).toBe(1);

    clock = 13_700;
    resolvePending({ snapshot: mockSnap, checked: 2, active: 2, unavailable: 0, unavailableReason: null });
    expect(await silentRun).toBe(true);
    expect(controller.isInFlight()).toBe(false);
    expect(notices).toHaveLength(0);

    // Manual refresh ignores the 3s silent cooldown immediately and emits status feedback
    clock = 14_000;
    const manualRun = controller.trigger({ silent: false });
    resolvePending({ snapshot: mockSnap, checked: 3, active: 1, unavailable: 2, unavailableReason: "CLI 超时" });
    expect(await manualRun).toBe(true);
    expect(busyStates).toEqual([true, false]);
    expect(notices[0].tone).toBe("accent");
    expect(notices[0].text).toContain("2 个未能验证（CLI 超时）");

    const statusHtml = renderToStaticMarkup(
      createElement(InlineNote, {
        tone: notices[0].tone,
        role: "status",
        ariaLive: "polite",
        children: notices[0].text,
      }),
    );
    expect(statusHtml).toContain('role="status"');
    expect(statusHtml).toContain('aria-live="polite"');
    expect(statusHtml).toContain("CLI 超时");

    // Failed manual refresh produces assertive alert ARIA live region
    nextReject = new Error("本地 CLI 不可执行");
    expect(await controller.trigger({ silent: false })).toBe(false);
    expect(notices[1].tone).toBe("danger");
    const alertHtml = renderToStaticMarkup(
      createElement(InlineNote, {
        tone: "danger",
        role: "alert",
        ariaLive: "assertive",
        children: notices[1].text,
      }),
    );
    expect(alertHtml).toContain('role="alert"');
    expect(alertHtml).toContain('aria-live="assertive"');
    expect(alertHtml).toContain("本地 CLI 不可执行");
  });

  it("clears previous account command immediately on switch and drops out-of-order slow responses", async () => {
    const resolvers = new Map<string, (info: RuntimeLaunchInfo) => void>();
    const states: RuntimeLaunchState[] = [];

    const switcher = createRuntimeSwitchController(() => ({
      load: (id) =>
        new Promise<RuntimeLaunchInfo>((resolve) => {
          resolvers.set(id, resolve);
        }),
      onStateChange: (s) => states.push(s),
    }));

    // 1. Start loading account A (slow), resolve it cleanly first
    const reqA1 = switcher.select("acc-a");
    resolvers.get("acc-a")!(makeLaunchInfo("/tmp/dir-a", "claude --from-a1"));
    expect(await reqA1).toBe(true);
    expect(states.at(-1)?.runtimeState?.accountId).toBe("acc-a");

    // 2. Refresh A slowly, then immediately switch to B (fast) before A returns
    const reqA2 = switcher.select("acc-a");
    expect(states.at(-1)?.runtimeState).toBeNull();
    expect(states.at(-1)?.loading).toBe(true);

    const reqB = switcher.select("acc-b");
    // Switching to B immediately clears previous state and sets targetId to acc-b
    expect(states.at(-1)?.targetId).toBe("acc-b");
    expect(states.at(-1)?.runtimeState).toBeNull();
    expect(states.at(-1)?.loading).toBe(true);

    // B settles first
    resolvers.get("acc-b")!(makeLaunchInfo("/tmp/dir-b", "claude --from-b"));
    expect(await reqB).toBe(true);
    expect(states.at(-1)?.runtimeState?.accountId).toBe("acc-b");
    expect(states.at(-1)?.runtimeState?.info.posixCommand).toContain("--from-b");

    // Late A response arrives afterwards and MUST be ignored
    resolvers.get("acc-a")!(makeLaunchInfo("/tmp/dir-a", "claude --stale-a2"));
    expect(await reqA2).toBe(false);
    expect(states.at(-1)?.targetId).toBe("acc-b");
    expect(states.at(-1)?.runtimeState?.accountId).toBe("acc-b");
    expect(states.at(-1)?.runtimeState?.info.posixCommand).toContain("--from-b");
  });
});
