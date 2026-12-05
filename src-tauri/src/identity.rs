//! Read-only Claude Code CLI authentication & identity detection.
//! Queries `claude auth status --json` (strictly deserializing non-sensitive fields) and
//! matching OAuth display metadata from `.claude.json`. Never reads `.credentials.json` or any secrets.

use std::collections::BTreeMap;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use serde::de::IgnoredAny;
use serde::Deserialize;

use crate::model::{Account, AccountSource, ConfigBindMode, Identity, ProviderRuntime};
use crate::runtime;
pub use crate::runtime::is_auth_env_key;
use crate::store::DEFAULT_ACCOUNT_ID;

const DEFAULT_AUTH_STATUS_TIMEOUT: Duration = Duration::from_millis(3000);
const AUTH_POLL_INTERVAL: Duration = Duration::from_millis(15);
const PIPE_RECV_GRACE: Duration = Duration::from_millis(150);
const MAX_STATUS_STDOUT_BYTES: u64 = 64 * 1024;
const MAX_PROBE_WORKERS: usize = 4;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AccountAuthProbe {
    LoggedIn { identity: Identity },
    NotLoggedIn,
    Unavailable { reason: Option<String> },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TargetResolution {
    HostAutoDefault {
        home_dir: PathBuf,
        claude_dir: String,
    },
    HostDefaultUnset {
        home_dir: PathBuf,
    },
    ExplicitDir {
        config_dir: String,
        is_host_claude_dir: bool,
    },
    UnverifiedExternal {
        reason: String,
    },
    Unavailable {
        reason: String,
    },
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct CliAuthStatus {
    logged_in: bool,
    #[serde(default)]
    email: Option<String>,
    #[serde(default)]
    org_name: Option<String>,
    #[serde(default)]
    subscription_type: Option<String>,
    #[serde(default)]
    plan_tier: Option<String>,
    #[serde(default)]
    auth_method: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct OAuthAccountMeta {
    #[serde(default)]
    email_address: Option<String>,
    #[serde(default)]
    display_name: Option<String>,
    #[serde(default)]
    full_name: Option<String>,
    #[serde(default)]
    organization_name: Option<String>,
    #[serde(default)]
    organization_type: Option<String>,
}

/// Deserializes only presence/keys of authentication fields in `settings.json`,
/// never retaining any helper command or token value in memory.
#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SettingsAuthKeyPresence {
    #[serde(default)]
    api_key_helper: Option<IgnoredAny>,
    #[serde(default)]
    aws_auth_refresh: Option<IgnoredAny>,
    #[serde(default)]
    gcp_auth_refresh: Option<IgnoredAny>,
    #[serde(default)]
    env: BTreeMap<String, IgnoredAny>,
}

#[derive(Debug, Clone)]
enum CliProbeMode {
    Auto,
    #[cfg(test)]
    Fixed(String),
    #[cfg(test)]
    Disabled,
}

#[derive(Debug, Clone)]
struct ProbeOpts {
    cli: CliProbeMode,
    override_home_env: bool,
    timeout: Duration,
}

impl Default for ProbeOpts {
    fn default() -> Self {
        Self {
            cli: CliProbeMode::Auto,
            override_home_env: false,
            timeout: DEFAULT_AUTH_STATUS_TIMEOUT,
        }
    }
}

/// Resolves an account's exact Claude authentication slot.
/// Isolated and unverified external accounts never fall back to `~/.claude`.
pub fn resolve_account_target(account: &Account, home: Option<&Path>, data_dir: &Path) -> TargetResolution {
    let raw_cfg = account
        .runtime
        .as_ref()
        .map(|r| runtime::expand_tilde_path(&r.config_dir, home))
        .unwrap_or_default();
    let bind_mode = account.runtime.as_ref().and_then(|r| r.config_bind_mode);
    let t3_id = account
        .runtime
        .as_ref()
        .and_then(|r| r.t3_instance_id.as_deref());

    match bind_mode {
        Some(ConfigBindMode::UnverifiedExternal) => TargetResolution::UnverifiedExternal {
            reason: "外部 T3 实例未指定独立配置目录，无法自动核验身份".into(),
        },
        Some(ConfigBindMode::DefaultUnset) => match home {
            Some(h) => TargetResolution::HostDefaultUnset {
                home_dir: h.to_path_buf(),
            },
            None => TargetResolution::Unavailable {
                reason: "无法定位本机用户主目录".into(),
            },
        },
        Some(ConfigBindMode::AutoHostDefault) => {
            if !raw_cfg.is_empty() && !runtime::is_host_default_claude_dir(&raw_cfg, home) {
                return TargetResolution::ExplicitDir {
                    config_dir: raw_cfg,
                    is_host_claude_dir: false,
                };
            }
            match home {
                Some(h) => TargetResolution::HostAutoDefault {
                    home_dir: h.to_path_buf(),
                    claude_dir: runtime::clean_path_string(&h.join(".claude")),
                },
                None => TargetResolution::Unavailable {
                    reason: "无法定位本机用户主目录".into(),
                },
            }
        }
        Some(ConfigBindMode::ExplicitPath) => {
            let resolved = if !raw_cfg.is_empty() {
                raw_cfg
            } else if account.id != DEFAULT_ACCOUNT_ID {
                runtime::clean_path_string(&runtime::default_instance_dir(data_dir, &account.id))
            } else {
                return TargetResolution::UnverifiedExternal {
                    reason: "缺少显式配置目录路径".into(),
                };
            };
            let is_host = runtime::is_host_default_claude_dir(&resolved, home);
            TargetResolution::ExplicitDir {
                config_dir: resolved,
                is_host_claude_dir: is_host,
            }
        }
        None => {
            if account.id == DEFAULT_ACCOUNT_ID {
                if !raw_cfg.is_empty() && !runtime::is_host_default_claude_dir(&raw_cfg, home) {
                    return TargetResolution::ExplicitDir {
                        config_dir: raw_cfg,
                        is_host_claude_dir: false,
                    };
                }
                return match home {
                    Some(h) => TargetResolution::HostAutoDefault {
                        home_dir: h.to_path_buf(),
                        claude_dir: runtime::clean_path_string(&h.join(".claude")),
                    },
                    None => TargetResolution::Unavailable {
                        reason: "无法定位本机用户主目录".into(),
                    },
                };
            }

            if account.source == AccountSource::T3Code {
                if !raw_cfg.is_empty() {
                    let is_host = runtime::is_host_default_claude_dir(&raw_cfg, home);
                    return TargetResolution::ExplicitDir {
                        config_dir: raw_cfg,
                        is_host_claude_dir: is_host,
                    };
                }
                if t3_id == Some("claudeAgent") {
                    return match home {
                        Some(h) => TargetResolution::HostDefaultUnset {
                            home_dir: h.to_path_buf(),
                        },
                        None => TargetResolution::Unavailable {
                            reason: "无法定位本机用户主目录".into(),
                        },
                    };
                }
                return TargetResolution::UnverifiedExternal {
                    reason: "外部 T3 实例未指定独立配置目录，无法自动核验身份".into(),
                };
            }

            let is_external = account.runtime.as_ref().is_some_and(|r| r.external_config);
            if raw_cfg.is_empty() && is_external {
                return TargetResolution::UnverifiedExternal {
                    reason: "外部实例未指定配置目录，无法自动核验身份".into(),
                };
            }

            let resolved = if !raw_cfg.is_empty() {
                raw_cfg
            } else {
                runtime::clean_path_string(&runtime::default_instance_dir(data_dir, &account.id))
            };
            let is_host = runtime::is_host_default_claude_dir(&resolved, home);
            TargetResolution::ExplicitDir {
                config_dir: resolved,
                is_host_claude_dir: is_host,
            }
        }
    }
}

/// Probes a batch of accounts using a bounded worker pool so multi-account refreshes stay fast.
pub fn probe_batch<T: Send + Sync>(
    items: &[T],
    account_of: impl Fn(&T) -> &Account + Sync,
    home: Option<&Path>,
    data_dir: &Path,
) -> Vec<AccountAuthProbe> {
    if items.is_empty() {
        return Vec::new();
    }
    let worker_count = items.len().min(MAX_PROBE_WORKERS).max(1);
    let next_idx = AtomicUsize::new(0);
    let results: Vec<std::sync::Mutex<Option<AccountAuthProbe>>> =
        (0..items.len()).map(|_| std::sync::Mutex::new(None)).collect();

    std::thread::scope(|scope| {
        for _ in 0..worker_count {
            scope.spawn(|| loop {
                let idx = next_idx.fetch_add(1, Ordering::Relaxed);
                if idx >= items.len() {
                    break;
                }
                let probe = probe_account(account_of(&items[idx]), home, data_dir);
                if let Ok(mut slot) = results[idx].lock() {
                    *slot = Some(probe);
                }
            });
        }
    });

    results
        .into_iter()
        .map(|slot| {
            slot.into_inner()
                .ok()
                .flatten()
                .unwrap_or_else(|| AccountAuthProbe::Unavailable {
                    reason: Some("身份探测线程异常中止".into()),
                })
        })
        .collect()
}

pub fn probe_account(account: &Account, home: Option<&Path>, data_dir: &Path) -> AccountAuthProbe {
    probe_account_with_opts(account, home, data_dir, ProbeOpts::default())
}

fn probe_account_with_opts(
    account: &Account,
    home: Option<&Path>,
    data_dir: &Path,
    opts: ProbeOpts,
) -> AccountAuthProbe {
    let target = resolve_account_target(account, home, data_dir);
    let has_env_auth = has_auth_env(account.runtime.as_ref());

    match target {
        TargetResolution::UnverifiedExternal { reason } | TargetResolution::Unavailable { reason } => {
            AccountAuthProbe::Unavailable { reason: Some(reason) }
        }
        TargetResolution::HostDefaultUnset { home_dir } => {
            let Some(bin) = resolve_cli_binary(account, &opts.cli) else {
                return AccountAuthProbe::Unavailable {
                    reason: Some("未找到 Claude CLI".into()),
                };
            };
            match run_claude_auth_status(&bin, None, account.runtime.as_ref(), Some(&home_dir), opts.override_home_env, opts.timeout) {
                Ok(status) if status.logged_in => {
                    let oauth = read_oauth_meta(&home_dir.join(".claude.json"));
                    AccountAuthProbe::LoggedIn {
                        identity: build_identity(&status, oauth.as_ref(), false),
                    }
                }
                Ok(_) => AccountAuthProbe::NotLoggedIn,
                Err(err) => AccountAuthProbe::Unavailable { reason: Some(err) },
            }
        }
        TargetResolution::HostAutoDefault { home_dir, claude_dir } => {
            let Some(bin) = resolve_cli_binary(account, &opts.cli) else {
                return AccountAuthProbe::Unavailable {
                    reason: Some("未找到 Claude CLI".into()),
                };
            };

            let default_res = run_claude_auth_status(
                &bin,
                None,
                account.runtime.as_ref(),
                Some(&home_dir),
                opts.override_home_env,
                opts.timeout,
            );
            if let Ok(ref status) = default_res {
                if status.logged_in {
                    let oauth = read_oauth_meta(&home_dir.join(".claude.json"));
                    return AccountAuthProbe::LoggedIn {
                        identity: build_identity(status, oauth.as_ref(), false),
                    };
                }
            }

            let explicit_res = run_claude_auth_status(
                &bin,
                Some(&claude_dir),
                account.runtime.as_ref(),
                Some(&home_dir),
                opts.override_home_env,
                opts.timeout,
            );
            if let Ok(ref status) = explicit_res {
                if status.logged_in {
                    let oauth = read_oauth_meta(&Path::new(&claude_dir).join(".claude.json"));
                    return AccountAuthProbe::LoggedIn {
                        identity: build_identity(status, oauth.as_ref(), true),
                    };
                }
            }

            match (default_res, explicit_res) {
                (Ok(_), Ok(_)) => AccountAuthProbe::NotLoggedIn,
                (Err(e), _) | (_, Err(e)) => AccountAuthProbe::Unavailable { reason: Some(e) },
            }
        }
        TargetResolution::ExplicitDir {
            config_dir,
            is_host_claude_dir,
        } => {
            if !is_host_claude_dir && !has_env_auth && !Path::new(&config_dir).is_dir() {
                return AccountAuthProbe::NotLoggedIn;
            }
            let Some(bin) = resolve_cli_binary(account, &opts.cli) else {
                return AccountAuthProbe::Unavailable {
                    reason: Some("未找到 Claude CLI".into()),
                };
            };
            match run_claude_auth_status(
                &bin,
                Some(&config_dir),
                account.runtime.as_ref(),
                home,
                opts.override_home_env,
                opts.timeout,
            ) {
                Ok(status) if status.logged_in => {
                    if !is_host_claude_dir
                        && !has_env_auth
                        && status_is_non_oauth_or_emailless(&status)
                        && is_settings_shared_with_host_auth(Path::new(&config_dir), home)
                    {
                        return AccountAuthProbe::NotLoggedIn;
                    }
                    let oauth = read_oauth_meta(&Path::new(&config_dir).join(".claude.json"));
                    AccountAuthProbe::LoggedIn {
                        identity: build_identity(&status, oauth.as_ref(), is_host_claude_dir),
                    }
                }
                Ok(_) => AccountAuthProbe::NotLoggedIn,
                Err(err) => AccountAuthProbe::Unavailable { reason: Some(err) },
            }
        }
    }
}

fn resolve_cli_binary(account: &Account, mode: &CliProbeMode) -> Option<String> {
    match mode {
        CliProbeMode::Auto => {
            let custom = account
                .runtime
                .as_ref()
                .map(|r| r.binary_path.as_str())
                .unwrap_or("");
            Some(runtime::detect_claude_binary(custom))
        }
        #[cfg(test)]
        CliProbeMode::Fixed(bin) => Some(bin.clone()),
        #[cfg(test)]
        CliProbeMode::Disabled => None,
    }
}

fn has_auth_env(rt: Option<&ProviderRuntime>) -> bool {
    let Some(runtime) = rt else {
        return false;
    };
    runtime
        .extra_env
        .iter()
        .any(|(k, v)| !v.trim().is_empty() && is_auth_env_key(k))
}

fn status_is_non_oauth_or_emailless(status: &CliAuthStatus) -> bool {
    if clean_opt(status.email.as_deref()).is_none() {
        return true;
    }
    !is_oauth_auth_method(status.auth_method.as_deref())
}

fn is_oauth_auth_method(auth_method: Option<&str>) -> bool {
    matches!(
        auth_method.map(|m| m.trim().to_ascii_lowercase()).as_deref(),
        Some("claude.ai" | "oauth" | "claude_ai")
    )
}

fn is_settings_shared_with_host_auth(config_dir: &Path, home: Option<&Path>) -> bool {
    let Some(home_dir) = home else {
        return false;
    };
    let inst_settings = config_dir.join("settings.json");
    let host_settings = home_dir.join(".claude").join("settings.json");
    if !inst_settings.exists() || !host_settings.exists() {
        return false;
    }
    if !same_underlying_file(&inst_settings, &host_settings) {
        return false;
    }
    settings_file_defines_auth(&host_settings)
}

fn same_underlying_file(a: &Path, b: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if let (Ok(ma), Ok(mb)) = (fs::metadata(a), fs::metadata(b)) {
            if ma.dev() == mb.dev() && ma.ino() == mb.ino() {
                return true;
            }
        }
    }
    if let (Ok(ca), Ok(cb)) = (fs::canonicalize(a), fs::canonicalize(b)) {
        return ca == cb;
    }
    false
}

fn settings_file_defines_auth(path: &Path) -> bool {
    let Ok(raw) = fs::read_to_string(path) else {
        return false;
    };
    let Ok(parsed) = serde_json::from_str::<SettingsAuthKeyPresence>(&raw) else {
        return false;
    };
    parsed.api_key_helper.is_some()
        || parsed.aws_auth_refresh.is_some()
        || parsed.gcp_auth_refresh.is_some()
        || parsed.env.keys().any(|k| is_auth_env_key(k))
}

fn validate_cli_binary(binary: &str) -> Result<(), String> {
    let trimmed = binary.trim();
    if trimmed.is_empty() {
        return Err("Claude CLI 路径为空".into());
    }
    if trimmed.chars().any(|c| matches!(c, '\0' | '\r' | '\n' | '"')) {
        return Err("Claude CLI 路径包含非法字符".into());
    }
    #[cfg(windows)]
    {
        let lower = trimmed.to_ascii_lowercase();
        if (lower.ends_with(".cmd") || lower.ends_with(".bat"))
            && (trimmed.contains('\\') || trimmed.contains('/'))
            && !Path::new(trimmed).is_file()
        {
            return Err("指定的 Claude CLI 脚本不存在".into());
        }
    }
    Ok(())
}

fn build_status_command(binary: &str) -> Command {
    let mut cmd = Command::new(binary);
    cmd.args(["auth", "status", "--json"]);
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd
}

fn terminate_and_reap_child(child: &mut std::process::Child) {
    let pid = child.id();
    #[cfg(unix)]
    {
        let kill_bin = if Path::new("/bin/kill").is_file() {
            "/bin/kill"
        } else {
            "kill"
        };
        let pgid_arg = format!("-{pid}");
        let _ = Command::new(kill_bin)
            .args(["-9", &pgid_arg])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let pid_str = pid.to_string();
        let _ = Command::new("taskkill")
            .args(["/F", "/T", "/PID", &pid_str])
            .creation_flags(CREATE_NO_WINDOW)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
    let _ = child.kill();
    for _ in 0..4 {
        match child.try_wait() {
            Ok(Some(_)) | Err(_) => return,
            Ok(None) => std::thread::sleep(AUTH_POLL_INTERVAL),
        }
    }
}

fn run_claude_auth_status(
    binary: &str,
    config_dir_override: Option<&str>,
    rt: Option<&ProviderRuntime>,
    home: Option<&Path>,
    override_home_env: bool,
    timeout: Duration,
) -> Result<CliAuthStatus, String> {
    validate_cli_binary(binary)?;
    let mut cmd = build_status_command(binary.trim());
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());

    // Scrub parent auth variables so accounts never inherit unrelated credentials.
    for key in runtime::SCRUBBED_CLAUDE_ENV_KEYS {
        cmd.env_remove(key);
    }

    if let Some(runtime) = rt {
        for (k, v) in &runtime.extra_env {
            let key = k.trim();
            if runtime::is_valid_non_protected_env_key(key)
                && !key.eq_ignore_ascii_case("NO_COLOR")
                && !key.eq_ignore_ascii_case("FORCE_COLOR")
                && !key.eq_ignore_ascii_case("CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC")
            {
                cmd.env(key, v);
            }
        }
    }

    if override_home_env {
        if let Some(h) = home {
            cmd.env("HOME", h);
            #[cfg(windows)]
            cmd.env("USERPROFILE", h);
        }
    }

    let appdata = std::env::var_os("APPDATA").map(PathBuf::from);
    let local_appdata = std::env::var_os("LOCALAPPDATA").map(PathBuf::from);
    let path_env = runtime::augmented_path_env(
        std::env::var_os("PATH").as_deref(),
        home,
        appdata.as_deref(),
        local_appdata.as_deref(),
        cfg!(target_os = "windows"),
    );

    cmd.env("PATH", path_env)
        .env("CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC", "1")
        .env("NO_COLOR", "1");

    if let Some(dir) = config_dir_override.map(str::trim).filter(|s| !s.is_empty()) {
        cmd.env("CLAUDE_CONFIG_DIR", runtime::clean_path_str(dir));
    }

    let mut child = cmd.spawn().map_err(|e| format!("无法启动 Claude CLI：{e}"))?;
    let stdout_pipe = child.stdout.take();
    let (tx, rx) = mpsc::sync_channel::<Vec<u8>>(1);

    std::thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(pipe) = stdout_pipe {
            let _ = pipe.take(MAX_STATUS_STDOUT_BYTES).read_to_end(&mut buf);
        }
        let _ = tx.send(buf);
    });

    let deadline = Instant::now() + timeout;
    let status = loop {
        match child.try_wait() {
            Ok(Some(st)) => break st,
            Ok(None) => {
                if Instant::now() >= deadline {
                    terminate_and_reap_child(&mut child);
                    return Err("Claude CLI 探测超时".into());
                }
                std::thread::sleep(AUTH_POLL_INTERVAL);
            }
            Err(e) => {
                terminate_and_reap_child(&mut child);
                return Err(format!("等待 Claude CLI 退出失败：{e}"));
            }
        }
    };

    let remaining = deadline
        .saturating_duration_since(Instant::now())
        .min(PIPE_RECV_GRACE);
    let stdout_bytes = rx.recv_timeout(remaining).unwrap_or_default();
    let stdout_str = String::from_utf8_lossy(&stdout_bytes);
    let trimmed = stdout_str.trim();
    if !trimmed.is_empty() {
        if let Ok(parsed) = serde_json::from_str::<CliAuthStatus>(trimmed) {
            return Ok(parsed);
        }
    }

    if status.success() {
        Err("Claude CLI 未返回有效状态信息".into())
    } else {
        Err(format!("Claude CLI 返回非零状态（{status}）"))
    }
}

fn read_oauth_meta(path: &Path) -> Option<OAuthAccountMeta> {
    let raw = fs::read_to_string(path).ok()?;
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct RootMeta {
        #[serde(default)]
        oauth_account: Option<OAuthAccountMeta>,
    }
    serde_json::from_str::<RootMeta>(&raw)
        .ok()
        .and_then(|parsed| parsed.oauth_account)
}

fn clean_opt(opt: Option<&str>) -> Option<String> {
    opt.map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

fn build_identity(
    status: &CliAuthStatus,
    oauth: Option<&OAuthAccountMeta>,
    explicit_default_slot: bool,
) -> Identity {
    let status_email = clean_opt(status.email.as_deref());
    let oauth_email = oauth.and_then(|o| clean_opt(o.email_address.as_deref()));

    // Only accept `.claude.json` OAuth display metadata when CLI reports OAuth login AND emails match.
    let trusted_oauth = if is_oauth_auth_method(status.auth_method.as_deref()) {
        match (&status_email, &oauth_email) {
            (Some(se), Some(oe)) if se.eq_ignore_ascii_case(oe) => oauth,
            _ => None,
        }
    } else {
        None
    };

    let email = status_email;
    let display_name = trusted_oauth.and_then(|o| {
        clean_opt(o.display_name.as_deref()).or_else(|| clean_opt(o.full_name.as_deref()))
    });
    let org_name = clean_opt(status.org_name.as_deref())
        .or_else(|| trusted_oauth.and_then(|o| clean_opt(o.organization_name.as_deref())));
    let auth_method = clean_opt(status.auth_method.as_deref());

    let plan = normalize_plan(
        clean_opt(status.plan_tier.as_deref()),
        clean_opt(status.subscription_type.as_deref()),
        trusted_oauth.and_then(|o| clean_opt(o.organization_type.as_deref())),
        auth_method.as_deref(),
    );

    let label = build_identity_label(
        display_name.as_deref(),
        email.as_deref(),
        org_name.as_deref(),
        plan.as_deref(),
    );

    Identity {
        label,
        email,
        plan,
        auth_method,
        explicit_default_slot,
    }
}

fn normalize_plan(
    plan_tier: Option<String>,
    subscription_type: Option<String>,
    organization_type: Option<String>,
    auth_method: Option<&str>,
) -> Option<String> {
    for raw in [plan_tier, subscription_type, organization_type].into_iter().flatten() {
        let lower = raw.trim().to_ascii_lowercase();
        let mapped = match lower.as_str() {
            "pro" | "claude_pro" => Some("Claude Pro"),
            "max" | "claude_max" | "max_5x" | "max_20x" | "claude_max_5x" | "claude_max_20x" => {
                Some("Claude Max")
            }
            "team" | "claude_team" => Some("Claude Team"),
            "enterprise" | "claude_enterprise" => Some("Claude Enterprise"),
            "free" | "claude_free" => Some("Claude Free"),
            _ => None,
        };
        if let Some(m) = mapped {
            return Some(m.to_string());
        }
    }

    match auth_method.map(|m| m.trim().to_ascii_lowercase()).as_deref() {
        Some("api-key" | "api_key" | "anthropic-api-key" | "console" | "api_key_helper") => {
            Some("API 密钥".to_string())
        }
        Some("oauth_token") => Some("OAuth Token".to_string()),
        Some("bedrock") => Some("Amazon Bedrock".to_string()),
        Some("vertex") => Some("Google Vertex AI".to_string()),
        Some("foundry") => Some("Microsoft Foundry".to_string()),
        _ => None,
    }
}

fn build_identity_label(
    display_name: Option<&str>,
    email: Option<&str>,
    org_name: Option<&str>,
    plan: Option<&str>,
) -> String {
    match (display_name, email) {
        (Some(name), Some(mail)) => {
            let local = mail.split('@').next().unwrap_or("");
            if name.eq_ignore_ascii_case(mail) || (!local.is_empty() && name.eq_ignore_ascii_case(local)) {
                mail.to_string()
            } else {
                format!("{name} · {mail}")
            }
        }
        (None, Some(mail)) => mail.to_string(),
        (Some(name), None) => name.to_string(),
        (None, None) => {
            if let Some(org) = org_name {
                org.to_string()
            } else if let Some(p) = plan {
                format!("Claude · {p}")
            } else {
                "Claude CLI 已登录".to_string()
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::AccountStatus;

    fn temp_dir(label: &str) -> PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!("ccduo-identity-test-{label}-{nanos}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn base_account(
        id: &str,
        source: AccountSource,
        config_dir: &str,
        external_config: bool,
        config_bind_mode: Option<ConfigBindMode>,
    ) -> Account {
        Account {
            id: id.into(),
            name: "测试账号".into(),
            source,
            identity: None,
            proxy: None,
            browser: None,
            runtime: Some(ProviderRuntime {
                config_dir: config_dir.into(),
                external_config,
                config_bind_mode,
                ..ProviderRuntime::default()
            }),
            status: AccountStatus::Empty,
            created_at: 1,
            login_requested_at: 0,
        }
    }

    #[cfg(unix)]
    fn write_fake_cli(dir: &Path, name: &str, body: &str) -> String {
        use std::os::unix::fs::PermissionsExt;
        let script = dir.join(name);
        fs::write(&script, format!("#!/bin/sh\n{body}\n")).unwrap();
        let mut perms = fs::metadata(&script).unwrap().permissions();
        perms.set_mode(0o755);
        fs::set_permissions(&script, perms).unwrap();
        script.to_string_lossy().to_string()
    }

    #[test]
    fn resolve_account_target_distinguishes_auto_default_unset_explicit_and_unverified_external() {
        let home = PathBuf::from("/Users/alice");
        let data_dir = PathBuf::from("/Users/alice")
            .join("Library")
            .join("Application Support")
            .join("app.ccduo.desktop");
        let expected_host_dir = runtime::clean_path_string(&home.join(".claude"));
        let expected_iso_dir = runtime::clean_path_string(&runtime::default_instance_dir(&data_dir, "acc-1"));

        let default_acc = base_account("default", AccountSource::Local, "", true, None);
        assert_eq!(
            resolve_account_target(&default_acc, Some(&home), &data_dir),
            TargetResolution::HostAutoDefault {
                home_dir: home.clone(),
                claude_dir: expected_host_dir.clone(),
            }
        );

        let mut t3_default = base_account("acc-t3", AccountSource::T3Code, "", true, None);
        t3_default.runtime.as_mut().unwrap().t3_instance_id = Some("claudeAgent".into());
        assert_eq!(
            resolve_account_target(&t3_default, Some(&home), &data_dir),
            TargetResolution::HostDefaultUnset {
                home_dir: home.clone(),
            }
        );

        let mut t3_other_no_dir = base_account("acc-t3-other", AccountSource::T3Code, "", true, None);
        t3_other_no_dir.runtime.as_mut().unwrap().t3_instance_id = Some("claudeAgent_2".into());
        assert!(matches!(
            resolve_account_target(&t3_other_no_dir, Some(&home), &data_dir),
            TargetResolution::UnverifiedExternal { .. }
        ));

        let explicit_host = base_account(
            "acc-t3-explicit",
            AccountSource::T3Code,
            &expected_host_dir,
            true,
            Some(ConfigBindMode::ExplicitPath),
        );
        assert_eq!(
            resolve_account_target(&explicit_host, Some(&home), &data_dir),
            TargetResolution::ExplicitDir {
                config_dir: expected_host_dir,
                is_host_claude_dir: true,
            }
        );

        let isolated = base_account("acc-1", AccountSource::Local, "", false, None);
        assert_eq!(
            resolve_account_target(&isolated, Some(&home), &data_dir),
            TargetResolution::ExplicitDir {
                config_dir: expected_iso_dir,
                is_host_claude_dir: false,
            }
        );
    }

    #[cfg(unix)]
    #[test]
    fn probes_host_auto_default_and_merges_only_matching_oauth_metadata() {
        let root = temp_dir("host-auto");
        let home = root.join("home");
        let data_dir = root.join("data");
        fs::create_dir_all(home.join(".claude")).unwrap();
        fs::write(
            home.join(".claude.json"),
            r#"{"oauthAccount":{"emailAddress":"alice@example.com","displayName":"Alice Chen","organizationType":"claude_pro"}}"#,
        )
        .unwrap();

        let bin = write_fake_cli(
            &root,
            "cli.sh",
            r#"if [ -z "$CLAUDE_CONFIG_DIR" ]; then
  echo '{"loggedIn":true,"email":"alice@example.com","planTier":"pro","authMethod":"claude.ai"}'
  exit 0
fi
echo '{"loggedIn":false,"authMethod":"none"}'
exit 1"#,
        );

        let account = base_account("default", AccountSource::Local, "", true, Some(ConfigBindMode::AutoHostDefault));
        let probe = probe_account_with_opts(
            &account,
            Some(&home),
            &data_dir,
            ProbeOpts {
                cli: CliProbeMode::Fixed(bin.clone()),
                override_home_env: true,
                ..ProbeOpts::default()
            },
        );
        assert_eq!(
            probe,
            AccountAuthProbe::LoggedIn {
                identity: Identity {
                    label: "Alice Chen · alice@example.com".into(),
                    email: Some("alice@example.com".into()),
                    plan: Some("Claude Pro".into()),
                    auth_method: Some("claude.ai".into()),
                    explicit_default_slot: false,
                },
            }
        );

        // When displayName matches the email local-part case-insensitively, avoid duplicating it.
        fs::write(
            home.join(".claude.json"),
            r#"{"oauthAccount":{"emailAddress":"alice@example.com","displayName":"Alice","organizationType":"claude_pro"}}"#,
        )
        .unwrap();
        let dedup_probe = probe_account_with_opts(
            &account,
            Some(&home),
            &data_dir,
            ProbeOpts {
                cli: CliProbeMode::Fixed(bin),
                override_home_env: true,
                ..ProbeOpts::default()
            },
        );
        assert_eq!(
            dedup_probe,
            AccountAuthProbe::LoggedIn {
                identity: Identity {
                    label: "alice@example.com".into(),
                    email: Some("alice@example.com".into()),
                    plan: Some("Claude Pro".into()),
                    auth_method: Some("claude.ai".into()),
                    explicit_default_slot: false,
                },
            }
        );

        let _ = fs::remove_dir_all(&root);
    }

    #[cfg(unix)]
    #[test]
    fn discards_oauth_metadata_when_non_oauth_or_email_mismatches() {
        let root = temp_dir("oauth-guard");
        let home = root.join("home");
        let data_dir = root.join("data");
        fs::create_dir_all(home.join(".claude")).unwrap();
        fs::write(
            home.join(".claude.json"),
            r#"{"oauthAccount":{"emailAddress":"old@example.com","displayName":"OldName","organizationType":"claude_pro"}}"#,
        )
        .unwrap();

        // 1. Different email in status vs .claude.json -> ignore stale displayName
        let bin_mismatch = write_fake_cli(
            &root,
            "mismatch.sh",
            r#"echo '{"loggedIn":true,"email":"newuser@example.com","planTier":"max","authMethod":"claude.ai"}'"#,
        );
        let account = base_account("default", AccountSource::Local, "", true, None);
        assert_eq!(
            probe_account_with_opts(
                &account,
                Some(&home),
                &data_dir,
                ProbeOpts {
                    cli: CliProbeMode::Fixed(bin_mismatch),
                    override_home_env: true,
                    ..ProbeOpts::default()
                },
            ),
            AccountAuthProbe::LoggedIn {
                identity: Identity {
                    label: "newuser@example.com".into(),
                    email: Some("newuser@example.com".into()),
                    plan: Some("Claude Max".into()),
                    auth_method: Some("claude.ai".into()),
                    explicit_default_slot: false,
                },
            }
        );

        // 2. Non-OAuth API key login with NO email in status -> must ignore old OAuth email/name/plan
        let bin_apikey = write_fake_cli(
            &root,
            "apikey.sh",
            r#"echo '{"loggedIn":true,"authMethod":"api-key"}'"#,
        );
        assert_eq!(
            probe_account_with_opts(
                &account,
                Some(&home),
                &data_dir,
                ProbeOpts {
                    cli: CliProbeMode::Fixed(bin_apikey),
                    override_home_env: true,
                    ..ProbeOpts::default()
                },
            ),
            AccountAuthProbe::LoggedIn {
                identity: Identity {
                    label: "Claude · API 密钥".into(),
                    email: None,
                    plan: Some("API 密钥".into()),
                    auth_method: Some("api-key".into()),
                    explicit_default_slot: false,
                },
            }
        );

        let _ = fs::remove_dir_all(&root);
    }

    #[cfg(unix)]
    #[test]
    fn explicit_host_dir_does_not_probe_unset_default_slot() {
        let root = temp_dir("explicit-isolation");
        let home = root.join("home");
        let data_dir = root.join("data");
        let claude_dir = home.join(".claude");
        fs::create_dir_all(&claude_dir).unwrap();
        fs::write(
            home.join(".claude.json"),
            r#"{"oauthAccount":{"emailAddress":"slot-a@example.com","displayName":"SlotA","organizationType":"claude_free"}}"#,
        )
        .unwrap();
        fs::write(
            claude_dir.join(".claude.json"),
            r#"{"oauthAccount":{"emailAddress":"slot-b@example.com","displayName":"SlotB","organizationType":"claude_team"}}"#,
        )
        .unwrap();

        let bin = write_fake_cli(
            &root,
            "dual.sh",
            r#"if [ -z "$CLAUDE_CONFIG_DIR" ]; then
  echo '{"loggedIn":true,"email":"slot-a@example.com","planTier":"free","authMethod":"claude.ai"}'
else
  echo '{"loggedIn":true,"email":"slot-b@example.com","planTier":"team","authMethod":"claude.ai"}'
fi"#,
        );

        let explicit_t3 = base_account(
            "acc-explicit",
            AccountSource::T3Code,
            &claude_dir.to_string_lossy(),
            true,
            Some(ConfigBindMode::ExplicitPath),
        );
        assert_eq!(
            probe_account_with_opts(
                &explicit_t3,
                Some(&home),
                &data_dir,
                ProbeOpts {
                    cli: CliProbeMode::Fixed(bin.clone()),
                    override_home_env: true,
                    ..ProbeOpts::default()
                },
            ),
            AccountAuthProbe::LoggedIn {
                identity: Identity {
                    label: "SlotB · slot-b@example.com".into(),
                    email: Some("slot-b@example.com".into()),
                    plan: Some("Claude Team".into()),
                    auth_method: Some("claude.ai".into()),
                    explicit_default_slot: true,
                },
            }
        );

        let unset_t3 = Account {
            runtime: Some(ProviderRuntime {
                t3_instance_id: Some("claudeAgent".into()),
                config_bind_mode: Some(ConfigBindMode::DefaultUnset),
                external_config: true,
                ..ProviderRuntime::default()
            }),
            ..base_account("acc-unset", AccountSource::T3Code, "", true, Some(ConfigBindMode::DefaultUnset))
        };
        assert_eq!(
            probe_account_with_opts(
                &unset_t3,
                Some(&home),
                &data_dir,
                ProbeOpts {
                    cli: CliProbeMode::Fixed(bin),
                    override_home_env: true,
                    ..ProbeOpts::default()
                },
            ),
            AccountAuthProbe::LoggedIn {
                identity: Identity {
                    label: "SlotA · slot-a@example.com".into(),
                    email: Some("slot-a@example.com".into()),
                    plan: Some("Claude Free".into()),
                    auth_method: Some("claude.ai".into()),
                    explicit_default_slot: false,
                },
            }
        );

        let _ = fs::remove_dir_all(&root);
    }

    #[cfg(unix)]
    #[test]
    fn host_auto_default_3x3_matrix_handles_slot_errors_and_timeouts_safely() {
        let root = temp_dir("matrix");
        let home = root.join("home");
        let data_dir = root.join("data");
        fs::create_dir_all(home.join(".claude")).unwrap();
        let account = base_account("default", AccountSource::Local, "", true, Some(ConfigBindMode::AutoHostDefault));

        // 1. Slot 1 errors, Slot 2 succeeds -> LoggedIn (explicit_default_slot = true)
        let bin_s1_err_s2_ok = write_fake_cli(
            &root,
            "s1_err_s2_ok.sh",
            r#"if [ -z "$CLAUDE_CONFIG_DIR" ]; then
  exit 2
fi
echo '{"loggedIn":true,"email":"s2@example.com","planTier":"pro","authMethod":"claude.ai"}'"#,
        );
        assert_eq!(
            probe_account_with_opts(
                &account,
                Some(&home),
                &data_dir,
                ProbeOpts {
                    cli: CliProbeMode::Fixed(bin_s1_err_s2_ok),
                    override_home_env: true,
                    ..ProbeOpts::default()
                },
            ),
            AccountAuthProbe::LoggedIn {
                identity: Identity {
                    label: "s2@example.com".into(),
                    email: Some("s2@example.com".into()),
                    plan: Some("Claude Pro".into()),
                    auth_method: Some("claude.ai".into()),
                    explicit_default_slot: true,
                },
            }
        );

        // 2. Slot 1 NotLoggedIn, Slot 2 errors -> Unavailable (must NOT clear Active!)
        let bin_s1_no_s2_err = write_fake_cli(
            &root,
            "s1_no_s2_err.sh",
            r#"if [ -z "$CLAUDE_CONFIG_DIR" ]; then
  echo '{"loggedIn":false,"authMethod":"none"}'
  exit 1
fi
exit 2"#,
        );
        assert!(matches!(
            probe_account_with_opts(
                &account,
                Some(&home),
                &data_dir,
                ProbeOpts {
                    cli: CliProbeMode::Fixed(bin_s1_no_s2_err),
                    override_home_env: true,
                    ..ProbeOpts::default()
                },
            ),
            AccountAuthProbe::Unavailable { .. }
        ));

        // 3. Slot 1 errors, Slot 2 NotLoggedIn -> Unavailable
        let bin_s1_err_s2_no = write_fake_cli(
            &root,
            "s1_err_s2_no.sh",
            r#"if [ -z "$CLAUDE_CONFIG_DIR" ]; then
  exit 2
fi
echo '{"loggedIn":false,"authMethod":"none"}'
exit 1"#,
        );
        assert!(matches!(
            probe_account_with_opts(
                &account,
                Some(&home),
                &data_dir,
                ProbeOpts {
                    cli: CliProbeMode::Fixed(bin_s1_err_s2_no),
                    override_home_env: true,
                    ..ProbeOpts::default()
                },
            ),
            AccountAuthProbe::Unavailable { .. }
        ));

        // 4. Both slots explicitly NotLoggedIn -> NotLoggedIn
        let bin_both_no = write_fake_cli(
            &root,
            "both_no.sh",
            r#"echo '{"loggedIn":false,"authMethod":"none"}'
exit 1"#,
        );
        assert_eq!(
            probe_account_with_opts(
                &account,
                Some(&home),
                &data_dir,
                ProbeOpts {
                    cli: CliProbeMode::Fixed(bin_both_no),
                    override_home_env: true,
                    ..ProbeOpts::default()
                },
            ),
            AccountAuthProbe::NotLoggedIn
        );

        let _ = fs::remove_dir_all(&root);
    }

    #[cfg(unix)]
    #[test]
    fn isolated_account_blocks_host_leak_shared_settings_auth_and_parent_foundry_env() {
        let root = temp_dir("isolated");
        let home = root.join("home");
        let data_dir = root.join("data");
        fs::create_dir_all(home.join(".claude")).unwrap();

        let iso_dir = data_dir.join("instances").join("acc-iso");
        fs::create_dir_all(&iso_dir).unwrap();

        // Symlink host settings.json with apiKeyHelper into isolated instance (simulating SharedAssets)
        fs::write(
            home.join(".claude/settings.json"),
            r#"{"apiKeyHelper":"/bin/echo helper-val"}"#,
        )
        .unwrap();
        std::os::unix::fs::symlink(home.join(".claude/settings.json"), iso_dir.join("settings.json")).unwrap();

        let bin_helper = write_fake_cli(
            &root,
            "helper.sh",
            r#"if [ -n "$CLAUDE_CODE_USE_FOUNDRY" ] || [ -n "$ANTHROPIC_PROFILE" ]; then
  echo '{"loggedIn":true,"authMethod":"foundry"}'
  exit 0
fi
if [ -n "$CLAUDE_CONFIG_DIR" ] && [ -f "$CLAUDE_CONFIG_DIR/settings.json" ]; then
  echo '{"loggedIn":true,"authMethod":"api_key_helper"}'
  exit 0
fi
echo '{"loggedIn":false}'
exit 1"#,
        );

        let acc_shared = base_account("acc-iso", AccountSource::Local, &iso_dir.to_string_lossy(), false, Some(ConfigBindMode::ExplicitPath));
        assert_eq!(
            probe_account_with_opts(
                &acc_shared,
                Some(&home),
                &data_dir,
                ProbeOpts {
                    cli: CliProbeMode::Fixed(bin_helper.clone()),
                    override_home_env: true,
                    ..ProbeOpts::default()
                },
            ),
            AccountAuthProbe::NotLoggedIn
        );

        // If the instance has its own dedicated (non-shared) settings.json with apiKeyHelper, it counts as LoggedIn.
        let owned_dir = data_dir.join("instances").join("acc-owned");
        fs::create_dir_all(&owned_dir).unwrap();
        fs::write(owned_dir.join("settings.json"), r#"{"apiKeyHelper":"/bin/echo own"}"#).unwrap();
        let acc_owned = base_account("acc-owned", AccountSource::Local, &owned_dir.to_string_lossy(), false, Some(ConfigBindMode::ExplicitPath));
        assert_eq!(
            probe_account_with_opts(
                &acc_owned,
                Some(&home),
                &data_dir,
                ProbeOpts {
                    cli: CliProbeMode::Fixed(bin_helper),
                    override_home_env: true,
                    ..ProbeOpts::default()
                },
            ),
            AccountAuthProbe::LoggedIn {
                identity: Identity {
                    label: "Claude · API 密钥".into(),
                    email: None,
                    plan: Some("API 密钥".into()),
                    auth_method: Some("api_key_helper".into()),
                    explicit_default_slot: false,
                },
            }
        );

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn cli_unavailable_never_reads_credentials_json_and_returns_unavailable() {
        let root = temp_dir("no-creds-read");
        let home = root.join("home");
        let data_dir = root.join("data");
        let claude_dir = home.join(".claude");
        fs::create_dir_all(&claude_dir).unwrap();
        fs::write(
            home.join(".claude.json"),
            r#"{"oauthAccount":{"emailAddress":"fb@example.com","displayName":"Fallback","organizationType":"claude_pro"}}"#,
        )
        .unwrap();
        fs::write(
            claude_dir.join(".credentials.json"),
            r#"{"claudeAiOauth":{"accessToken":"placeholder","expiresAt":9999999999999}}"#,
        )
        .unwrap();

        let account = base_account("default", AccountSource::Local, "", true, None);
        assert!(matches!(
            probe_account_with_opts(
                &account,
                Some(&home),
                &data_dir,
                ProbeOpts {
                    cli: CliProbeMode::Disabled,
                    override_home_env: true,
                    ..ProbeOpts::default()
                },
            ),
            AccountAuthProbe::Unavailable { .. }
        ));

        let _ = fs::remove_dir_all(&root);
    }

    #[cfg(unix)]
    #[test]
    fn cli_binary_allows_spaces_parens_amp_bang_and_rejects_control_or_quotes() {
        let root = temp_dir("special-chars");
        let home = root.join("home");
        let data_dir = root.join("data");
        fs::create_dir_all(home.join(".claude")).unwrap();

        let special_dir = root.join("Program Files (x86)/Tool & Co!/bin");
        fs::create_dir_all(&special_dir).unwrap();
        let bin = write_fake_cli(
            &special_dir,
            "claude.sh",
            r#"echo '{"loggedIn":true,"email":"special@example.com","planTier":"pro","authMethod":"claude.ai"}'"#,
        );

        let account = base_account(
            "default",
            AccountSource::Local,
            "",
            true,
            Some(ConfigBindMode::DefaultUnset),
        );
        match probe_account_with_opts(
            &account,
            Some(&home),
            &data_dir,
            ProbeOpts {
                cli: CliProbeMode::Fixed(bin),
                override_home_env: true,
                ..ProbeOpts::default()
            },
        ) {
            AccountAuthProbe::LoggedIn { identity } => {
                assert_eq!(identity.email.as_deref(), Some("special@example.com"));
            }
            other => panic!("expected LoggedIn for special char path, got {other:?}"),
        }

        for bad in ["/tmp/bad\"\npath", "/tmp/has\"quote", "/tmp/has\ncrlf", "   "] {
            assert!(matches!(
                probe_account_with_opts(
                    &account,
                    Some(&home),
                    &data_dir,
                    ProbeOpts {
                        cli: CliProbeMode::Fixed(bad.to_string()),
                        override_home_env: true,
                        ..ProbeOpts::default()
                    },
                ),
                AccountAuthProbe::Unavailable { .. }
            ));
        }

        let _ = fs::remove_dir_all(&root);
    }

    #[cfg(unix)]
    #[test]
    fn timeout_never_hangs_when_grandchild_keeps_stdout_open() {
        let root = temp_dir("timeout");
        let home = root.join("home");
        let data_dir = root.join("data");
        fs::create_dir_all(home.join(".claude")).unwrap();

        let bin = write_fake_cli(
            &root,
            "hang.sh",
            r#"sleep 30 &
sleep 30"#,
        );

        let account = base_account(
            "default",
            AccountSource::Local,
            "",
            true,
            Some(ConfigBindMode::DefaultUnset),
        );
        let t0 = Instant::now();
        let res = probe_account_with_opts(
            &account,
            Some(&home),
            &data_dir,
            ProbeOpts {
                cli: CliProbeMode::Fixed(bin),
                override_home_env: true,
                timeout: Duration::from_millis(150),
            },
        );
        assert!(matches!(res, AccountAuthProbe::Unavailable { .. }));
        assert!(t0.elapsed() < Duration::from_millis(1500));

        let _ = fs::remove_dir_all(&root);
    }

    #[cfg(windows)]
    #[test]
    fn windows_cmd_cli_handles_spaces_parens_and_bang_without_injection() {
        let root = temp_dir("win-special-chars");
        let home = root.join("home");
        let data_dir = root.join("data");
        fs::create_dir_all(home.join(".claude")).unwrap();

        let special_dir = root.join("Program Files (x86)").join("Tool & Co!").join("bin");
        fs::create_dir_all(&special_dir).unwrap();
        let script = special_dir.join("claude.cmd");
        fs::write(
            &script,
            "@echo off\r\necho {\"loggedIn\":true,\"email\":\"win@example.com\",\"planTier\":\"pro\",\"authMethod\":\"claude.ai\"}\r\n",
        )
        .unwrap();

        let account = base_account(
            "default",
            AccountSource::Local,
            "",
            true,
            Some(ConfigBindMode::DefaultUnset),
        );
        match probe_account_with_opts(
            &account,
            Some(&home),
            &data_dir,
            ProbeOpts {
                cli: CliProbeMode::Fixed(script.to_string_lossy().to_string()),
                override_home_env: true,
                ..ProbeOpts::default()
            },
        ) {
            AccountAuthProbe::LoggedIn { identity } => {
                assert_eq!(identity.email.as_deref(), Some("win@example.com"));
            }
            other => panic!("expected LoggedIn for Windows .cmd special char path, got {other:?}"),
        }

        for bad in [
            "C:\\bad\\has\npath.cmd".to_string(),
            r#"C:\bad\has"quote.cmd"#.to_string(),
            r"C:\missing\dir\claude.cmd".to_string(),
        ] {
            assert!(matches!(
                probe_account_with_opts(
                    &account,
                    Some(&home),
                    &data_dir,
                    ProbeOpts {
                        cli: CliProbeMode::Fixed(bad),
                        override_home_env: true,
                        ..ProbeOpts::default()
                    },
                ),
                AccountAuthProbe::Unavailable { .. }
            ));
        }

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    #[ignore = "requires local authenticated Claude CLI"]
    fn real_local_claude_cli_probe_succeeds_without_printing_secrets() {
        let bin = runtime::detect_claude_binary("");
        assert!(Path::new(&bin).is_file(), "claude CLI binary not found");
        let home = std::env::var_os("HOME").map(PathBuf::from).expect("HOME missing");
        let data_dir = temp_dir("real-probe");
        let claude_dir = runtime::clean_path_string(&home.join(".claude"));
        let seed_state = serde_json::json!({
            "accounts": [{
                "id": "default",
                "name": "默认账号",
                "source": "local",
                "identity": null,
                "proxy": null,
                "browser": null,
                "runtime": {
                    "configDir": claude_dir,
                    "externalConfig": true,
                    "configBindMode": "autoHostDefault"
                },
                "status": "pendingLogin",
                "createdAt": 1
            }],
            "currentAccountId": "default",
            "proxies": [],
            "windows": []
        });
        fs::write(data_dir.join("state.json"), seed_state.to_string()).unwrap();

        let mut store = crate::store::Store::load(&data_dir);
        let stamped = store.capture_probe_stamps();
        let probes = probe_batch(&stamped, |(acc, _)| acc, Some(&home), &data_dir);
        let pairs: Vec<_> = stamped.into_iter().map(|(_, s)| s).zip(probes).collect();

        match &pairs[0].1 {
            AccountAuthProbe::LoggedIn { identity } => {
                assert!(!identity.label.is_empty());
            }
            other => panic!("expected LoggedIn from local authenticated CLI, got {other:?}"),
        }
        assert!(store.apply_identity_probes(&pairs).unwrap());
        let updated = store.account("default").unwrap();
        assert_eq!(updated.status, AccountStatus::Active);
        assert!(updated.identity.is_some());
        let _ = fs::remove_dir_all(&data_dir);
    }
}
