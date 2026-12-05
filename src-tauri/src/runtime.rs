//! Provider runtime management: isolated `CLAUDE_CONFIG_DIR`, cross-platform workspace asset
//! sharing (`~/.claude`), Claude CLI detection, proxy env injection and multi-shell commands.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use crate::browser::{CliBrowserLauncher, CLI_BROWSER_LAUNCH_FILE_ENV};
use crate::model::{AssetLinkOutcome, ProviderRuntime, ShellKind, WorkspaceLinkMode};
use crate::network::ResolvedProxy;

/// Workspace directories shared across identities so skills, plugins and project history persist.
/// Credentials (`.credentials.json`) and account state (`.claude.json`) are intentionally excluded.
const SHARED_DIRS: &[&str] = &["skills", "commands", "plugins", "projects"];
const SHARED_FILES: &[&str] = &["settings.json", "CLAUDE.md"];

const PROTECTED_ENV_KEYS: &[&str] = &["PATH", "PATHEXT", "SYSTEMROOT", "COMSPEC", "HOME", "USERPROFILE"];

/// Strips Windows `\\?\` extended-length path prefixes so external CLIs (Node/Claude) handle paths cleanly.
pub fn clean_path_str(raw: &str) -> String {
    if let Some(rest) = raw.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{rest}")
    } else if let Some(rest) = raw.strip_prefix(r"\\?\") {
        rest.to_string()
    } else {
        raw.to_string()
    }
}

pub fn clean_path_string(path: &Path) -> String {
    clean_path_str(&path.to_string_lossy())
}

pub fn default_instance_dir(data_dir: &Path, account_id: &str) -> PathBuf {
    data_dir.join("instances").join(account_id)
}

/// Safely removes a CCDuo-managed CLI instance directory (`<data_dir>/instances/<account_id>`).
/// Unlinks top-level symlinks/junctions first so shared `~/.claude` assets are never touched.
pub fn remove_instance_dir(data_dir: &Path, account_id: &str) -> Result<(), String> {
    let trimmed = account_id.trim();
    if trimmed.is_empty()
        || trimmed == "default"
        || trimmed == "."
        || trimmed == ".."
        || !trimmed
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
    {
        return Err("无效的账号配置目录标识".into());
    }

    let dir = default_instance_dir(data_dir, trimmed);
    if !dir.exists() {
        return Ok(());
    }

    if let Ok(entries) = fs::read_dir(&dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if let Ok(meta) = fs::symlink_metadata(&path) {
                if meta.file_type().is_symlink() {
                    let _ = fs::remove_file(&path).or_else(|_| fs::remove_dir(&path));
                }
            }
        }
    }

    fs::remove_dir_all(&dir).map_err(|e| format!("无法删除账号配置目录：{e}"))
}

pub fn current_default_shell() -> ShellKind {
    if cfg!(target_os = "windows") {
        ShellKind::PowerShell
    } else {
        ShellKind::Posix
    }
}

/// Ensures `config_dir` exists (for CCDuo-managed instances) and links shared `~/.claude` assets
/// without ever overwriting existing real files or external T3 configurations.
pub fn prepare_instance_dir(
    home: &Path,
    config_dir: &Path,
    mode: WorkspaceLinkMode,
    external_config: bool,
) -> Result<Vec<AssetLinkOutcome>, String> {
    let claude_root = home.join(".claude");
    if external_config || same_clean_path(config_dir, &claude_root) {
        return Ok(Vec::new());
    }

    fs::create_dir_all(config_dir).map_err(|e| format!("无法创建实例配置目录：{e}"))?;

    if mode == WorkspaceLinkMode::Isolated {
        return Ok(Vec::new());
    }

    let mut outcomes = Vec::with_capacity(SHARED_DIRS.len() + SHARED_FILES.len());
    for name in SHARED_DIRS {
        outcomes.push(link_asset(&claude_root.join(name), &config_dir.join(name), name, true));
    }
    for name in SHARED_FILES {
        outcomes.push(link_asset(&claude_root.join(name), &config_dir.join(name), name, false));
    }
    Ok(outcomes)
}

fn same_clean_path(a: &Path, b: &Path) -> bool {
    clean_path_string(a) == clean_path_string(b)
}

fn link_asset(src: &Path, dst: &Path, name: &str, is_dir: bool) -> AssetLinkOutcome {
    let kind = if is_dir { "dir" } else { "file" }.to_string();
    let src_meta = match fs::symlink_metadata(src) {
        Ok(m) => m,
        Err(_) => {
            return AssetLinkOutcome {
                name: name.to_string(),
                kind,
                status: "missingSource".into(),
                detail: None,
            };
        }
    };

    if fs::symlink_metadata(dst).is_ok() {
        return AssetLinkOutcome {
            name: name.to_string(),
            kind,
            status: "existing".into(),
            detail: None,
        };
    }

    // If the source itself is a directory symlink while expecting a dir/file, resolve target sanity.
    if is_dir && !src.is_dir() && !src_meta.file_type().is_symlink() {
        return AssetLinkOutcome {
            name: name.to_string(),
            kind,
            status: "skipped".into(),
            detail: Some("源路径不是目录".into()),
        };
    }

    create_platform_link(src, dst, name, &kind, is_dir)
}

#[cfg(unix)]
fn create_platform_link(src: &Path, dst: &Path, name: &str, kind: &str, _is_dir: bool) -> AssetLinkOutcome {
    match std::os::unix::fs::symlink(src, dst) {
        Ok(()) => AssetLinkOutcome {
            name: name.to_string(),
            kind: kind.to_string(),
            status: "linked".into(),
            detail: None,
        },
        Err(e) => AssetLinkOutcome {
            name: name.to_string(),
            kind: kind.to_string(),
            status: "error".into(),
            detail: Some(e.to_string()),
        },
    }
}

#[cfg(windows)]
fn create_platform_link(src: &Path, dst: &Path, name: &str, kind: &str, is_dir: bool) -> AssetLinkOutcome {
    if is_dir {
        match create_windows_junction(src, dst) {
            Ok(()) => {
                return AssetLinkOutcome {
                    name: name.to_string(),
                    kind: kind.to_string(),
                    status: "junction".into(),
                    detail: None,
                };
            }
            Err(junction_err) => match std::os::windows::fs::symlink_dir(src, dst) {
                Ok(()) => {
                    return AssetLinkOutcome {
                        name: name.to_string(),
                        kind: kind.to_string(),
                        status: "linked".into(),
                        detail: None,
                    };
                }
                Err(sym_err) => {
                    return AssetLinkOutcome {
                        name: name.to_string(),
                        kind: kind.to_string(),
                        status: "error".into(),
                        detail: Some(format!("Junction 失败（{junction_err}）；符号链接失败（{sym_err}）")),
                    };
                }
            },
        }
    }

    // File fallback chain on Windows without Developer Mode: symlink -> hard link -> one-time copy.
    if std::os::windows::fs::symlink_file(src, dst).is_ok() {
        return AssetLinkOutcome {
            name: name.to_string(),
            kind: kind.to_string(),
            status: "linked".into(),
            detail: None,
        };
    }
    if fs::hard_link(src, dst).is_ok() {
        return AssetLinkOutcome {
            name: name.to_string(),
            kind: kind.to_string(),
            status: "hardlinked".into(),
            detail: Some("已通过硬链接共享".into()),
        };
    }
    match fs::copy(src, dst) {
        Ok(_) => AssetLinkOutcome {
            name: name.to_string(),
            kind: kind.to_string(),
            status: "copied".into(),
            detail: Some("跨卷降级为单次复制".into()),
        },
        Err(e) => AssetLinkOutcome {
            name: name.to_string(),
            kind: kind.to_string(),
            status: "error".into(),
            detail: Some(e.to_string()),
        },
    }
}

#[cfg(not(any(unix, windows)))]
fn create_platform_link(_src: &Path, _dst: &Path, name: &str, kind: &str, _is_dir: bool) -> AssetLinkOutcome {
    AssetLinkOutcome {
        name: name.to_string(),
        kind: kind.to_string(),
        status: "skipped".into(),
        detail: Some("当前平台不支持链接".into()),
    }
}

#[cfg(windows)]
fn create_windows_junction(src: &Path, dst: &Path) -> Result<(), String> {
    use std::os::windows::process::CommandExt;
    use std::process::{Command, Stdio};

    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let dst_clean = clean_path_string(dst);
    let src_clean = clean_path_string(src);
    let output = Command::new("cmd")
        .args(["/C", "mklink", "/J", &dst_clean, &src_clean])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map_err(|e| e.to_string())?;

    if output.status.success() {
        Ok(())
    } else {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
        Err(if !stderr.is_empty() { stderr } else { stdout })
    }
}

/// Identifies symlinks and Windows NTFS reparse points (Junctions) so future cleanup never
/// recurses into the shared `~/.claude` source directory.
#[allow(dead_code)]
pub fn is_link_or_reparse_point(path: &Path) -> bool {
    let Ok(meta) = fs::symlink_metadata(path) else {
        return false;
    };
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0400;
        meta.file_type().is_symlink() || (meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0)
    }
    #[cfg(not(windows))]
    {
        meta.file_type().is_symlink()
    }
}

pub fn detect_claude_binary(custom: &str) -> String {
    let trimmed = custom.trim();
    if !trimmed.is_empty() {
        return clean_path_str(trimmed);
    }
    let path_env = std::env::var_os("PATH");
    let home = std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from);
    let appdata = std::env::var_os("APPDATA").map(PathBuf::from);
    detect_claude_binary_with(
        path_env.as_deref(),
        home.as_deref(),
        appdata.as_deref(),
        cfg!(target_os = "windows"),
    )
}

fn detect_claude_binary_with(
    path_env: Option<&std::ffi::OsStr>,
    home: Option<&Path>,
    appdata: Option<&Path>,
    is_windows: bool,
) -> String {
    let mut candidates = Vec::new();
    let names: &[&str] = if is_windows {
        &["claude.exe", "claude.cmd", "claude"]
    } else {
        &["claude"]
    };

    if let Some(paths) = path_env {
        for dir in std::env::split_paths(paths) {
            for name in names {
                candidates.push(dir.join(name));
            }
        }
    }

    if is_windows {
        if let Some(ad) = appdata {
            candidates.push(ad.join("npm").join("claude.cmd"));
        }
        if let Some(h) = home {
            candidates.push(h.join(".local").join("bin").join("claude.exe"));
        }
    } else {
        if let Some(h) = home {
            candidates.push(h.join(".local").join("bin").join("claude"));
        }
        candidates.push(PathBuf::from("/opt/homebrew/bin/claude"));
        candidates.push(PathBuf::from("/usr/local/bin/claude"));
    }

    for candidate in candidates {
        if candidate.is_file() {
            return clean_path_string(&candidate);
        }
    }
    "claude".to_string()
}

pub fn is_valid_env_key(key: &str) -> bool {
    let k = key.trim();
    !k.is_empty() && !k.contains('=') && !k.chars().any(|c| c.is_whitespace())
}

fn is_protected_env_key(key: &str) -> bool {
    PROTECTED_ENV_KEYS.iter().any(|p| p.eq_ignore_ascii_case(key))
}

/// Inspects `<config_dir>/settings.json` (and `~/.claude/settings.json` when using the default
/// config dir) to detect a top-level `"browser"` override that takes precedence over `BROWSER`.
pub fn detect_settings_browser_override(home: &Path, config_dir: &Path) -> Option<String> {
    let mut candidates = vec![config_dir.join("settings.json")];
    let default_settings = home.join(".claude").join("settings.json");
    if !same_clean_path(config_dir, &home.join(".claude")) {
        candidates.push(default_settings);
    }
    for path in candidates {
        let Ok(text) = fs::read_to_string(&path) else { continue };
        let Ok(val) = serde_json::from_str::<serde_json::Value>(&text) else { continue };
        if let Some(browser) = val
            .get("browser")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            return Some(browser.to_string());
        }
    }
    None
}

/// Builds the isolated environment variables for launching Claude CLI under an account identity.
pub fn build_env_map(
    runtime: &ProviderRuntime,
    resolved_config_dir: &str,
    proxy: Option<&ResolvedProxy>,
    browser_launcher: Option<&CliBrowserLauncher>,
) -> BTreeMap<String, String> {
    let mut env = BTreeMap::new();
    for (k, v) in &runtime.extra_env {
        let key = k.trim();
        if is_valid_env_key(key) && !is_protected_env_key(key) {
            env.insert(key.to_string(), v.clone());
        }
    }

    let clean_dir = clean_path_str(resolved_config_dir.trim());
    if !clean_dir.is_empty() {
        env.insert("CLAUDE_CONFIG_DIR".to_string(), clean_dir);
    }

    if runtime.inject_proxy_env {
        if let Some(p) = proxy {
            let url = p.env_url();
            env.insert("HTTP_PROXY".to_string(), url.clone());
            env.insert("HTTPS_PROXY".to_string(), url.clone());
            env.insert("ALL_PROXY".to_string(), url.clone());
            // Also override lowercase vars so pre-existing POSIX shell exports don't take precedence.
            env.insert("http_proxy".to_string(), url.clone());
            env.insert("https_proxy".to_string(), url);
            // Keep localhost / loopback traffic direct for local dev servers and OAuth callbacks
            // unless the user explicitly supplied a custom NO_PROXY / no_proxy in extra_env.
            const DEFAULT_NO_PROXY: &str = "localhost,127.0.0.1,::1";
            env.entry("NO_PROXY".to_string())
                .or_insert_with(|| DEFAULT_NO_PROXY.to_string());
            env.entry("no_proxy".to_string())
                .or_insert_with(|| DEFAULT_NO_PROXY.to_string());
        }
    }

    if runtime.inject_browser_env {
        if let Some(launcher) = browser_launcher {
            env.insert("BROWSER".to_string(), launcher.browser_env.clone());
            if let Some(cfg_file) = &launcher.config_file_env {
                env.insert(CLI_BROWSER_LAUNCH_FILE_ENV.to_string(), cfg_file.clone());
            }
        }
    }

    env
}

fn is_bare_token(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
}

fn quote_posix(s: &str) -> String {
    if is_bare_token(s) {
        return s.to_string();
    }
    format!("'{}'", s.replace('\'', "'\\''"))
}

fn quote_posix_value(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

fn quote_powershell(s: &str) -> String {
    format!("'{}'", s.replace('\'', "''"))
}

fn quote_cmd_value(s: &str) -> String {
    let cleaned = s.replace(['\r', '\n'], " ");
    cleaned.replace('%', "%%").replace('"', "\\\"")
}

fn cli_args(runtime: &ProviderRuntime) -> Vec<String> {
    let mut args = Vec::new();
    let model = runtime.default_model.trim();
    if !model.is_empty() {
        args.push("--model".to_string());
        args.push(model.to_string());
    }
    if let Some(effort) = runtime.effort.as_deref().map(str::trim) {
        if matches!(effort, "low" | "medium" | "high") {
            args.push("--effort".to_string());
            args.push(effort.to_string());
        }
    }
    args
}

/// Formats a ready-to-copy CLI launch command for POSIX shells, PowerShell, or Windows CMD.
pub fn format_cli_command(
    shell: ShellKind,
    binary: &str,
    env: &BTreeMap<String, String>,
    runtime: &ProviderRuntime,
) -> String {
    let bin = if binary.trim().is_empty() { "claude" } else { binary.trim() };
    let args = cli_args(runtime);

    match shell {
        ShellKind::Posix => {
            let mut parts: Vec<String> = env
                .iter()
                .map(|(k, v)| format!("{k}={}", quote_posix_value(v)))
                .collect();
            parts.push(quote_posix(bin));
            for arg in args {
                parts.push(quote_posix(&arg));
            }
            parts.join(" ")
        }
        ShellKind::PowerShell => {
            let mut statements: Vec<String> = env
                .iter()
                .map(|(k, v)| format!("$env:{k}={}", quote_powershell(v)))
                .collect();
            let inv = if is_bare_token(bin) {
                bin.to_string()
            } else {
                format!("& {}", quote_powershell(bin))
            };
            let mut cmd_parts = vec![inv];
            for arg in args {
                cmd_parts.push(if is_bare_token(&arg) { arg } else { quote_powershell(&arg) });
            }
            statements.push(cmd_parts.join(" "));
            statements.join("; ")
        }
        ShellKind::Cmd => {
            let mut statements: Vec<String> = env
                .iter()
                .map(|(k, v)| format!("set \"{k}={}\"", quote_cmd_value(v)))
                .collect();
            let mut cmd_parts = vec![if is_bare_token(bin) {
                bin.to_string()
            } else {
                format!("\"{}\"", quote_cmd_value(bin))
            }];
            for arg in args {
                cmd_parts.push(if is_bare_token(&arg) {
                    arg
                } else {
                    format!("\"{}\"", quote_cmd_value(&arg))
                });
            }
            statements.push(cmd_parts.join(" "));
            statements.join(" && ")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::ProxyProtocol;

    fn temp_dir(label: &str) -> PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!("ccduo-runtime-test-{label}-{nanos}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn clean_path_str_strips_windows_verbatim_prefixes() {
        assert_eq!(clean_path_str(r"\\?\C:\Users\Alice\.t3"), r"C:\Users\Alice\.t3");
        assert_eq!(clean_path_str(r"\\?\UNC\server\share\dir"), r"\\server\share\dir");
        assert_eq!(clean_path_str("/Users/alice/.t3"), "/Users/alice/.t3");
    }

    #[test]
    fn prepare_instance_dir_links_only_shared_assets_and_never_overwrites_existing() {
        let root = temp_dir("prepare");
        let home = root.join("home");
        let claude = home.join(".claude");
        let instance = root.join("data").join("instances").join("acc-1");

        fs::create_dir_all(claude.join("skills").join("my-skill")).unwrap();
        fs::create_dir_all(claude.join("plugins")).unwrap();
        fs::write(claude.join("settings.json"), r#"{"theme":"dark"}"#).unwrap();
        // Secrets/account files that must never be shared across instances
        fs::write(claude.join(".credentials.json"), "secret").unwrap();
        fs::write(home.join(".claude.json"), "{}").unwrap();

        // Pre-populate an existing real file in the instance dir that must not be overwritten
        fs::create_dir_all(&instance).unwrap();
        fs::write(instance.join("settings.json"), r#"{"custom":true}"#).unwrap();

        let outcomes = prepare_instance_dir(&home, &instance, WorkspaceLinkMode::SharedAssets, false).unwrap();

        assert!(instance.join("skills").exists());
        assert!(instance.join("skills").join("my-skill").exists());
        assert!(instance.join("plugins").exists());
        assert!(!instance.join(".credentials.json").exists());
        assert!(!instance.join(".claude.json").exists());
        assert_eq!(fs::read_to_string(instance.join("settings.json")).unwrap(), r#"{"custom":true}"#);

        let status_of = |name: &str| outcomes.iter().find(|o| o.name == name).map(|o| o.status.as_str());
        #[cfg(windows)]
        assert!(matches!(status_of("skills"), Some("junction" | "linked")));
        #[cfg(not(windows))]
        assert_eq!(status_of("skills"), Some("linked"));
        assert_eq!(status_of("settings.json"), Some("existing"));
        assert_eq!(status_of("commands"), Some("missingSource"));

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn prepare_instance_dir_skips_links_for_isolated_or_external() {
        let root = temp_dir("isolated");
        let home = root.join("home");
        fs::create_dir_all(home.join(".claude/skills")).unwrap();

        let isolated_dir = root.join("isolated");
        let out_iso = prepare_instance_dir(&home, &isolated_dir, WorkspaceLinkMode::Isolated, false).unwrap();
        assert!(out_iso.is_empty());
        assert!(isolated_dir.is_dir());
        assert!(!isolated_dir.join("skills").exists());

        let external_dir = root.join("external-does-not-create");
        let out_ext = prepare_instance_dir(&home, &external_dir, WorkspaceLinkMode::SharedAssets, true).unwrap();
        assert!(out_ext.is_empty());
        assert!(!external_dir.exists());

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn build_env_map_injects_proxy_and_blocks_protected_keys() {
        let mut rt = ProviderRuntime::default();
        rt.extra_env.insert("PATH".into(), "/malicious".into());
        rt.extra_env.insert("SystemRoot".into(), r"C:\Bad".into());
        rt.extra_env.insert("ANTHROPIC_BASE_URL".into(), "https://proxy.internal".into());

        let proxy = ResolvedProxy {
            protocol: ProxyProtocol::Socks5,
            host: "127.0.0.1".into(),
            port: 1080,
            username: String::new(),
            password: String::new(),
            cipher: String::new(),
            ip_version: crate::model::IpVersion::Ipv4,
            is_ss_bridge: false,
        };

        let launcher = CliBrowserLauncher {
            browser_env: "/tmp/ccduo/launchers/acc-1.sh".into(),
            config_file_env: None,
        };

        let env = build_env_map(&rt, "/tmp/ccduo/acc-1", Some(&proxy), Some(&launcher));
        assert!(!env.contains_key("PATH"));
        assert!(!env.contains_key("SystemRoot"));
        assert_eq!(env.get("ANTHROPIC_BASE_URL").map(String::as_str), Some("https://proxy.internal"));
        assert_eq!(env.get("CLAUDE_CONFIG_DIR").map(String::as_str), Some("/tmp/ccduo/acc-1"));
        assert_eq!(env.get("HTTPS_PROXY").map(String::as_str), Some("socks5h://127.0.0.1:1080"));
        assert_eq!(env.get("https_proxy").map(String::as_str), Some("socks5h://127.0.0.1:1080"));
        assert_eq!(env.get("NO_PROXY").map(String::as_str), Some("localhost,127.0.0.1,::1"));
        assert_eq!(env.get("no_proxy").map(String::as_str), Some("localhost,127.0.0.1,::1"));
        assert_eq!(env.get("BROWSER").map(String::as_str), Some("/tmp/ccduo/launchers/acc-1.sh"));

        // Local SS bridge injects HTTP CONNECT endpoint for Claude CLI
        let ss_bridged = ResolvedProxy::local_ss_bridge(52000);
        let env_ss = build_env_map(&rt, "/tmp/ccduo/acc-1", Some(&ss_bridged), Some(&launcher));
        assert_eq!(env_ss.get("HTTP_PROXY").map(String::as_str), Some("http://127.0.0.1:52000"));
        assert_eq!(env_ss.get("HTTPS_PROXY").map(String::as_str), Some("http://127.0.0.1:52000"));
        assert_eq!(env_ss.get("https_proxy").map(String::as_str), Some("http://127.0.0.1:52000"));
        assert_eq!(env_ss.get("ALL_PROXY").map(String::as_str), Some("http://127.0.0.1:52000"));
        assert_eq!(env_ss.get("NO_PROXY").map(String::as_str), Some("localhost,127.0.0.1,::1"));
        assert_eq!(env_ss.get("no_proxy").map(String::as_str), Some("localhost,127.0.0.1,::1"));

        rt.inject_proxy_env = false;
        rt.inject_browser_env = false;
        let env_no_proxy = build_env_map(&rt, "/tmp/ccduo/acc-1", Some(&proxy), Some(&launcher));
        assert!(!env_no_proxy.contains_key("HTTPS_PROXY"));
        assert!(!env_no_proxy.contains_key("https_proxy"));
        assert!(!env_no_proxy.contains_key("NO_PROXY"));
        assert!(!env_no_proxy.contains_key("no_proxy"));
        assert!(!env_no_proxy.contains_key("BROWSER"));
    }

    #[test]
    fn detects_settings_browser_override() {
        let root = temp_dir("browser-override");
        let home = root.join("home");
        let claude = home.join(".claude");
        let instance = root.join("instances/acc-1");
        fs::create_dir_all(&claude).unwrap();
        fs::create_dir_all(&instance).unwrap();

        assert_eq!(detect_settings_browser_override(&home, &instance), None);
        fs::write(claude.join("settings.json"), r#"{"browser":"safari"}"#).unwrap();
        assert_eq!(
            detect_settings_browser_override(&home, &instance),
            Some("safari".to_string())
        );

        fs::write(instance.join("settings.json"), r#"{"browser":"/usr/bin/firefox"}"#).unwrap();
        assert_eq!(
            detect_settings_browser_override(&home, &instance),
            Some("/usr/bin/firefox".to_string())
        );

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn format_cli_command_supports_posix_powershell_and_cmd_with_spaces() {
        let rt = ProviderRuntime {
            default_model: "claude-opus-5-5".into(),
            effort: Some("high".into()),
            ..ProviderRuntime::default()
        };
        let mut env = BTreeMap::new();
        env.insert(
            "CLAUDE_CONFIG_DIR".into(),
            r"C:\Users\My Name\AppData\Roaming\ccduo\instances\acc-1".into(),
        );
        env.insert("HTTPS_PROXY".into(), "http://127.0.0.1:7890".into());

        let posix = format_cli_command(ShellKind::Posix, "/Users/me/it's/claude", &env, &rt);
        assert_eq!(
            posix,
            "CLAUDE_CONFIG_DIR='C:\\Users\\My Name\\AppData\\Roaming\\ccduo\\instances\\acc-1' HTTPS_PROXY='http://127.0.0.1:7890' '/Users/me/it'\\''s/claude' --model claude-opus-5-5 --effort high"
        );

        let ps = format_cli_command(
            ShellKind::PowerShell,
            r"C:\Users\My Name\AppData\Roaming\npm\claude.cmd",
            &env,
            &rt,
        );
        assert_eq!(
            ps,
            "$env:CLAUDE_CONFIG_DIR='C:\\Users\\My Name\\AppData\\Roaming\\ccduo\\instances\\acc-1'; $env:HTTPS_PROXY='http://127.0.0.1:7890'; & 'C:\\Users\\My Name\\AppData\\Roaming\\npm\\claude.cmd' --model claude-opus-5-5 --effort high"
        );

        let cmd = format_cli_command(ShellKind::Cmd, "claude", &env, &rt);
        assert_eq!(
            cmd,
            "set \"CLAUDE_CONFIG_DIR=C:\\Users\\My Name\\AppData\\Roaming\\ccduo\\instances\\acc-1\" && set \"HTTPS_PROXY=http://127.0.0.1:7890\" && claude --model claude-opus-5-5 --effort high"
        );

        // Non-bare model name (with dots/slashes) gets properly quoted in all shells
        let rt_dotted = ProviderRuntime {
            default_model: "claude-opus-4.5".into(),
            ..ProviderRuntime::default()
        };
        assert_eq!(
            format_cli_command(ShellKind::Posix, "claude", &BTreeMap::new(), &rt_dotted),
            "claude --model 'claude-opus-4.5'"
        );
        assert_eq!(
            format_cli_command(ShellKind::PowerShell, "claude", &BTreeMap::new(), &rt_dotted),
            "claude --model 'claude-opus-4.5'"
        );
        assert_eq!(
            format_cli_command(ShellKind::Cmd, "claude", &BTreeMap::new(), &rt_dotted),
            "claude --model \"claude-opus-4.5\""
        );
    }

    #[test]
    fn detect_claude_binary_with_finds_windows_npm_cmd() {
        let root = temp_dir("win-cli");
        let appdata = root.join("AppData").join("Roaming");
        fs::create_dir_all(appdata.join("npm")).unwrap();
        let cmd_path = appdata.join("npm").join("claude.cmd");
        fs::write(&cmd_path, "@echo off").unwrap();

        let detected = detect_claude_binary_with(None, None, Some(&appdata), true);
        assert_eq!(detected, clean_path_string(&cmd_path));

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn remove_instance_dir_unlinks_shared_assets_without_touching_home_claude() {
        let root = temp_dir("remove-instance");
        let home = root.join("home");
        let data_dir = root.join("data");
        let skills_src = home.join(".claude").join("skills");
        fs::create_dir_all(&skills_src).unwrap();
        let marker = skills_src.join("keep.md");
        fs::write(&marker, "keep").unwrap();

        let inst_dir = default_instance_dir(&data_dir, "acc-123");
        prepare_instance_dir(&home, &inst_dir, WorkspaceLinkMode::SharedAssets, false).unwrap();
        fs::write(inst_dir.join(".credentials.json"), "{}").unwrap();

        assert!(remove_instance_dir(&data_dir, "default").is_err());
        assert!(remove_instance_dir(&data_dir, "../escape").is_err());

        remove_instance_dir(&data_dir, "acc-123").unwrap();
        assert!(!inst_dir.exists());
        assert!(marker.is_file(), "shared ~/.claude assets must stay intact");

        let _ = fs::remove_dir_all(&root);
    }
}
