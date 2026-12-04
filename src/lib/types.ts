/** Mirrors the serde models in `src-tauri/src/model.rs` (camelCase). */

export type ProxyMode = "system" | "custom" | "pool";
export type ProxyProtocol = "socks5" | "http" | "https";
export type IpVersion = "ipv4" | "ipv6";
export type IpChecker = "ip2location" | "ipinfo" | "ipapi";

export interface CustomProxy {
  protocol: ProxyProtocol;
  host: string;
  port: number | null;
  username: string;
  password: string;
  ipVersion: IpVersion;
  refreshUrl: string;
  checker: IpChecker;
}

export interface ProxyConfig {
  mode: ProxyMode;
  custom: CustomProxy | null;
  poolProxyId: string | null;
}

export interface PoolProxy {
  id: string;
  name: string;
  country: string;
  countryName: string;
  protocol: ProxyProtocol;
  host: string;
  port: number;
}

export type BrowserOs = "macos" | "windows" | "linux";
export type BrowserEngine = "chrome" | "firefox";
export type MatchMode = "ip" | "custom";
export type GeoPrompt = "ask" | "allow" | "block";

export interface BrowserProfile {
  name: string;
  os: BrowserOs;
  osVersion: string;
  engine: BrowserEngine;
  engineVersion: string;
  userAgent: string;
  startupUrls: string[];
  language: MatchMode;
  uiLanguage: MatchMode;
  timezone: MatchMode;
  geoPrompt: GeoPrompt;
  geolocation: MatchMode;
  sound: boolean;
}

export type AccountStatus = "empty" | "pendingLogin" | "active";
export type AccountSource = "local" | "t3Code";
export type WorkspaceLinkMode = "sharedAssets" | "isolated";
export type ShellKind = "posix" | "powerShell" | "cmd";

export interface Identity {
  label: string;
}

export interface ProviderRuntime {
  t3InstanceId: string | null;
  configDir: string;
  binaryPath: string;
  defaultModel: string;
  effort: string | null;
  fastMode: boolean;
  injectProxyEnv: boolean;
  extraEnv: Record<string, string>;
  workspaceMode: WorkspaceLinkMode;
  externalConfig: boolean;
}

export interface Account {
  id: string;
  name: string;
  source?: AccountSource;
  identity: Identity | null;
  proxy: ProxyConfig | null;
  browser: BrowserProfile | null;
  runtime?: ProviderRuntime | null;
  status: AccountStatus;
  createdAt: number;
}

export interface AccountInput {
  name: string;
  proxy: ProxyConfig;
  browser: BrowserProfile;
  runtime?: ProviderRuntime | null;
}

export interface AppSnapshot {
  accounts: Account[];
  currentAccountId: string;
  proxies: PoolProxy[];
}

export interface ConnectionResult {
  ok: boolean;
  latencyMs: number | null;
  /** Exit IP reported by the checker service, when reachable. */
  exitIp: string | null;
  country: string | null;
  message: string;
}

export interface WorkspaceSummary {
  /** Absolute path of the Claude Code config directory. */
  path: string;
  /** `~`-relative form for display. */
  displayPath: string;
  skills: number;
  plugins: number;
  mcpServers: number;
  projects: number;
  sessions: number;
  cacheBytes: number;
}

export interface T3DetectionSummary {
  detected: boolean;
  rootPath: string | null;
  total: number;
  unimported: number;
}

export interface T3DiscoveredInstance {
  instanceId: string;
  displayName: string;
  enabled: boolean;
  installed: boolean;
  version: string | null;
  status: string | null;
  defaultModel: string | null;
  configDir: string | null;
  binaryPath: string | null;
  checkedAt: string | null;
  alreadyImported: boolean;
}

export interface AssetLinkOutcome {
  name: string;
  kind: string;
  status: string;
  detail: string | null;
}

export interface RuntimeLaunchInfo {
  configDir: string;
  binary: string;
  defaultShell: ShellKind;
  posixCommand: string;
  powershellCommand: string;
  cmdCommand: string;
  envKeys: string[];
  proxyApplied: boolean;
  linkOutcomes: AssetLinkOutcome[];
}

export interface T3TypographySettings {
  synced: boolean;
  fontFamilySans: string;
  fontFamilyCode: string;
  fontSizeInterface: number;
  fontSizeCode: number;
  fontSmoothing: boolean;
}
