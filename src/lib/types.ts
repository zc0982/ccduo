/** Mirrors the serde models in `src-tauri/src/model.rs` (camelCase). */

export type ProxyMode = "system" | "custom" | "pool";
export type ProxyProtocol = "socks5" | "http" | "https" | "ss";
export type IpVersion = "ipv4" | "ipv6";
export type IpChecker = "ip2location" | "ipinfo" | "ipapi";

export interface CustomProxy {
  protocol: ProxyProtocol;
  host: string;
  port: number | null;
  username: string;
  password: string;
  cipher?: string;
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
  cipher?: string;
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
  disableIpv6?: boolean;
}

export type AccountStatus = "empty" | "pendingLogin" | "active";
export type AccountSource = "local" | "t3Code";
export type WorkspaceLinkMode = "sharedAssets" | "isolated";
export type ShellKind = "posix" | "powerShell" | "cmd";

export type ConfigBindMode = "autoHostDefault" | "defaultUnset" | "explicitPath" | "unverifiedExternal";

export interface Identity {
  label: string;
  email?: string | null;
  plan?: string | null;
  authMethod?: string | null;
  explicitDefaultSlot?: boolean;
}

export interface ProviderRuntime {
  t3InstanceId: string | null;
  configDir: string;
  binaryPath: string;
  defaultModel: string;
  effort: string | null;
  fastMode: boolean;
  injectProxyEnv: boolean;
  injectBrowserEnv?: boolean;
  extraEnv: Record<string, string>;
  workspaceMode: WorkspaceLinkMode;
  externalConfig: boolean;
  configBindMode?: ConfigBindMode | null;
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
  loginRequestedAt?: number;
}

export interface AccountInput {
  name: string;
  proxy: ProxyConfig;
  browser: BrowserProfile;
  runtime?: ProviderRuntime | null;
  /** Bind this account to an existing BrowserWindow instead of creating a new one. */
  existingWindowId?: string | null;
}

export type WindowRunStatus = "running" | "stopped";

export type AuditStatus = "pass" | "warn" | "fail";

export interface EnvironmentCheckItem {
  key: string;
  title: string;
  status: AuditStatus;
  summary: string;
  detail: string;
}

export interface WindowExitCheck {
  ok: boolean;
  exitIp: string | null;
  exitIpv6?: string | null;
  ipv6Checked?: boolean;
  country: string | null;
  region: string | null;
  city: string | null;
  timezone: string | null;
  latencyMs: number | null;
  message: string;
  checkedAt: number;
}

export interface BrowserWindow {
  id: string;
  code: string;
  group: string;
  accountId: string | null;
  profileKey: string;
  proxy: ProxyConfig;
  profile: BrowserProfile;
  lastCheck: WindowExitCheck | null;
  createdAt: number;
  lastLaunchedAt: number | null;
}

export interface BrowserWindowInput {
  group: string;
  accountId: string | null;
  proxy: ProxyConfig;
  profile: BrowserProfile;
}

export interface WindowRuntimeState {
  windowId: string;
  status: WindowRunStatus;
  pid: number | null;
  profileDir: string;
  profileExists: boolean;
  profileSizeBytes: number;
  browserInstalled: boolean;
  browserPath: string | null;
  localSocks5Url?: string | null;
  activeProxyLabel?: string | null;
  proxyRestartRequired?: boolean;
  audit?: EnvironmentCheckItem[];
}

export interface WindowCheckReport {
  windowId: string;
  runtime: WindowRuntimeState;
  exitCheck: WindowExitCheck;
}

export interface AppSnapshot {
  accounts: Account[];
  currentAccountId: string;
  proxies: PoolProxy[];
  windows: BrowserWindow[];
}

export interface ConnectionResult {
  ok: boolean;
  latencyMs: number | null;
  /** Exit IP reported by the checker service, when reachable. */
  exitIp: string | null;
  exitIpv6?: string | null;
  ipv6Checked?: boolean;
  country: string | null;
  region?: string | null;
  city?: string | null;
  timezone?: string | null;
  message: string;
  localSocks5Url?: string | null;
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
  hasExternalAuth?: boolean;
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
  localSocks5Url?: string | null;
  localHttpUrl?: string | null;
  browserApplied?: boolean;
  boundBrowserName?: string | null;
  boundBrowserEngine?: BrowserEngine | null;
  settingsBrowserOverride?: string | null;
  linkOutcomes: AssetLinkOutcome[];
  updatedAccount?: Account | null;
}

export interface IdentityRefreshResult {
  snapshot: AppSnapshot;
  checked: number;
  active: number;
  unavailable: number;
  unavailableReason: string | null;
}

export interface T3TypographySettings {
  synced: boolean;
  fontFamilySans: string;
  fontFamilyCode: string;
  fontSizeInterface: number;
  fontSizeCode: number;
  fontSmoothing: boolean;
}
