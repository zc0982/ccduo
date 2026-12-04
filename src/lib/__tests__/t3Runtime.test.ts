import { describe, expect, it } from "vitest";
import { defaultProviderRuntime, modelLabel } from "../defaults";
import { mockBackend } from "../mock";
import { DEFAULT_T3_FONT_MONO, DEFAULT_T3_FONT_SANS, normalizeFontFamilyList, resolveTypographyVars } from "../typography";
import type { AppSnapshot, RuntimeLaunchInfo, T3DetectionSummary, T3DiscoveredInstance, T3TypographySettings } from "../types";

describe("T3 Code discovery and ProviderRuntime mock", () => {
  it("formats model labels and runtime defaults", () => {
    expect(modelLabel("")).toBe("默认模型");
    expect(modelLabel("claude-opus-5-5")).toBe("Claude Opus 5.5");
    expect(modelLabel("custom-model")).toBe("custom-model");

    const rt = defaultProviderRuntime({ defaultModel: "claude-sonnet-5-5" });
    expect(rt.injectProxyEnv).toBe(true);
    expect(rt.workspaceMode).toBe("sharedAssets");
    expect(rt.defaultModel).toBe("claude-sonnet-5-5");
  });

  it("detects, scans, and idempotently imports T3 instances", async () => {
    const before = (await mockBackend("detect_t3_instances")) as T3DetectionSummary;
    expect(before.detected).toBe(true);
    expect(before.unimported).toBe(2);

    const scanned = (await mockBackend("scan_t3_instances")) as T3DiscoveredInstance[];
    expect(scanned.map((s) => s.instanceId)).toEqual(["claudeAgent", "claudeAgent_2"]);
    expect(scanned.every((s) => !s.alreadyImported)).toBe(true);

    const snap = (await mockBackend("import_t3_instances", { instanceIds: ["claudeAgent_2"] })) as AppSnapshot;
    const imported = snap.accounts.find((a) => a.runtime?.t3InstanceId === "claudeAgent_2");
    expect(imported).toBeDefined();
    expect(imported?.source).toBe("t3Code");
    expect(imported?.browser).toBeNull();

    // Importing again does not duplicate
    const snap2 = (await mockBackend("import_t3_instances", { instanceIds: ["claudeAgent_2"] })) as AppSnapshot;
    expect(snap2.accounts.filter((a) => a.runtime?.t3InstanceId === "claudeAgent_2")).toHaveLength(1);

    const after = (await mockBackend("detect_t3_instances")) as T3DetectionSummary;
    expect(after.unimported).toBe(1);
  });

  it("returns POSIX, PowerShell, and CMD commands for runtime launch info", async () => {
    const info = (await mockBackend("get_runtime_launch_info", { id: "personal" })) as RuntimeLaunchInfo;
    expect(info.proxyApplied).toBe(true);
    expect(info.posixCommand).toContain("CLAUDE_CONFIG_DIR=");
    expect(info.powershellCommand).toContain("$env:CLAUDE_CONFIG_DIR=");
    expect(info.cmdCommand).toContain('set "CLAUDE_CONFIG_DIR=');
    expect(info.linkOutcomes.length).toBeGreaterThan(0);
  });

  it("normalizes font families and resolves T3 typography variables safely", async () => {
    expect(normalizeFontFamilyList("")).toBeNull();
    expect(normalizeFontFamilyList("Inter, IBM Plex Sans, PingFang SC")).toBe('Inter, "IBM Plex Sans", "PingFang SC"');
    expect(normalizeFontFamilyList('Fira Code; color: red } \\, "JetBrains Mono"')).toBe('"Fira Code color: red", "JetBrains Mono"');

    const vars = resolveTypographyVars({
      synced: true,
      fontFamilySans: "IBM Plex Sans, PingFang SC",
      fontFamilyCode: "JetBrains Mono",
      fontSizeInterface: 18,
      fontSizeCode: 15,
      fontSmoothing: false,
    });
    expect(vars.fontSans).toBe(`"IBM Plex Sans", "PingFang SC", ${DEFAULT_T3_FONT_SANS}`);
    expect(vars.fontMono).toBe(`"JetBrains Mono", ${DEFAULT_T3_FONT_MONO}`);
    expect(vars.rootFontSizePx).toBe(18);
    expect(vars.fontScale).toBe(1.125);
    expect(vars.textCodePx).toBe(15);
    expect(vars.smoothing).toBe(false);

    const mockTypo = (await mockBackend("get_t3_typography")) as T3TypographySettings;
    expect(mockTypo).toEqual({
      synced: false,
      fontFamilySans: "",
      fontFamilyCode: "",
      fontSizeInterface: 16,
      fontSizeCode: 13,
      fontSmoothing: true,
    });
  });
});
