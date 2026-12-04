/**
 * In-browser stand-in for the Rust backend so the UI runs under `pnpm dev`
 * without Tauri. Seeded with the demo data from the Figma prototype.
 * Set `localStorage.ccduoMockLaunch = "fail"` to preview the launch-failure screen.
 */
import type {
  Account,
  AccountInput,
  AppSnapshot,
  ConnectionResult,
  ProxyConfig,
  RuntimeLaunchInfo,
  T3DetectionSummary,
  T3DiscoveredInstance,
  T3TypographySettings,
  WorkspaceSummary,
} from "./types";
import { defaultBrowserProfile, defaultProviderRuntime, hostOs } from "./defaults";

const mockT3Instances: Omit<T3DiscoveredInstance, "alreadyImported">[] = [
  {
    instanceId: "claudeAgent",
    displayName: "Claude 主力实例",
    enabled: true,
    installed: true,
    version: "2.1.0",
    status: "ready",
    defaultModel: "claude-opus-5-5",
    configDir: null,
    binaryPath: null,
    checkedAt: "2026-12-04T00:56:46.364Z",
  },
  {
    instanceId: "claudeAgent_2",
    displayName: "Claude 工作区 #2",
    enabled: true,
    installed: true,
    version: "2.1.0",
    status: "ready",
    defaultModel: "claude-sonnet-5-5",
    configDir: "/Users/demo/.claude-work",
    binaryPath: null,
    checkedAt: "2026-12-04T00:49:41.540Z",
  },
];

const state: AppSnapshot = {
  currentAccountId: "default",
  proxies: [
    { id: "px-travel", name: "旅居网络", country: "US", countryName: "United States", protocol: "socks5", host: "203.0.113.24", port: 1080 },
    { id: "px-bridge", name: "本地桥接", country: "JP", countryName: "Japan", protocol: "http", host: "127.0.0.1", port: 7890 },
  ],
  accounts: [
    {
      id: "default",
      name: "默认账号",
      source: "local",
      identity: null,
      proxy: null,
      browser: null,
      runtime: defaultProviderRuntime({ configDir: "/Users/demo/.claude", externalConfig: true }),
      status: "empty",
      createdAt: 0,
    },
    {
      id: "personal",
      name: "个人账号",
      source: "local",
      identity: { label: "Personal" },
      proxy: { mode: "pool", custom: null, poolProxyId: "px-travel" },
      browser: defaultBrowserProfile("日常浏览"),
      runtime: defaultProviderRuntime({
        configDir: "/Users/demo/Library/Application Support/ccduo/instances/personal",
        defaultModel: "claude-opus-5-5",
        effort: "medium",
      }),
      status: "active",
      createdAt: 1,
    },
    {
      id: "backup",
      name: "备用账号",
      source: "local",
      identity: null,
      proxy: { mode: "pool", custom: null, poolProxyId: "px-bridge" },
      browser: null,
      runtime: defaultProviderRuntime({
        configDir: "/Users/demo/Library/Application Support/ccduo/instances/backup",
        defaultModel: "claude-sonnet-5-5",
      }),
      status: "empty",
      createdAt: 2,
    },
  ],
};
const delay = (ms: number) => new Promise((resolve) => setTimeout(resolve, ms));
const clone = <T,>(value: T): T => structuredClone(value);

function upsert(id: string, input: AccountInput): Account {
  const existing = state.accounts.find((a) => a.id === id);
  const baseRuntime = input.runtime ?? existing?.runtime ?? defaultProviderRuntime();
  const configDir =
    baseRuntime.configDir ||
    (id === "default" ? "/Users/demo/.claude" : `/Users/demo/Library/Application Support/ccduo/instances/${id}`);
  const account: Account = {
    id,
    name: input.name.trim(),
    source: existing?.source ?? "local",
    identity: existing?.identity ?? null,
    proxy: input.proxy,
    browser: input.browser,
    runtime: {
      ...baseRuntime,
      t3InstanceId: existing?.runtime?.t3InstanceId ?? baseRuntime.t3InstanceId ?? null,
      externalConfig: Boolean(existing?.runtime?.externalConfig || baseRuntime.externalConfig),
      configDir,
    },
    status: existing?.status ?? "empty",
    createdAt: existing?.createdAt ?? Date.now(),
  };
  if (existing) Object.assign(existing, account);
  else state.accounts.push(account);
  return account;
}

function importedT3Ids(): Set<string> {
  return new Set(
    state.accounts.map((a) => a.runtime?.t3InstanceId).filter((id): id is string => Boolean(id)),
  );
}

function resolveProxyUrl(proxy: ProxyConfig | null): string | null {
  if (!proxy || proxy.mode === "system") return null;
  if (proxy.mode === "custom" && proxy.custom?.host && proxy.custom.port) {
    const scheme = proxy.custom.protocol === "socks5" ? "socks5h" : proxy.custom.protocol;
    return `${scheme}://${proxy.custom.host}:${proxy.custom.port}`;
  }
  if (proxy.mode === "pool") {
    const p = state.proxies.find((x) => x.id === proxy.poolProxyId);
    if (!p) return null;
    const scheme = p.protocol === "socks5" ? "socks5h" : p.protocol;
    return `${scheme}://${p.host}:${p.port}`;
  }
  return null;
}

function mockRuntimeLaunchInfo(account: Account): RuntimeLaunchInfo {
  const rt = account.runtime ?? defaultProviderRuntime();
  const configDir =
    rt.configDir ||
    (account.id === "default"
      ? "/Users/demo/.claude"
      : `/Users/demo/Library/Application Support/ccduo/instances/${account.id}`);
  const winConfigDir = configDir.startsWith("/Users/demo/")
    ? configDir.replace("/Users/demo/", "C:\\Users\\demo\\").replaceAll("/", "\\")
    : configDir;
  const binary = rt.binaryPath || "claude";
  const proxyUrl = rt.injectProxyEnv ? resolveProxyUrl(account.proxy) : null;
  const modelFlag = rt.defaultModel ? ` --model '${rt.defaultModel}'` : "";
  const effortFlag = rt.effort ? ` --effort ${rt.effort}` : "";
  const cmdModelFlag = rt.defaultModel ? ` --model "${rt.defaultModel}"` : "";

  const posixEnv = [`CLAUDE_CONFIG_DIR='${configDir}'`, ...(proxyUrl ? [`HTTPS_PROXY='${proxyUrl}'`] : [])].join(" ");
  const psEnv = [
    `$env:CLAUDE_CONFIG_DIR='${winConfigDir}'`,
    ...(proxyUrl ? [`$env:HTTPS_PROXY='${proxyUrl}'`] : []),
  ].join("; ");
  const cmdEnv = [
    `set "CLAUDE_CONFIG_DIR=${winConfigDir}"`,
    ...(proxyUrl ? [`set "HTTPS_PROXY=${proxyUrl}"`] : []),
  ].join(" && ");

  const isWinHost = hostOs() === "windows";
  return {
    configDir,
    binary,
    defaultShell: isWinHost ? "powerShell" : "posix",
    posixCommand: `${posixEnv} ${binary}${modelFlag}${effortFlag}`,
    powershellCommand: `${psEnv}; ${binary}${modelFlag}${effortFlag}`,
    cmdCommand: `${cmdEnv} && ${binary}${cmdModelFlag}${effortFlag}`,
    envKeys: ["CLAUDE_CONFIG_DIR", ...(proxyUrl ? ["HTTP_PROXY", "HTTPS_PROXY", "ALL_PROXY"] : [])],
    proxyApplied: Boolean(proxyUrl),
    linkOutcomes: rt.externalConfig
      ? []
      : [
          { name: "skills", kind: "dir", status: isWinHost ? "junction" : "linked", detail: null },
          { name: "commands", kind: "dir", status: isWinHost ? "junction" : "linked", detail: null },
          { name: "plugins", kind: "dir", status: isWinHost ? "junction" : "linked", detail: null },
          { name: "projects", kind: "dir", status: "existing", detail: null },
          { name: "settings.json", kind: "file", status: isWinHost ? "hardlinked" : "linked", detail: null },
          { name: "CLAUDE.md", kind: "file", status: "missingSource", detail: null },
        ],
  };
}

function testConnection(proxy: ProxyConfig): ConnectionResult {
  if (proxy.mode === "system") return { ok: true, latencyMs: 86, exitIp: "198.51.100.7", country: "SG", message: "出口 IP 198.51.100.7 · SG" };
  const host = proxy.mode === "custom" ? proxy.custom?.host : state.proxies.find((x) => x.id === proxy.poolProxyId)?.host;
  // 203.0.113.0/24 is TEST-NET-3: never routable, so the demo shows a failure.
  if (host?.startsWith("203.0.113.")) {
    return { ok: false, latencyMs: null, exitIp: null, country: null, message: "连接超时" };
  }
  return { ok: true, latencyMs: 142, exitIp: "192.0.2.15", country: "US", message: "出口 IP 192.0.2.15 · US" };
}

export async function mockBackend(command: string, args: Record<string, unknown> = {}): Promise<unknown> {
  await delay(command === "test_connection" || command === "launch_browser" ? 700 : 80);
  switch (command) {
    case "get_snapshot":
      return clone(state);
    case "create_account":
      return clone(upsert(`acc-${Date.now().toString(36)}`, args.input as AccountInput));
    case "update_account":
      return clone(upsert(args.id as string, args.input as AccountInput));
    case "switch_account":
      state.currentAccountId = args.id as string;
      return clone(state);
    case "launch_browser": {
      const account = state.accounts.find((a) => a.id === args.id);
      if (!account) throw "账号不存在";
      let fail = false;
      try {
        fail = localStorage.getItem("ccduoMockLaunch") === "fail";
      } catch {
        /* storage unavailable */
      }
      if (fail) throw "未找到 Google Chrome，请确认已安装。";
      account.status = account.status === "active" ? "active" : "pendingLogin";
      return clone(account);
    }
    case "test_connection":
      return testConnection(args.proxy as ProxyConfig);
    case "open_workspace_path":
      return undefined;
    case "refresh_proxy_ip":
      return "已请求刷新 · HTTP 200";
    case "workspace_summary":
      return {
        path: "/Users/demo/.claude",
        displayPath: "~/.claude",
        skills: 12,
        plugins: 4,
        mcpServers: 3,
        projects: 6,
        sessions: 28,
        cacheBytes: 128 * 1024 * 1024,
      } satisfies WorkspaceSummary;
    case "detect_t3_instances": {
      const imported = importedT3Ids();
      const unimported = mockT3Instances.filter((i) => !imported.has(i.instanceId)).length;
      return {
        detected: true,
        rootPath: "/Users/demo/.t3",
        total: mockT3Instances.length,
        unimported,
      } satisfies T3DetectionSummary;
    }
    case "scan_t3_instances": {
      const imported = importedT3Ids();
      return mockT3Instances.map((i) => ({
        ...i,
        alreadyImported: imported.has(i.instanceId),
      })) satisfies T3DiscoveredInstance[];
    }
    case "import_t3_instances": {
      const want = new Set((args.instanceIds as string[] | undefined) ?? []);
      const imported = importedT3Ids();
      for (const inst of mockT3Instances) {
        if (!want.has(inst.instanceId) || imported.has(inst.instanceId)) continue;
        imported.add(inst.instanceId);
        const ready = inst.status === "ready";
        state.accounts.push({
          id: `acc-${inst.instanceId}`,
          name: inst.displayName,
          source: "t3Code",
          identity: ready ? { label: `T3 · ${inst.instanceId}` } : null,
          proxy: { mode: "system", custom: null, poolProxyId: null },
          browser: null,
          runtime: defaultProviderRuntime({
            t3InstanceId: inst.instanceId,
            configDir: inst.configDir ?? "/Users/demo/.claude",
            binaryPath: inst.binaryPath ?? "",
            defaultModel: inst.defaultModel ?? "",
            externalConfig: true,
          }),
          status: ready ? "active" : "empty",
          createdAt: Date.now(),
        });
      }
      return clone(state);
    }
    case "get_runtime_launch_info": {
      const account = state.accounts.find((a) => a.id === args.id);
      if (!account) throw "账号不存在";
      return mockRuntimeLaunchInfo(account);
    }
    case "get_t3_typography":
      return {
        synced: false,
        fontFamilySans: "",
        fontFamilyCode: "",
        fontSizeInterface: 16,
        fontSizeCode: 13,
        fontSmoothing: true,
      } satisfies T3TypographySettings;
    default:
      throw `未实现的命令：${command}`;
  }
}
