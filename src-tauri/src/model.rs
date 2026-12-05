//! Serde models shared with the frontend (`src/lib/types.ts`). Field names are camelCase on the wire.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ProxyMode {
    System,
    Custom,
    Pool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ProxyProtocol {
    Socks5,
    Http,
    Https,
    Ss,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum IpVersion {
    Ipv4,
    Ipv6,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum IpChecker {
    Ip2location,
    Ipinfo,
    Ipapi,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CustomProxy {
    pub protocol: ProxyProtocol,
    pub host: String,
    pub port: Option<u16>,
    #[serde(default)]
    pub username: String,
    #[serde(default)]
    pub password: String,
    #[serde(default)]
    pub cipher: String,
    pub ip_version: IpVersion,
    #[serde(default)]
    pub refresh_url: String,
    pub checker: IpChecker,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProxyConfig {
    pub mode: ProxyMode,
    pub custom: Option<CustomProxy>,
    pub pool_proxy_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PoolProxy {
    pub id: String,
    pub name: String,
    pub country: String,
    pub country_name: String,
    pub protocol: ProxyProtocol,
    pub host: String,
    pub port: u16,
    #[serde(default)]
    pub username: String,
    #[serde(default)]
    pub password: String,
    #[serde(default)]
    pub cipher: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum BrowserOs {
    Macos,
    Windows,
    Linux,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum BrowserEngine {
    Chrome,
    Firefox,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MatchMode {
    Ip,
    Custom,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum GeoPrompt {
    Ask,
    Allow,
    Block,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BrowserProfile {
    pub name: String,
    pub os: BrowserOs,
    pub os_version: String,
    pub engine: BrowserEngine,
    pub engine_version: String,
    pub user_agent: String,
    pub startup_urls: Vec<String>,
    pub language: MatchMode,
    pub ui_language: MatchMode,
    pub timezone: MatchMode,
    pub geo_prompt: GeoPrompt,
    pub geolocation: MatchMode,
    pub sound: bool,
    #[serde(default = "default_true")]
    pub disable_ipv6: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum AccountStatus {
    Empty,
    PendingLogin,
    Active,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Identity {
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub email: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plan: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auth_method: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub explicit_default_slot: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ConfigBindMode {
    /// Built-in default account: probes unset CLAUDE_CONFIG_DIR first, then explicit ~/.claude.
    AutoHostDefault,
    /// Explicitly bound to the default unset CLAUDE_CONFIG_DIR slot (e.g. T3 primary instance without homePath).
    DefaultUnset,
    /// Explicitly bound to CLAUDE_CONFIG_DIR=<config_dir> (including explicit ~/.claude and isolated dirs).
    ExplicitPath,
    /// Imported external instance whose config dir cannot be safely confirmed; probe returns Unavailable.
    UnverifiedExternal,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum AccountSource {
    #[default]
    Local,
    T3Code,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum WorkspaceLinkMode {
    #[default]
    SharedAssets,
    Isolated,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ShellKind {
    Posix,
    PowerShell,
    Cmd,
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ProviderRuntime {
    #[serde(default)]
    pub t3_instance_id: Option<String>,
    #[serde(default)]
    pub config_dir: String,
    #[serde(default)]
    pub binary_path: String,
    #[serde(default)]
    pub default_model: String,
    #[serde(default)]
    pub effort: Option<String>,
    #[serde(default)]
    pub fast_mode: bool,
    #[serde(default = "default_true")]
    pub inject_proxy_env: bool,
    #[serde(default = "default_true")]
    pub inject_browser_env: bool,
    #[serde(default)]
    pub extra_env: BTreeMap<String, String>,
    #[serde(default)]
    pub workspace_mode: WorkspaceLinkMode,
    #[serde(default)]
    pub external_config: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub config_bind_mode: Option<ConfigBindMode>,
}

impl Default for ProviderRuntime {
    fn default() -> Self {
        Self {
            t3_instance_id: None,
            config_dir: String::new(),
            binary_path: String::new(),
            default_model: String::new(),
            effort: None,
            fast_mode: false,
            inject_proxy_env: true,
            inject_browser_env: true,
            extra_env: BTreeMap::new(),
            workspace_mode: WorkspaceLinkMode::SharedAssets,
            external_config: false,
            config_bind_mode: None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Account {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub source: AccountSource,
    pub identity: Option<Identity>,
    pub proxy: Option<ProxyConfig>,
    pub browser: Option<BrowserProfile>,
    #[serde(default)]
    pub runtime: Option<ProviderRuntime>,
    pub status: AccountStatus,
    pub created_at: u64,
    #[serde(default)]
    pub login_requested_at: u64,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AccountInput {
    pub name: String,
    pub proxy: ProxyConfig,
    pub browser: BrowserProfile,
    #[serde(default)]
    pub runtime: Option<ProviderRuntime>,
    /// When set, bind this account to an existing `BrowserWindow` (preserving its
    /// `profile_key`, cookies/login state, proxy, and exit check) instead of creating one.
    #[serde(default)]
    pub existing_window_id: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum WindowRunStatus {
    Running,
    #[default]
    Stopped,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum AuditStatus {
    Pass,
    Warn,
    Fail,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct EnvironmentCheckItem {
    pub key: String,
    pub title: String,
    pub status: AuditStatus,
    pub summary: String,
    pub detail: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct WindowExitCheck {
    pub ok: bool,
    pub exit_ip: Option<String>,
    #[serde(default)]
    pub exit_ipv6: Option<String>,
    #[serde(default)]
    pub ipv6_checked: bool,
    pub country: Option<String>,
    pub region: Option<String>,
    pub city: Option<String>,
    pub timezone: Option<String>,
    pub latency_ms: Option<u64>,
    pub message: String,
    pub checked_at: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BrowserWindow {
    pub id: String,
    #[serde(default)]
    pub code: String,
    #[serde(default)]
    pub group: String,
    #[serde(default)]
    pub account_id: Option<String>,
    #[serde(default)]
    pub profile_key: String,
    pub proxy: ProxyConfig,
    pub profile: BrowserProfile,
    #[serde(default)]
    pub last_check: Option<WindowExitCheck>,
    #[serde(default)]
    pub created_at: u64,
    #[serde(default)]
    pub last_launched_at: Option<u64>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BrowserWindowInput {
    #[serde(default)]
    pub group: String,
    #[serde(default)]
    pub account_id: Option<String>,
    pub proxy: ProxyConfig,
    pub profile: BrowserProfile,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WindowRuntimeState {
    pub window_id: String,
    pub status: WindowRunStatus,
    pub pid: Option<u32>,
    pub profile_dir: String,
    pub profile_exists: bool,
    pub profile_size_bytes: u64,
    pub browser_installed: bool,
    pub browser_path: Option<String>,
    pub local_socks5_url: Option<String>,
    pub active_proxy_label: Option<String>,
    pub proxy_restart_required: bool,
    pub audit: Vec<EnvironmentCheckItem>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WindowCheckReport {
    pub window_id: String,
    pub runtime: WindowRuntimeState,
    pub exit_check: WindowExitCheck,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppSnapshot {
    pub accounts: Vec<Account>,
    pub current_account_id: String,
    pub proxies: Vec<PoolProxy>,
    #[serde(default)]
    pub windows: Vec<BrowserWindow>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ConnectionResult {
    pub ok: bool,
    pub latency_ms: Option<u64>,
    pub exit_ip: Option<String>,
    pub exit_ipv6: Option<String>,
    pub ipv6_checked: bool,
    pub country: Option<String>,
    pub region: Option<String>,
    pub city: Option<String>,
    pub timezone: Option<String>,
    pub message: String,
    pub local_socks5_url: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceSummary {
    /// Absolute path, used for opening.
    pub path: String,
    /// `~`-relative path for display.
    pub display_path: String,
    pub skills: u32,
    pub plugins: u32,
    pub mcp_servers: u32,
    pub projects: u32,
    pub sessions: u32,
    pub cache_bytes: u64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct T3DetectionSummary {
    pub detected: bool,
    pub root_path: Option<String>,
    pub total: u32,
    pub unimported: u32,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct T3DiscoveredInstance {
    pub instance_id: String,
    pub display_name: String,
    pub enabled: bool,
    pub installed: bool,
    pub version: Option<String>,
    pub status: Option<String>,
    pub default_model: Option<String>,
    pub config_dir: Option<String>,
    pub binary_path: Option<String>,
    pub checked_at: Option<String>,
    pub already_imported: bool,
    #[serde(default)]
    pub has_external_auth: bool,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct AssetLinkOutcome {
    pub name: String,
    pub kind: String,
    pub status: String,
    pub detail: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RuntimeLaunchInfo {
    pub config_dir: String,
    pub binary: String,
    pub default_shell: ShellKind,
    pub posix_command: String,
    pub powershell_command: String,
    pub cmd_command: String,
    pub env_keys: Vec<String>,
    pub proxy_applied: bool,
    pub local_socks5_url: Option<String>,
    pub local_http_url: Option<String>,
    pub browser_applied: bool,
    pub bound_browser_name: Option<String>,
    pub bound_browser_engine: Option<BrowserEngine>,
    pub settings_browser_override: Option<String>,
    pub link_outcomes: Vec<AssetLinkOutcome>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub updated_account: Option<Account>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct IdentityRefreshResult {
    pub snapshot: AppSnapshot,
    pub checked: u32,
    pub active: u32,
    pub unavailable: u32,
    pub unavailable_reason: Option<String>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct T3TypographySettings {
    pub synced: bool,
    pub font_family_sans: String,
    pub font_family_code: String,
    pub font_size_interface: u32,
    pub font_size_code: u32,
    pub font_smoothing: bool,
}

impl Default for T3TypographySettings {
    fn default() -> Self {
        Self {
            synced: false,
            font_family_sans: String::new(),
            font_family_code: String::new(),
            font_size_interface: 16,
            font_size_code: 13,
            font_smoothing: true,
        }
    }
}
