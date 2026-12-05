import { describe, expect, it } from "vitest";
import { defaultBrowserProfile, emptyCustomProxy, systemProxy } from "@/lib/defaults";
import { mockBackend } from "@/lib/mock";
import type { AppSnapshot, RuntimeLaunchInfo, WindowCheckReport, WindowRuntimeState } from "@/lib/types";
import {
  collectWindowGroups,
  DEFAULT_WINDOW_GROUP,
  formatBytes,
  formatExitRegion,
  formatProxySummary,
  hasCustomProxyAuth,
  nextEnvCode,
  validateGroupName,
  validateWindowName,
} from "../windowUtils";

describe("windowUtils", () => {
  it("validates group names and window names", () => {
    expect(validateGroupName("")).toBeUndefined();
    expect(validateGroupName("工作日常")).toBeUndefined();
    expect(validateGroupName("bad/group")).toContain("特殊字符");
    expect(validateGroupName("a".repeat(25))).toContain("24");

    expect(validateWindowName("", [])).toBe("请填写浏览器名称");
    expect(validateWindowName("日常浏览", ["日常浏览"])).toContain("已存在");
    expect(validateWindowName("新环境", ["日常浏览"])).toBeUndefined();
  });

  it("derives next ENV code and collects unique groups", () => {
    expect(nextEnvCode([])).toBe("ENV-01");
    expect(nextEnvCode([{ code: "ENV-01" }, { code: "ENV-03" }])).toBe("ENV-04");
    expect(collectWindowGroups([{ group: "工作日常" }, { group: "" }, { group: "工作日常" }])).toEqual([
      "工作日常",
      DEFAULT_WINDOW_GROUP,
    ]);
  });

  it("formats proxy summary, exit region, and byte sizes", () => {
    const pool = [{ id: "p1", name: "旅居网络", country: "US", countryName: "United States", protocol: "socks5" as const, host: "1.2.3.4", port: 1080 }];
    expect(formatProxySummary(systemProxy(), pool)).toEqual({ name: "当前网络", detail: "跟随系统连接" });
    expect(formatProxySummary({ mode: "pool", custom: null, poolProxyId: "p1" }, pool)).toEqual({
      name: "旅居网络",
      detail: "SOCKS5 / 1.2.3.4:1080",
    });

    expect(formatExitRegion(null, { mode: "pool", custom: null, poolProxyId: "p1" }).primary).toBe("尚未检测");
    expect(
      formatExitRegion(
        {
          ok: true,
          exitIp: "192.0.2.15",
          country: "US",
          region: "California",
          city: "Los Angeles",
          timezone: "America/Los_Angeles",
          latencyMs: 120,
          message: "ok",
          checkedAt: 1,
        },
        systemProxy(),
      ),
    ).toEqual({
      primary: "US · Los Angeles",
      secondary: "192.0.2.15 · 120 ms",
      tone: "ok",
    });

    expect(formatBytes(0)).toBe("0 B");
    expect(formatBytes(1536)).toBe("1.5 KB");

    const ssConfig = {
      mode: "custom" as const,
      custom: {
        ...emptyCustomProxy(),
        protocol: "ss" as const,
        host: "2001:db8::9",
        port: 8388,
        cipher: "aes-256-gcm",
        password: "secret",
      },
      poolProxyId: null,
    };
    expect(formatProxySummary(ssConfig, pool)).toEqual({
      name: "[2001:db8::9]",
      detail: "SS (aes-256-gcm) / 8388",
    });
    expect(hasCustomProxyAuth(ssConfig)).toBe(false);
  });
});

describe("browser window mockBackend full lifecycle", () => {
  it("supports create, launch/stop, exit check, account sync, and safe delete", async () => {
    const initial = (await mockBackend("get_snapshot")) as AppSnapshot;
    const prevCurrentId = initial.currentAccountId;

    // Invalid group is rejected
    await expect(
      mockBackend("create_window", {
        input: {
          group: "invalid\\group",
          accountId: null,
          proxy: systemProxy(),
          profile: defaultBrowserProfile("非法分组窗口"),
        },
      }),
    ).rejects.toContain("特殊字符");

    // Bound account conflict is rejected
    await expect(
      mockBackend("create_window", {
        input: {
          group: "测试",
          accountId: "personal",
          proxy: systemProxy(),
          profile: defaultBrowserProfile("冲突窗口"),
        },
      }),
    ).rejects.toContain("已关联窗口");

    // Create standalone window on an unbound account ("backup")
    const afterCreate = (await mockBackend("create_window", {
      input: {
        group: "专项测试",
        accountId: "backup",
        proxy: {
          mode: "custom",
          custom: { ...emptyCustomProxy(), host: "203.0.113.99", port: 1080 },
          poolProxyId: null,
        },
        profile: defaultBrowserProfile("测试窗口Alpha"),
      },
    })) as AppSnapshot;

    const created = afterCreate.windows.find((w) => w.profile.name === "测试窗口Alpha");
    expect(created).toBeDefined();
    expect(created?.code).toBe("ENV-04");
    expect(created?.group).toBe("专项测试");
    expect(created?.accountId).toBe("backup");
    expect(afterCreate.accounts.find((a) => a.id === "backup")?.browser?.name).toBe("测试窗口Alpha");

    const winId = created!.id;

    // Check against TEST-NET-3 fails gracefully and persists lastCheck
    const failReport = (await mockBackend("check_window", { id: winId })) as WindowCheckReport;
    expect(failReport.exitCheck.ok).toBe(false);
    expect(failReport.exitCheck.message).toContain("超时");

    // Update proxy clears lastCheck, then check succeeds
    const afterUpdate = (await mockBackend("update_window", {
      id: winId,
      input: {
        group: "专项测试",
        accountId: "backup",
        proxy: systemProxy(),
        profile: created!.profile,
      },
    })) as AppSnapshot;
    expect(afterUpdate.windows.find((w) => w.id === winId)?.lastCheck).toBeNull();
    expect(afterUpdate.currentAccountId).toBe(prevCurrentId);

    const okReport = (await mockBackend("check_window", { id: winId })) as WindowCheckReport;
    expect(okReport.exitCheck.ok).toBe(true);
    expect(okReport.exitCheck.exitIp).toBe("198.51.100.7");
    expect(okReport.exitCheck.ipv6Checked).toBe(true);
    expect(okReport.exitCheck.exitIpv6).toBeNull();
    expect(okReport.exitCheck.timezone).toBe("Asia/Singapore");
    expect(okReport.runtime.audit?.map((item) => item.key)).toEqual([
      "timezone_language",
      "webrtc",
      "ipv6_dns",
    ]);
    expect(okReport.runtime.audit?.find((item) => item.key === "timezone_language")?.status).toBe("pass");
    expect(okReport.runtime.audit?.find((item) => item.key === "webrtc")?.status).toBe("pass");
    expect(okReport.runtime.audit?.find((item) => item.key === "ipv6_dns")?.status).toBe("warn");

    // Launch -> running; delete blocked while running; stop -> stopped
    const launched = (await mockBackend("launch_window", { id: winId })) as WindowRuntimeState;
    expect(launched.status).toBe("running");
    expect(launched.pid).toBeTypeOf("number");

    await expect(
      mockBackend("delete_window", { id: winId, removeProfileData: false }),
    ).rejects.toContain("正在运行");

    const stopped = (await mockBackend("stop_window", { id: winId })) as WindowRuntimeState;
    expect(stopped.status).toBe("stopped");
    expect(stopped.pid).toBeNull();

    // Delete removes window and clears backup account's browser binding while preserving account
    const afterDelete = (await mockBackend("delete_window", { id: winId, removeProfileData: true })) as AppSnapshot;
    expect(afterDelete.windows.some((w) => w.id === winId)).toBe(false);
    const backup = afterDelete.accounts.find((a) => a.id === "backup");
    expect(backup).toBeDefined();
    expect(backup?.browser).toBeNull();
  });

  it("supports SS local bridge reuse and CLI bound-browser injection in mockBackend", async () => {
    const snap = (await mockBackend("create_window", {
      input: {
        group: "SS测试",
        accountId: "backup",
        proxy: {
          mode: "custom",
          custom: {
            ...emptyCustomProxy(),
            protocol: "ss",
            host: "ss.example.com",
            port: 8388,
            cipher: "aes-256-gcm",
            password: "demo-password",
          },
          poolProxyId: null,
        },
        profile: defaultBrowserProfile("SS专用窗口"),
      },
    })) as AppSnapshot;

    const win = snap.windows.find((w) => w.profile.name === "SS专用窗口")!;
    const launched = (await mockBackend("launch_window", { id: win.id })) as WindowRuntimeState;
    expect(launched.localSocks5Url).toMatch(/^socks5:\/\/127\.0\.0\.1:\d+$/);

    const cliInfo = (await mockBackend("get_runtime_launch_info", { id: "backup" })) as RuntimeLaunchInfo;
    expect(cliInfo.proxyApplied).toBe(true);
    expect(cliInfo.localSocks5Url).toBe(launched.localSocks5Url);
    expect(cliInfo.localHttpUrl).toBe(launched.localSocks5Url!.replace(/^socks5:\/\//, "http://"));
    expect(cliInfo.posixCommand).toContain(`HTTPS_PROXY='${cliInfo.localHttpUrl}'`);
    expect(cliInfo.browserApplied).toBe(true);
    expect(cliInfo.boundBrowserName).toBe("SS专用窗口");
    expect(cliInfo.posixCommand).toContain("BROWSER=");

    await mockBackend("stop_window", { id: win.id });
    await mockBackend("delete_window", { id: win.id, removeProfileData: true });
  });

  it("supports binding an existing standalone window when updating or creating an account", async () => {
    const before = (await mockBackend("get_snapshot")) as AppSnapshot;
    const standalone = before.windows.find((w) => w.id === "win-travel")!;
    expect(standalone.accountId).toBeNull();
    const initialCount = before.windows.length;

    // Bind existing window `win-travel` to `backup` account without creating a duplicate window
    const updated = (await mockBackend("update_account", {
      id: "backup",
      input: {
        name: "备用账号",
        proxy: standalone.proxy,
        browser: standalone.profile,
        existingWindowId: standalone.id,
      },
    })) as { id: string; browser: { name: string } | null };
    expect(updated.browser?.name).toBe(standalone.profile.name);

    const afterBind = (await mockBackend("get_snapshot")) as AppSnapshot;
    expect(afterBind.windows.length).toBe(initialCount);
    const boundWin = afterBind.windows.find((w) => w.id === standalone.id)!;
    expect(boundWin.accountId).toBe("backup");
    expect(boundWin.profileKey).toBe(standalone.profileKey);
    expect(boundWin.lastCheck?.exitIp).toBe(standalone.lastCheck?.exitIp);

    // Another account cannot hijack an already-bound window
    await expect(
      mockBackend("create_account", {
        input: {
          name: "冲突账号",
          proxy: standalone.proxy,
          browser: standalone.profile,
          existingWindowId: standalone.id,
        },
      }),
    ).rejects.toContain("已关联账号");

    // Restore standalone state for cleanliness
    await mockBackend("update_window", {
      id: standalone.id,
      input: {
        group: standalone.group,
        accountId: null,
        proxy: standalone.proxy,
        profile: standalone.profile,
      },
    });
  });
});
