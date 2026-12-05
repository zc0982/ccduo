/**
 * In-browser stand-in for the Rust backend so the UI runs under `pnpm dev`
 * without Tauri. Seeded with the demo data from the Figma prototype.
 * Set `localStorage.ccduoMockLaunch = "fail"` to preview the launch-failure screen.
 */
import type {
  Account,
  AccountInput,
  AppSnapshot,
  BrowserWindow,
  BrowserWindowInput,
  ConnectionResult,
  EnvironmentCheckItem,
  IdentityRefreshResult,
  ProxyConfig,
  RuntimeLaunchInfo,
  T3DetectionSummary,
  T3DiscoveredInstance,
  T3TypographySettings,
  WindowCheckReport,
  WindowExitCheck,
  WindowRuntimeState,
  WorkspaceSummary,
} from "./types";
import { defaultBrowserProfile, defaultProviderRuntime, hostOs } from "./defaults";
import { isAllowedSsCipher, validateSsPassword } from "./proxy";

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
    hasExternalAuth: false,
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
    hasExternalAuth: false,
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
      identity: {
        label: "demo · demo@example.com",
        email: "demo@example.com",
        plan: "Claude Pro",
        authMethod: "claude.ai",
        explicitDefaultSlot: false,
      },
      proxy: null,
      browser: null,
      runtime: defaultProviderRuntime({
        configDir: "/Users/demo/.claude",
        externalConfig: true,
        configBindMode: "autoHostDefault",
      }),
      status: "active",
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
  windows: [
    {
      id: "win-personal",
      code: "ENV-01",
      group: "工作日常",
      accountId: "personal",
      profileKey: "personal",
      proxy: { mode: "pool", custom: null, poolProxyId: "px-travel" },
      profile: defaultBrowserProfile("日常浏览"),
      lastCheck: {
        ok: true,
        exitIp: "192.0.2.15",
        country: "US",
        region: "California",
        city: "Los Angeles",
        timezone: "America/Los_Angeles",
        latencyMs: 142,
        message: "出口 IP 192.0.2.15 · US",
        checkedAt: Date.now() - 12 * 60_000,
      },
      createdAt: 1,
      lastLaunchedAt: Date.now() - 45 * 60_000,
    },
    {
      id: "win-travel",
      code: "ENV-02",
      group: "工作日常",
      accountId: null,
      profileKey: "win-travel",
      proxy: { mode: "pool", custom: null, poolProxyId: "px-bridge" },
      profile: defaultBrowserProfile("旅居办公"),
      lastCheck: {
        ok: true,
        exitIp: "198.51.100.42",
        country: "JP",
        region: "Tokyo",
        city: "Tokyo",
        timezone: "Asia/Tokyo",
        latencyMs: 96,
        message: "出口 IP 198.51.100.42 · JP",
        checkedAt: Date.now() - 3 * 3600_000,
      },
      createdAt: 2,
      lastLaunchedAt: null,
    },
    {
      id: "win-temp",
      code: "ENV-03",
      group: "临时测试",
      accountId: null,
      profileKey: "win-temp",
      proxy: { mode: "system", custom: null, poolProxyId: null },
      profile: defaultBrowserProfile("临时查阅"),
      lastCheck: null,
      createdAt: 3,
      lastLaunchedAt: null,
    },
  ],
};
const mockWindowRunning = new Map<string, number>([["win-personal", 48210]]);
const mockWindowLaunchedProxy = new Map<string, { fingerprint: string; label: string; localSocks5Url: string | null }>();
const mockSsPorts = new Map<string, number>();
const mockSsPinnedCli = new Set<string>();
let mockNextSsPort = 18100;
const mockProfileBytes = new Map<string, number>([
  ["personal", 42 * 1024 * 1024],
  ["win-travel", 18 * 1024 * 1024],
  ["win-temp", 0],
]);
let mockNextPid = 48211;
const delay = (ms: number) => new Promise((resolve) => setTimeout(resolve, ms));
const clone = <T,>(value: T): T => structuredClone(value);

function mockProxyFingerprint(proxy: ProxyConfig | null): { fingerprint: string; label: string; isSs: boolean } | null {
  if (!proxy || proxy.mode === "system") return null;
  if (proxy.mode === "custom" && proxy.custom?.host && proxy.custom.port) {
    const c = proxy.custom;
    if (c.protocol === "ss") {
      const cipher = (c.cipher || "aes-256-gcm").trim().toLowerCase();
      return {
        fingerprint: `ss|${c.host.trim().toLowerCase()}|${c.port}|${cipher}|${c.password}`,
        label: `SS (${cipher}) · ${c.host}:${c.port}`,
        isSs: true,
      };
    }
    return {
      fingerprint: `${c.protocol}|${c.host.trim().toLowerCase()}|${c.port}|${c.username}|${c.password}`,
      label: `${c.protocol.toUpperCase()} · ${c.host}:${c.port}`,
      isSs: false,
    };
  }
  if (proxy.mode === "pool") {
    const p = state.proxies.find((x) => x.id === proxy.poolProxyId);
    if (!p) return null;
    if (p.protocol === "ss") {
      const cipher = (p.cipher || "aes-256-gcm").trim().toLowerCase();
      return {
        fingerprint: `ss|${p.host.trim().toLowerCase()}|${p.port}|${cipher}`,
        label: `SS (${cipher}) · ${p.host}:${p.port}`,
        isSs: true,
      };
    }
    return {
      fingerprint: `${p.protocol}|${p.host.trim().toLowerCase()}|${p.port}`,
      label: `${p.protocol.toUpperCase()} · ${p.host}:${p.port}`,
      isSs: false,
    };
  }
  return null;
}

function mockAcquireSsPort(fp: string): number {
  let port = mockSsPorts.get(fp);
  if (!port) {
    port = mockNextSsPort++;
    mockSsPorts.set(fp, port);
  }
  return port;
}

function nextEnvCode(): string {
  const max = state.windows.reduce((acc, w) => {
    const num = Number(w.code.replace(/^ENV-/, ""));
    return Number.isFinite(num) ? Math.max(acc, num) : acc;
  }, 0);
  return `ENV-${String(max + 1).padStart(2, "0")}`;
}

function mockAudit(win: BrowserWindow): EnvironmentCheckItem[] {
  const { profile, lastCheck } = win;
  const tzLang: EnvironmentCheckItem =
    profile.timezone !== "ip" || profile.language !== "ip"
      ? {
          key: "timezone_language",
          title: "时区与语言",
          status: "warn",
          summary: "未自动跟随代理地区",
          detail: "建议在「环境设置」里开启按出口地区自动匹配，避免与当地时间和语言对不上。",
        }
      : !lastCheck
        ? {
            key: "timezone_language",
            title: "时区与语言",
            status: "warn",
            summary: "尚未检测出口地区",
            detail: "点击「重新检测」或直接打开窗口，会自动同步代理所在地区的时区和网页语言。",
          }
        : !lastCheck.ok
          ? {
              key: "timezone_language",
              title: "时区与语言",
              status: "fail",
              summary: "网络不通，无法匹配地区",
              detail: lastCheck.message,
            }
          : {
              key: "timezone_language",
              title: "时区与语言",
              status: "pass",
              summary: `${lastCheck.timezone ?? "UTC"} · ${lastCheck.country === "JP" ? "ja-JP" : "en-US"}`,
              detail: "窗口时间和网页语言都会自动跟随代理所在地区，不会暴露本机时区。",
            };

  const webrtc: EnvironmentCheckItem = {
    key: "webrtc",
    title: "真实 IP 保护",
    status: "pass",
    summary: "已开启防泄露保护",
    detail: "已限制网页探测本机真实网络地址，防止绕过代理暴露本地 IP。",
  };

  const disableIpv6 = profile.disableIpv6 ?? true;
  const ipv6Dns: EnvironmentCheckItem = !disableIpv6
    ? {
        key: "ipv6_dns",
        title: "IPv6 与出口纯净度",
        status: "fail",
        summary: "未关闭 IPv6",
        detail: "建议在「环境设置」中关闭 IPv6，避免部分请求绕过代理或导致地区识别异常。",
      }
    : lastCheck?.exitIpv6
      ? {
          key: "ipv6_dns",
          title: "IPv6 与出口纯净度",
          status: "fail",
          summary: `检测到 IPv6 出口（${lastCheck.exitIpv6}）`,
          detail: "当前代理服务器本身开启了 IPv6 出口，建议在代理服务端关闭 IPv6 以避免异常。",
        }
      : win.proxy.mode === "system"
        ? {
            key: "ipv6_dns",
            title: "IPv6 与出口纯净度",
            status: "warn",
            summary: "当前直连本机网络",
            detail: "未绑定独立代理，窗口将直接使用本机网络出口；建议为窗口配置专属代理。",
          }
        : !lastCheck || !lastCheck.ok || !lastCheck.ipv6Checked
          ? {
              key: "ipv6_dns",
              title: "IPv6 与出口纯净度",
              status: "warn",
              summary: "尚未检查 IPv6 出口",
              detail: "点击右上角「重新检测」，确认当前代理只走 IPv4 且不会暴露 IPv6。",
            }
          : {
              key: "ipv6_dns",
              title: "IPv6 与出口纯净度",
              status: "pass",
              summary: `仅走 IPv4 出口（${lastCheck.exitIp ?? "IPv4"}）`,
              detail: "实测未暴露 IPv6 地址，网页请求与域名解析均走代理，不泄露本地网络。",
            };

  return [tzLang, webrtc, ipv6Dns];
}

function mockRuntimeState(win: BrowserWindow): WindowRuntimeState {
  const pid = mockWindowRunning.get(win.id) ?? null;
  const size = mockProfileBytes.get(win.profileKey) ?? 0;
  const os = hostOs();
  const browserPath =
    win.profile.engine === "chrome"
      ? os === "windows"
        ? "C:\\Program Files\\Google\\Chrome\\Application\\chrome.exe"
        : "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome"
      : os === "windows"
        ? "C:\\Program Files\\Mozilla Firefox\\firefox.exe"
        : "/Applications/Firefox.app/Contents/MacOS/firefox";
  const profileDir =
    os === "windows"
      ? `C:\\Users\\demo\\AppData\\Roaming\\ccduo\\profiles\\${win.profileKey}`
      : `/Users/demo/Library/Application Support/ccduo/profiles/${win.profileKey}`;
  const savedProxy = mockProxyFingerprint(win.proxy);
  const launched = mockWindowLaunchedProxy.get(win.id) ?? null;
  let localSocks5Url: string | null = null;
  let activeProxyLabel: string | null = null;
  let proxyRestartRequired = false;
  if (pid !== null && launched) {
    localSocks5Url = launched.localSocks5Url;
    activeProxyLabel = launched.label;
    proxyRestartRequired = launched.fingerprint !== (savedProxy?.fingerprint ?? "");
  } else if (pid === null && savedProxy?.isSs && mockSsPinnedCli.has(savedProxy.fingerprint)) {
    const port = mockSsPorts.get(savedProxy.fingerprint);
    if (port) localSocks5Url = `socks5://127.0.0.1:${port}`;
  }
  return {
    windowId: win.id,
    status: pid !== null ? "running" : "stopped",
    pid,
    profileDir,
    profileExists: size > 0 || pid !== null,
    profileSizeBytes: size,
    browserInstalled: true,
    browserPath,
    localSocks5Url,
    activeProxyLabel,
    proxyRestartRequired,
    audit: mockAudit(win),
  };
}

function validateWindowInput(input: BrowserWindowInput, editingWindowId: string | null): void {
  const name = input.profile.name.trim();
  if (!name) throw "请填写浏览器名称";
  if ([...name].length > 40) throw "浏览器名称不能超过 40 个字符";
  if (state.windows.some((w) => w.id !== editingWindowId && w.profile.name.trim() === name)) {
    throw `浏览器窗口“${name}”已存在`;
  }
  const group = input.group.trim();
  if (group) {
    if ([...group].length > 24) throw "环境分组名称不能超过 24 个字符";
    if (/[/\\:*?"<>|\x00-\x1f]/.test(group)) throw '环境分组不能包含 / \\ : * ? " < > | 等特殊字符';
  }
  if (!input.profile.startupUrls.length || input.profile.startupUrls.some((u) => !/^https?:\/\//i.test(u))) {
    throw "启动网页需以 http:// 或 https:// 开头";
  }
  if (input.proxy.mode === "custom") {
    const c = input.proxy.custom;
    if (!c || !c.host.trim() || !c.port || c.port <= 0) throw "请填写代理主机与端口";
    if (c.protocol === "ss") {
      if (!isAllowedSsCipher(c.cipher)) throw "请选择支持的 SS 加密方式";
      const passErr = validateSsPassword(c.cipher, c.password);
      if (passErr) throw passErr;
    }
  } else if (input.proxy.mode === "pool") {
    if (!state.proxies.some((p) => p.id === input.proxy.poolProxyId)) throw "所选代理不在代理池中";
  }
  const aid = input.accountId?.trim() || null;
  if (aid) {
    const acc = state.accounts.find((a) => a.id === aid);
    if (!acc) throw "账号不存在";
    const taken = state.windows.find((w) => w.id !== editingWindowId && w.accountId === aid);
    if (taken) throw `账号“${acc.name}”已关联窗口“${taken.profile.name}”，请先解除关联或直接编辑该窗口`;
  }
}

function upsert(id: string, input: AccountInput): Account {
  const existing = state.accounts.find((a) => a.id === id);
  const existingWindowId = input.existingWindowId?.trim() || null;
  let boundExisting: BrowserWindow | null = null;

  if (existingWindowId) {
    const target = state.windows.find((w) => w.id === existingWindowId);
    if (!target) throw "浏览器窗口不存在";
    if (target.accountId && target.accountId !== id) {
      const owner = state.accounts.find((a) => a.id === target.accountId);
      throw `浏览器窗口“${target.profile.name}”已关联账号“${owner?.name ?? target.accountId}”，请先解除关联或选择其他窗口`;
    }
    for (const w of state.windows) {
      if (w.accountId === id && w.id !== target.id) {
        w.accountId = null;
      }
    }
    target.accountId = id;
    boundExisting = target;
  }

  const baseRuntime = input.runtime ?? existing?.runtime ?? defaultProviderRuntime();
  const configDir =
    baseRuntime.configDir ||
    (id === "default" ? "/Users/demo/.claude" : `/Users/demo/Library/Application Support/ccduo/instances/${id}`);
  const effectiveProxy = boundExisting ? clone(boundExisting.proxy) : clone(input.proxy);
  const effectiveBrowser = boundExisting ? clone(boundExisting.profile) : clone(input.browser);
  const account: Account = {
    id,
    name: input.name.trim(),
    source: existing?.source ?? "local",
    identity: existing?.identity ?? null,
    proxy: effectiveProxy,
    browser: effectiveBrowser,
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

  if (!boundExisting) {
    const linkedWin = state.windows.find((w) => w.accountId === id);
    if (linkedWin) {
      if (JSON.stringify(linkedWin.proxy) !== JSON.stringify(input.proxy)) {
        linkedWin.lastCheck = null;
      }
      linkedWin.proxy = clone(input.proxy);
      linkedWin.profile = clone(input.browser);
    } else {
      state.windows.push({
        id: `win-${id}`,
        code: nextEnvCode(),
        group: "默认分组",
        accountId: id,
        profileKey: id,
        proxy: clone(input.proxy),
        profile: clone(input.browser),
        lastCheck: null,
        createdAt: account.createdAt,
        lastLaunchedAt: null,
      });
    }
  }
  return account;
}

function importedT3Ids(): Set<string> {
  return new Set(
    state.accounts.map((a) => a.runtime?.t3InstanceId).filter((id): id is string => Boolean(id)),
  );
}

function resolveProxyUrl(proxy: ProxyConfig | null): { url: string; localSocks5Url: string | null; localHttpUrl: string | null } | null {
  if (!proxy || proxy.mode === "system") return null;
  if (proxy.mode === "custom" && proxy.custom?.host && proxy.custom.port) {
    if (proxy.custom.protocol === "ss") {
      const meta = mockProxyFingerprint(proxy);
      if (!meta) return null;
      mockSsPinnedCli.add(meta.fingerprint);
      const port = mockAcquireSsPort(meta.fingerprint);
      return {
        url: `http://127.0.0.1:${port}`,
        localSocks5Url: `socks5://127.0.0.1:${port}`,
        localHttpUrl: `http://127.0.0.1:${port}`,
      };
    }
    const scheme = proxy.custom.protocol === "socks5" ? "socks5h" : proxy.custom.protocol;
    return { url: `${scheme}://${proxy.custom.host}:${proxy.custom.port}`, localSocks5Url: null, localHttpUrl: null };
  }
  if (proxy.mode === "pool") {
    const p = state.proxies.find((x) => x.id === proxy.poolProxyId);
    if (!p) return null;
    if (p.protocol === "ss") {
      const meta = mockProxyFingerprint(proxy);
      if (!meta) return null;
      mockSsPinnedCli.add(meta.fingerprint);
      const port = mockAcquireSsPort(meta.fingerprint);
      return {
        url: `http://127.0.0.1:${port}`,
        localSocks5Url: `socks5://127.0.0.1:${port}`,
        localHttpUrl: `http://127.0.0.1:${port}`,
      };
    }
    const scheme = p.protocol === "socks5" ? "socks5h" : p.protocol;
    return { url: `${scheme}://${p.host}:${p.port}`, localSocks5Url: null, localHttpUrl: null };
  }
  return null;
}

function mockRuntimeLaunchInfo(account: Account): RuntimeLaunchInfo {
  const rt = account.runtime ?? defaultProviderRuntime();
  const bindMode =
    rt.configBindMode ??
    (account.id === "default"
      ? "autoHostDefault"
      : account.source === "t3Code" && !rt.configDir.trim()
        ? "defaultUnset"
        : "explicitPath");
  if (bindMode === "unverifiedExternal") {
    throw "该 T3 Code 实例未声明独立配置目录或使用了外部认证配置，请先在账号设置中完善配置后再生成启动命令";
  }

  const linkedWindow = state.windows.find((w) => w.accountId === account.id) ?? null;
  const boundProfile = linkedWindow?.profile ?? account.browser;
  const profileKey = linkedWindow?.profileKey ?? account.id;
  const configDir =
    rt.configDir ||
    (account.id === "default"
      ? "/Users/demo/.claude"
      : `/Users/demo/Library/Application Support/ccduo/instances/${account.id}`);
  const winConfigDir = configDir.startsWith("/Users/demo/")
    ? configDir.replace("/Users/demo/", "C:\\Users\\demo\\").replaceAll("/", "\\")
    : configDir;
  const includeConfigDir =
    bindMode === "defaultUnset"
      ? false
      : bindMode === "autoHostDefault"
        ? Boolean(account.identity?.explicitDefaultSlot)
        : true;
  const binary = rt.binaryPath || "claude";
  const resolvedProxy = rt.injectProxyEnv ? resolveProxyUrl(account.proxy) : null;
  const proxyUrl = resolvedProxy?.url ?? null;
  const injectBrowser = (rt.injectBrowserEnv ?? true) && Boolean(boundProfile);
  const posixBrowser = `/Users/demo/Library/Application Support/ccduo/launchers/${profileKey}.sh`;
  const winBrowserExe = "C:\\Program Files\\CCDuo\\ccduo.exe";
  const winBrowserCfg = `C:\\Users\\demo\\AppData\\Roaming\\ccduo\\launchers\\${profileKey}.json`;
  const modelFlag = rt.defaultModel ? ` --model '${rt.defaultModel}'` : "";
  const effortFlag = rt.effort ? ` --effort ${rt.effort}` : "";
  const cmdModelFlag = rt.defaultModel ? ` --model "${rt.defaultModel}"` : "";

  const scrubbedAuthKeys = [
    "ANTHROPIC_API_KEY",
    "ANTHROPIC_AUTH_TOKEN",
    "CLAUDE_CODE_OAUTH_TOKEN",
    "CLAUDE_CODE_USE_BEDROCK",
    "CLAUDE_CODE_USE_VERTEX",
    "CLAUDE_CODE_USE_FOUNDRY",
    "ANTHROPIC_FOUNDRY_API_KEY",
    "ANTHROPIC_FOUNDRY_RESOURCE",
    "ANTHROPIC_FOUNDRY_BASE_URL",
    "ANTHROPIC_PROFILE",
    "ANTHROPIC_BASE_URL",
    "CLAUDE_CODE_API_KEY_HELPER_TTL_MS",
  ];
  const presentExtraKeysUpper = new Set(
    Object.keys(rt.extraEnv ?? {}).map((k) => k.trim().toUpperCase()),
  );
  const unsetKeys = [
    ...(!includeConfigDir ? ["CLAUDE_CONFIG_DIR"] : []),
    ...scrubbedAuthKeys.filter((k) => !presentExtraKeysUpper.has(k)),
  ];

  const noProxy = "localhost,127.0.0.1,::1";
  const posixEnvParts = [
    ...(injectBrowser ? [`BROWSER='${posixBrowser}'`] : []),
    ...(includeConfigDir ? [`CLAUDE_CONFIG_DIR='${configDir}'`] : []),
    ...(proxyUrl
      ? [
          `HTTP_PROXY='${proxyUrl}'`,
          `HTTPS_PROXY='${proxyUrl}'`,
          `ALL_PROXY='${proxyUrl}'`,
          `NO_PROXY='${noProxy}'`,
          `http_proxy='${proxyUrl}'`,
          `https_proxy='${proxyUrl}'`,
          `no_proxy='${noProxy}'`,
        ]
      : []),
  ];
  const posixCmdParts = [
    ...(unsetKeys.length ? [`env ${unsetKeys.map((k) => `-u ${k}`).join(" ")}`] : []),
    ...posixEnvParts,
    `${binary}${modelFlag}${effortFlag}`,
  ];

  const psStatements = [
    ...unsetKeys.map((k) => `Remove-Item Env:${k} -ErrorAction SilentlyContinue`),
    ...(injectBrowser ? [`$env:BROWSER='${winBrowserExe}'`, `$env:CCDUO_BROWSER_LAUNCH_FILE='${winBrowserCfg}'`] : []),
    ...(includeConfigDir ? [`$env:CLAUDE_CONFIG_DIR='${winConfigDir}'`] : []),
    ...(proxyUrl
      ? [
          `$env:HTTP_PROXY='${proxyUrl}'`,
          `$env:HTTPS_PROXY='${proxyUrl}'`,
          `$env:ALL_PROXY='${proxyUrl}'`,
          `$env:NO_PROXY='${noProxy}'`,
        ]
      : []),
    `${binary}${modelFlag}${effortFlag}`,
  ];

  const cmdStatements = [
    ...unsetKeys.map((k) => `set "${k}="`),
    ...(injectBrowser ? [`set "BROWSER=${winBrowserExe}"`, `set "CCDUO_BROWSER_LAUNCH_FILE=${winBrowserCfg}"`] : []),
    ...(includeConfigDir ? [`set "CLAUDE_CONFIG_DIR=${winConfigDir}"`] : []),
    ...(proxyUrl
      ? [
          `set "HTTP_PROXY=${proxyUrl}"`,
          `set "HTTPS_PROXY=${proxyUrl}"`,
          `set "ALL_PROXY=${proxyUrl}"`,
          `set "NO_PROXY=${noProxy}"`,
        ]
      : []),
    `${binary}${cmdModelFlag}${effortFlag}`,
  ];

  const isWinHost = hostOs() === "windows";
  return {
    configDir,
    binary,
    defaultShell: isWinHost ? "powerShell" : "posix",
    posixCommand: posixCmdParts.join(" "),
    powershellCommand: psStatements.join("; "),
    cmdCommand: cmdStatements.join(" && "),
    envKeys: [
      ...(includeConfigDir ? ["CLAUDE_CONFIG_DIR"] : []),
      ...(injectBrowser ? ["BROWSER"] : []),
      ...(proxyUrl ? ["HTTP_PROXY", "HTTPS_PROXY", "ALL_PROXY", "NO_PROXY", "http_proxy", "https_proxy", "no_proxy"] : []),
    ],
    proxyApplied: Boolean(proxyUrl),
    localSocks5Url: resolvedProxy?.localSocks5Url ?? null,
    localHttpUrl: resolvedProxy?.localHttpUrl ?? null,
    browserApplied: injectBrowser,
    boundBrowserName: boundProfile?.name ?? null,
    boundBrowserEngine: boundProfile?.engine ?? null,
    settingsBrowserOverride: null,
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
    updatedAccount: clone(account),
  };
}

function testConnection(proxy: ProxyConfig): ConnectionResult {
  if (proxy.mode === "system") {
    return {
      ok: true,
      latencyMs: 86,
      exitIp: "198.51.100.7",
      country: "SG",
      region: "Central Singapore",
      city: "Singapore",
      timezone: "Asia/Singapore",
      message: "出口 IP 198.51.100.7 · SG",
    };
  }
  const poolEntry = proxy.mode === "pool" ? state.proxies.find((x) => x.id === proxy.poolProxyId) : null;
  const host = proxy.mode === "custom" ? proxy.custom?.host : poolEntry?.host;
  // 203.0.113.0/24 is TEST-NET-3: never routable, so the demo shows a failure.
  if (host?.startsWith("203.0.113.")) {
    return { ok: false, latencyMs: null, exitIp: null, country: null, region: null, city: null, timezone: null, message: "连接超时" };
  }
  if (poolEntry?.country === "JP" || host === "127.0.0.1") {
    return {
      ok: true,
      latencyMs: 96,
      exitIp: "198.51.100.42",
      country: "JP",
      region: "Tokyo",
      city: "Tokyo",
      timezone: "Asia/Tokyo",
      message: "出口 IP 198.51.100.42 · JP",
    };
  }
  return {
    ok: true,
    latencyMs: 142,
    exitIp: "192.0.2.15",
    country: "US",
    region: "California",
    city: "Los Angeles",
    timezone: "America/Los_Angeles",
    message: "出口 IP 192.0.2.15 · US",
  };
}

function shouldFailMockLaunch(): boolean {
  try {
    return localStorage.getItem("ccduoMockLaunch") === "fail";
  } catch {
    return false;
  }
}

export async function mockBackend(command: string, args: Record<string, unknown> = {}): Promise<unknown> {
  await delay(
    command === "test_connection" || command === "launch_browser" || command === "launch_window" || command === "check_window"
      ? 350
      : 60,
  );
  switch (command) {
    case "get_snapshot":
      return clone(state);
    case "refresh_accounts_identity": {
      const active = state.accounts.filter((a) => a.status === "active").length;
      return {
        snapshot: clone(state),
        checked: state.accounts.length,
        active,
        unavailable: 0,
        unavailableReason: null,
      } satisfies IdentityRefreshResult;
    }
    case "create_account":
      return clone(upsert(`acc-${Date.now().toString(36)}`, args.input as AccountInput));
    case "update_account":
      return clone(upsert(args.id as string, args.input as AccountInput));
    case "switch_account":
      state.currentAccountId = args.id as string;
      return clone(state);
    case "delete_account": {
      const id = args.id as string;
      if (id === "default") throw "默认账号不能删除";
      const idx = state.accounts.findIndex((a) => a.id === id);
      if (idx < 0) throw "账号不存在";
      if (state.accounts.length <= 1) throw "至少需要保留一个账号";
      state.accounts.splice(idx, 1);
      for (const win of state.windows) {
        if (win.accountId === id) {
          win.accountId = null;
        }
      }
      if (state.currentAccountId === id) {
        const fallback = state.accounts.find((a) => a.id === "default") ?? state.accounts[0];
        state.currentAccountId = fallback ? fallback.id : "default";
      }
      return clone(state);
    }
    case "launch_browser": {
      const account = state.accounts.find((a) => a.id === args.id);
      if (!account) throw "账号不存在";
      if (shouldFailMockLaunch()) throw "未找到 Google Chrome，请确认已安装。";
      account.status = account.status === "active" ? "active" : "pendingLogin";
      const linked = state.windows.find((w) => w.accountId === account.id);
      if (linked) {
        if (!mockWindowRunning.has(linked.id)) {
          mockWindowRunning.set(linked.id, mockNextPid++);
        }
        linked.lastLaunchedAt = Date.now();
        if (!mockProfileBytes.has(linked.profileKey)) {
          mockProfileBytes.set(linked.profileKey, 8 * 1024 * 1024);
        }
      }
      return clone(account);
    }
    case "create_window": {
      const input = args.input as BrowserWindowInput;
      validateWindowInput(input, null);
      const id = `win-${Date.now().toString(36)}-${state.windows.length + 1}`;
      const accountId = input.accountId?.trim() || null;
      const win: BrowserWindow = {
        id,
        code: nextEnvCode(),
        group: input.group.trim() || "默认分组",
        accountId,
        profileKey: id,
        proxy: clone(input.proxy),
        profile: { ...clone(input.profile), name: input.profile.name.trim() },
        lastCheck: null,
        createdAt: Date.now(),
        lastLaunchedAt: null,
      };
      state.windows.push(win);
      if (accountId) {
        const acc = state.accounts.find((a) => a.id === accountId);
        if (acc) {
          acc.browser = clone(win.profile);
          acc.proxy = clone(win.proxy);
        }
      }
      return clone(state);
    }
    case "update_window": {
      const id = args.id as string;
      const input = args.input as BrowserWindowInput;
      validateWindowInput(input, id);
      const win = state.windows.find((w) => w.id === id);
      if (!win) throw "浏览器窗口不存在";
      const oldAccountId = win.accountId;
      const newAccountId = input.accountId?.trim() || null;
      if (JSON.stringify(win.proxy) !== JSON.stringify(input.proxy)) {
        win.lastCheck = null;
      }
      win.group = input.group.trim() || "默认分组";
      win.accountId = newAccountId;
      win.proxy = clone(input.proxy);
      win.profile = { ...clone(input.profile), name: input.profile.name.trim() };

      if (oldAccountId && oldAccountId !== newAccountId) {
        const prevAcc = state.accounts.find((a) => a.id === oldAccountId);
        if (prevAcc) prevAcc.browser = null;
      }
      if (newAccountId) {
        const nextAcc = state.accounts.find((a) => a.id === newAccountId);
        if (nextAcc) {
          nextAcc.browser = clone(win.profile);
          nextAcc.proxy = clone(win.proxy);
        }
      }
      return clone(state);
    }
    case "delete_window": {
      const id = args.id as string;
      const removeProfileData = Boolean(args.removeProfileData);
      if (mockWindowRunning.has(id)) {
        throw "该窗口正在运行，请先停止浏览器后再删除";
      }
      const idx = state.windows.findIndex((w) => w.id === id);
      if (idx < 0) throw "浏览器窗口不存在";
      const [removed] = state.windows.splice(idx, 1);
      if (removed.accountId) {
        const acc = state.accounts.find((a) => a.id === removed.accountId);
        if (acc) acc.browser = null;
      }
      if (removeProfileData) {
        mockProfileBytes.delete(removed.profileKey);
      }
      return clone(state);
    }
    case "get_window_statuses":
      return clone(state.windows.map(mockRuntimeState));
    case "launch_window": {
      const id = args.id as string;
      const win = state.windows.find((w) => w.id === id);
      if (!win) throw "浏览器窗口不存在";
      if (shouldFailMockLaunch()) throw "未找到 Google Chrome，请确认已安装。";
      if (!mockWindowRunning.has(id)) {
        mockWindowRunning.set(id, mockNextPid++);
        const meta = mockProxyFingerprint(win.proxy);
        if (meta) {
          const localSocks5Url = meta.isSs ? `socks5://127.0.0.1:${mockAcquireSsPort(meta.fingerprint)}` : null;
          mockWindowLaunchedProxy.set(id, {
            fingerprint: meta.fingerprint,
            label: meta.label,
            localSocks5Url,
          });
        } else {
          mockWindowLaunchedProxy.set(id, { fingerprint: "", label: "跟随系统", localSocks5Url: null });
        }
      }
      win.lastLaunchedAt = Date.now();
      if (!mockProfileBytes.has(win.profileKey) || mockProfileBytes.get(win.profileKey) === 0) {
        mockProfileBytes.set(win.profileKey, 6 * 1024 * 1024);
      }
      return clone(mockRuntimeState(win));
    }
    case "stop_window": {
      const id = args.id as string;
      const win = state.windows.find((w) => w.id === id);
      if (!win) throw "浏览器窗口不存在";
      mockWindowRunning.delete(id);
      mockWindowLaunchedProxy.delete(id);
      return clone(mockRuntimeState(win));
    }
    case "check_window": {
      const id = args.id as string;
      const win = state.windows.find((w) => w.id === id);
      if (!win) throw "浏览器窗口不存在";
      const conn = testConnection(win.proxy);
      const exitCheck: WindowExitCheck = {
        ok: conn.ok,
        exitIp: conn.exitIp,
        exitIpv6: conn.exitIpv6 ?? null,
        ipv6Checked: conn.ok,
        country: conn.country,
        region: conn.region ?? null,
        city: conn.city ?? null,
        timezone: conn.timezone ?? null,
        latencyMs: conn.latencyMs,
        message: conn.message,
        checkedAt: Date.now(),
      };
      win.lastCheck = exitCheck;
      const report: WindowCheckReport = {
        windowId: id,
        runtime: mockRuntimeState(win),
        exitCheck,
      };
      return clone(report);
    }
    case "open_window_profile_dir":
      return undefined;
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
        const isPrimaryDefault = inst.instanceId === "claudeAgent";
        const configBindMode = inst.hasExternalAuth
          ? "unverifiedExternal"
          : inst.configDir
            ? "explicitPath"
            : isPrimaryDefault
              ? "defaultUnset"
              : "unverifiedExternal";
        state.accounts.push({
          id: `acc-${inst.instanceId}`,
          name: inst.displayName,
          source: "t3Code",
          identity:
            configBindMode === "unverifiedExternal"
              ? null
              : isPrimaryDefault && ready
                ? {
                    label: "demo · demo@example.com",
                    email: "demo@example.com",
                    plan: "Claude Pro",
                    authMethod: "claude.ai",
                    explicitDefaultSlot: false,
                  }
                : null,
          proxy: { mode: "system", custom: null, poolProxyId: null },
          browser: null,
          runtime: defaultProviderRuntime({
            t3InstanceId: inst.instanceId,
            configDir: inst.configDir ?? (isPrimaryDefault && !inst.hasExternalAuth ? "/Users/demo/.claude" : ""),
            binaryPath: inst.binaryPath ?? "",
            defaultModel: inst.defaultModel ?? "",
            externalConfig: true,
            configBindMode,
          }),
          status: isPrimaryDefault && configBindMode !== "unverifiedExternal" && ready ? "active" : "empty",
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
