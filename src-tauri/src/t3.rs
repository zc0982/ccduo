//! Read-only discovery and scanning of local T3 Code `claudeAgent` provider instances.
//! Reads only non-sensitive metadata from `userdata/settings.json` and `caches/<instanceId>.json`.

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::model::{T3DetectionSummary, T3DiscoveredInstance, T3TypographySettings};
use crate::runtime::{clean_path_str, expand_tilde_path, is_host_default_claude_dir};

const CLAUDE_DRIVER: &str = "claudeAgent";

const EXTERNAL_AUTH_CONFIG_KEYS: &[&str] = &[
    "apiKey",
    "authToken",
    "oauthToken",
    "apiKeyHelper",
    "awsAuthRefresh",
    "gcpAuthRefresh",
];

/// Returns candidate T3 Code root directories in priority order (macOS/Linux + Windows fallbacks).
pub fn candidate_roots(
    home: Option<&Path>,
    appdata: Option<&Path>,
    local_appdata: Option<&Path>,
) -> Vec<PathBuf> {
    let mut roots = Vec::new();
    let mut push_unique = |p: PathBuf| {
        if !p.as_os_str().is_empty() && !roots.contains(&p) {
            roots.push(p);
        }
    };

    if let Some(h) = home {
        push_unique(h.join(".t3"));
    }
    if let Some(ad) = appdata {
        push_unique(ad.join("T3 Code"));
    }
    if let Some(lad) = local_appdata {
        push_unique(lad.join("T3 Code"));
    }
    roots
}

pub fn find_t3_root_from(candidates: &[PathBuf]) -> Option<PathBuf> {
    find_t3_root_with(candidates, "settings.json")
}

fn find_t3_root_with(candidates: &[PathBuf], file_name: &str) -> Option<PathBuf> {
    candidates
        .iter()
        .find(|root| root.join("userdata").join(file_name).is_file())
        .cloned()
}

fn local_candidates(home: Option<&Path>) -> Vec<PathBuf> {
    let appdata = std::env::var_os("APPDATA").map(PathBuf::from);
    let local_appdata = std::env::var_os("LOCALAPPDATA").map(PathBuf::from);
    candidate_roots(home, appdata.as_deref(), local_appdata.as_deref())
}

fn find_local_t3_root(home: Option<&Path>) -> Option<PathBuf> {
    find_t3_root_from(&local_candidates(home))
}

/// Lightweight detection used when loading the accounts page. Never modifies T3 Code files.
pub fn detect(home: Option<&Path>, imported_ids: &HashSet<String>) -> T3DetectionSummary {
    let Some(root) = find_local_t3_root(home) else {
        return T3DetectionSummary {
            detected: false,
            root_path: None,
            total: 0,
            unimported: 0,
        };
    };

    let instances = scan_root_with_home(&root, home, imported_ids).unwrap_or_default();
    let total = instances.len() as u32;
    let unimported = instances.iter().filter(|i| !i.already_imported).count() as u32;

    T3DetectionSummary {
        detected: true,
        root_path: Some(clean_path_str(&root.to_string_lossy())),
        total,
        unimported,
    }
}

/// Scans the local T3 Code directory and returns discovered `claudeAgent` provider instances.
pub fn scan(home: Option<&Path>, imported_ids: &HashSet<String>) -> Result<Vec<T3DiscoveredInstance>, String> {
    let Some(root) = find_local_t3_root(home) else {
        return Ok(Vec::new());
    };
    scan_root_with_home(&root, home, imported_ids)
}

/// Scans a specific T3 Code root directory. Strictly read-only and restricted to non-sensitive keys.
#[cfg_attr(not(test), allow(dead_code))]
pub fn scan_root(root: &Path, imported_ids: &HashSet<String>) -> Result<Vec<T3DiscoveredInstance>, String> {
    scan_root_with_home(root, None, imported_ids)
}

/// Scans a specific T3 Code root directory, expanding `~` and distinguishing explicit `config.homePath`
/// from default `cache.runtimePaths.homePath` pointing to the host `~/.claude`.
pub fn scan_root_with_home(
    root: &Path,
    home: Option<&Path>,
    imported_ids: &HashSet<String>,
) -> Result<Vec<T3DiscoveredInstance>, String> {
    let settings_path = root.join("userdata").join("settings.json");
    let raw = match fs::read_to_string(&settings_path) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(format!("无法读取 T3 Code 设置：{e}")),
    };

    let settings: Value = serde_json::from_str(&raw).unwrap_or(Value::Null);
    let Some(providers) = settings.get("providerInstances").and_then(|v| v.as_object()) else {
        return Ok(Vec::new());
    };

    let caches_dir = root.join("caches");
    let mut results = Vec::new();

    for (instance_id, entry) in providers {
        if entry.get("driver").and_then(|v| v.as_str()) != Some(CLAUDE_DRIVER) {
            continue;
        }

        let cache = read_cache_json(&caches_dir.join(format!("{instance_id}.json")));

        let display_name = non_empty_str(entry.get("displayName"))
            .or_else(|| cache.as_ref().and_then(|c| non_empty_str(c.get("displayName"))))
            .unwrap_or_else(|| instance_id.clone());

        let enabled = entry
            .get("enabled")
            .and_then(|v| v.as_bool())
            .or_else(|| cache.as_ref().and_then(|c| c.get("enabled").and_then(|v| v.as_bool())))
            .unwrap_or(true);

        let config_obj = entry.get("config");
        let explicit_config_dir = config_obj
            .and_then(|c| non_empty_str(c.get("homePath")))
            .or_else(|| config_obj.and_then(|c| non_empty_str(c.get("configDir"))))
            .or_else(|| config_obj.and_then(|c| non_empty_str(c.get("claudeConfigDir"))))
            .or_else(|| non_empty_str(entry.get("configDir")))
            .or_else(|| non_empty_str(entry.get("claudeConfigDir")))
            .or_else(|| entry.get("env").and_then(|e| non_empty_str(e.get("CLAUDE_CONFIG_DIR"))))
            .or_else(|| {
                config_obj
                    .and_then(|c| c.get("env"))
                    .and_then(|e| non_empty_str(e.get("CLAUDE_CONFIG_DIR")))
            })
            .or_else(|| {
                cache
                    .as_ref()
                    .and_then(|c| c.get("runtimePaths"))
                    .and_then(|rp| non_empty_str(rp.get("shadowHomePath")))
            })
            .map(|s| expand_tilde_path(&s, home))
            .filter(|s| !s.is_empty());

        let config_dir = explicit_config_dir.or_else(|| {
            cache
                .as_ref()
                .and_then(|c| c.get("runtimePaths"))
                .and_then(|rp| non_empty_str(rp.get("homePath")))
                .map(|s| expand_tilde_path(&s, home))
                .filter(|s| !s.is_empty() && !is_host_default_claude_dir(s, home))
        });

        let binary_path = config_obj
            .and_then(|c| non_empty_str(c.get("binaryPath")))
            .or_else(|| config_obj.and_then(|c| non_empty_str(c.get("claudeBinaryPath"))))
            .or_else(|| non_empty_str(entry.get("binaryPath")))
            .or_else(|| non_empty_str(entry.get("claudeBinaryPath")))
            .map(|s| expand_tilde_path(&s, home))
            .filter(|s| !s.is_empty());

        let installed = cache
            .as_ref()
            .and_then(|c| c.get("installed").and_then(|v| v.as_bool()))
            .unwrap_or(false);
        let version = cache.as_ref().and_then(|c| non_empty_str(c.get("version")));
        let status = cache.as_ref().and_then(|c| non_empty_str(c.get("status")));
        let checked_at = cache.as_ref().and_then(|c| non_empty_str(c.get("checkedAt")));
        let default_model = cache.as_ref().and_then(extract_default_model);
        let has_external_auth = entry_has_external_auth(entry, config_obj);

        results.push(T3DiscoveredInstance {
            instance_id: instance_id.clone(),
            display_name,
            enabled,
            installed,
            version,
            status,
            default_model,
            config_dir,
            binary_path,
            checked_at,
            already_imported: imported_ids.contains(instance_id),
            has_external_auth,
        });
    }

    results.sort_by(|a, b| a.instance_id.cmp(&b.instance_id));
    Ok(results)
}

/// Reads font & typography preferences from local T3 Code `userdata/client-settings.json`.
/// Never modifies T3 Code files and strictly extracts whitelisted typography keys only.
pub fn read_typography(home: Option<&Path>) -> T3TypographySettings {
    let Some(root) = find_t3_root_with(&local_candidates(home), "client-settings.json") else {
        return T3TypographySettings::default();
    };
    read_typography_root(&root)
}

pub fn read_typography_root(root: &Path) -> T3TypographySettings {
    let path = root.join("userdata").join("client-settings.json");
    let Ok(raw) = fs::read_to_string(&path) else {
        return T3TypographySettings::default();
    };
    let Ok(Value::Object(obj)) = serde_json::from_str::<Value>(&raw) else {
        return T3TypographySettings::default();
    };

    T3TypographySettings {
        synced: true,
        font_family_sans: non_empty_str(obj.get("fontFamilySans")).unwrap_or_default(),
        font_family_code: non_empty_str(obj.get("fontFamilyCode")).unwrap_or_default(),
        font_size_interface: clamp_font_size(obj.get("fontSizeInterface"), 12, 20, 16),
        font_size_code: clamp_font_size(obj.get("fontSizeCode"), 10, 18, 13),
        font_smoothing: obj.get("fontSmoothing").and_then(|v| v.as_bool()).unwrap_or(true),
    }
}

fn clamp_font_size(value: Option<&Value>, min: u32, max: u32, default: u32) -> u32 {
    let Some(num) = value.and_then(|v| v.as_f64()) else {
        return default;
    };
    if !num.is_finite() {
        return default;
    }
    (num.round() as i64).clamp(min as i64, max as i64) as u32
}

fn read_cache_json(path: &Path) -> Option<Value> {
    let text = fs::read_to_string(path).ok()?;
    serde_json::from_str(&text).ok()
}

fn non_empty_str(value: Option<&Value>) -> Option<String> {
    value
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

fn extract_default_model(cache: &Value) -> Option<String> {
    let models = cache.get("models").and_then(|v| v.as_array())?;
    models
        .iter()
        .find(|m| m.get("isDefault").and_then(|v| v.as_bool()) == Some(true))
        .and_then(|m| non_empty_str(m.get("slug")))
        .or_else(|| models.first().and_then(|m| non_empty_str(m.get("slug"))))
}

fn value_is_present(val: &Value) -> bool {
    match val {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::String(s) => !s.trim().is_empty(),
        _ => true,
    }
}

fn env_obj_has_external_auth(env_val: Option<&Value>) -> bool {
    let Some(map) = env_val.and_then(|v| v.as_object()) else {
        return false;
    };
    map.iter()
        .any(|(k, v)| crate::identity::is_auth_env_key(k) && value_is_present(v))
}

fn obj_has_external_auth_keys(obj: Option<&Value>) -> bool {
    let Some(map) = obj.and_then(|v| v.as_object()) else {
        return false;
    };
    EXTERNAL_AUTH_CONFIG_KEYS
        .iter()
        .any(|key| map.get(*key).is_some_and(value_is_present))
}

/// Checks only key presence/non-emptiness for external T3 authentication settings;
/// never retains, copies, or logs secret values.
fn entry_has_external_auth(entry: &Value, config_obj: Option<&Value>) -> bool {
    env_obj_has_external_auth(entry.get("env"))
        || env_obj_has_external_auth(config_obj.and_then(|c| c.get("env")))
        || obj_has_external_auth_keys(Some(entry))
        || obj_has_external_auth_keys(config_obj)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(label: &str) -> PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!("ccduo-t3-test-{label}-{nanos}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn candidate_roots_orders_home_and_windows_fallbacks_uniquely() {
        let home = PathBuf::from(r"C:\Users\Alice");
        let appdata = PathBuf::from(r"C:\Users\Alice\AppData\Roaming");
        let local = PathBuf::from(r"C:\Users\Alice\AppData\Local");
        let roots = candidate_roots(Some(&home), Some(&appdata), Some(&local));
        assert_eq!(
            roots,
            vec![
                home.join(".t3"),
                appdata.join("T3 Code"),
                local.join("T3 Code"),
            ]
        );
    }

    #[test]
    fn scan_root_returns_empty_when_settings_missing_or_corrupt() {
        let root = temp_dir("missing");
        let imported = HashSet::new();
        assert!(scan_root(&root, &imported).unwrap().is_empty());

        fs::create_dir_all(root.join("userdata")).unwrap();
        fs::write(root.join("userdata").join("settings.json"), "{broken json").unwrap();
        assert!(scan_root(&root, &imported).unwrap().is_empty());

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn scan_root_filters_claude_driver_ignores_stale_caches_and_dedups() {
        let root = temp_dir("scan");
        fs::create_dir_all(root.join("userdata")).unwrap();
        fs::create_dir_all(root.join("caches")).unwrap();

        fs::write(
            root.join("userdata").join("settings.json"),
            r#"{
              "providerInstances": {
                "antigravity": { "driver": "antigravity", "displayName": "Antigravity", "enabled": true },
                "codex": { "driver": "codex" },
                "claudeAgent": { "driver": "claudeAgent", "enabled": false },
                "claudeAgent_2": {
                  "driver": "claudeAgent",
                  "displayName": "Work Claude",
                  "enabled": true,
                  "configDir": "\\\\?\\C:\\Users\\Alice\\.claude-work",
                  "binaryPath": "C:\\Users\\Alice\\AppData\\Roaming\\npm\\claude.cmd"
                }
              }
            }"#,
        )
        .unwrap();

        // Cache for claudeAgent with sensitive fields that must never be copied out
        fs::write(
            root.join("caches").join("claudeAgent.json"),
            r#"{
              "displayName": "Claude",
              "installed": true,
              "version": "2.1.0",
              "status": "ready",
              "auth": { "token": "secret-should-not-leak" },
              "checkedAt": "2026-12-04T00:00:00Z",
              "models": [
                { "slug": "claude-sonnet-5-5" },
                { "slug": "claude-opus-5-5", "isDefault": true }
              ]
            }"#,
        )
        .unwrap();

        // Stale cache file not in settings.json must NOT be discovered
        fs::write(
            root.join("caches").join("claudeAgent_stale.json"),
            r#"{ "displayName": "Stale", "driver": "claudeAgent" }"#,
        )
        .unwrap();

        let mut imported = HashSet::new();
        imported.insert("claudeAgent".to_string());

        let items = scan_root(&root, &imported).unwrap();
        assert_eq!(items.len(), 2);

        assert_eq!(items[0].instance_id, "claudeAgent");
        assert_eq!(items[0].display_name, "Claude");
        assert!(!items[0].enabled);
        assert!(items[0].installed);
        assert_eq!(items[0].version.as_deref(), Some("2.1.0"));
        assert_eq!(items[0].status.as_deref(), Some("ready"));
        assert_eq!(items[0].default_model.as_deref(), Some("claude-opus-5-5"));
        assert!(items[0].already_imported);

        assert_eq!(items[1].instance_id, "claudeAgent_2");
        assert_eq!(items[1].display_name, "Work Claude");
        assert!(items[1].enabled);
        assert_eq!(items[1].config_dir.as_deref(), Some(r"C:\Users\Alice\.claude-work"));
        assert_eq!(
            items[1].binary_path.as_deref(),
            Some(r"C:\Users\Alice\AppData\Roaming\npm\claude.cmd")
        );
        assert!(!items[1].already_imported);

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn read_typography_root_parses_clamps_and_handles_missing_or_corrupt_files() {
        let root = temp_dir("typography");
        assert_eq!(read_typography_root(&root), T3TypographySettings::default());

        fs::create_dir_all(root.join("userdata")).unwrap();
        fs::write(root.join("userdata").join("client-settings.json"), "{not valid json").unwrap();
        assert_eq!(read_typography_root(&root), T3TypographySettings::default());

        fs::write(
            root.join("userdata").join("client-settings.json"),
            r#"{
              "fontFamilySans": "IBM Plex Sans, PingFang SC",
              "fontFamilyCode": "JetBrains Mono",
              "fontSizeInterface": 18.4,
              "fontSizeCode": 28,
              "fontSmoothing": false,
              "secretLikeKey": "ignored"
            }"#,
        )
        .unwrap();

        let parsed = read_typography_root(&root);
        assert_eq!(
            parsed,
            T3TypographySettings {
                synced: true,
                font_family_sans: "IBM Plex Sans, PingFang SC".into(),
                font_family_code: "JetBrains Mono".into(),
                font_size_interface: 18,
                font_size_code: 18,
                font_smoothing: false,
            }
        );

        fs::write(
            root.join("userdata").join("client-settings.json"),
            r#"{ "fontSizeInterface": 6, "fontSizeCode": 4 }"#,
        )
        .unwrap();
        let clamped_low = read_typography_root(&root);
        assert_eq!(clamped_low.font_size_interface, 12);
        assert_eq!(clamped_low.font_size_code, 10);
        assert!(clamped_low.font_smoothing);

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn scan_root_with_home_parses_official_config_home_path_and_expands_tilde() {
        let root = temp_dir("official-t3");
        let home = root.join("alice");
        fs::create_dir_all(root.join("userdata")).unwrap();
        fs::create_dir_all(root.join("caches")).unwrap();

        fs::write(
            root.join("userdata").join("settings.json"),
            r#"{
              "providerInstances": {
                "claudeAgent": { "driver": "claudeAgent", "displayName": "Default T3" },
                "claudeAgent_work": {
                  "driver": "claudeAgent",
                  "displayName": "Work T3",
                  "config": {
                    "homePath": "~/.claude-work",
                    "binaryPath": "~/.local/bin/claude"
                  }
                },
                "claudeAgent_explicit_default": {
                  "driver": "claudeAgent",
                  "displayName": "Explicit Host Slot",
                  "config": { "homePath": "~/.claude" }
                }
              }
            }"#,
        )
        .unwrap();

        // Cache reports host ~/.claude as runtimePaths.homePath for default instance; must stay None
        // so CCDuo knows the user did NOT explicitly bind CLAUDE_CONFIG_DIR=~/.claude.
        fs::write(
            root.join("caches").join("claudeAgent.json"),
            serde_json::json!({
                "status": "ready",
                "runtimePaths": {
                    "homePath": home.join(".claude").to_string_lossy(),
                    "shadowHomePath": null
                }
            })
            .to_string(),
        )
        .unwrap();

        let items = scan_root_with_home(&root, Some(&home), &HashSet::new()).unwrap();
        assert_eq!(items.len(), 3);

        let def = items.iter().find(|i| i.instance_id == "claudeAgent").unwrap();
        assert_eq!(def.config_dir, None);

        let exp = items.iter().find(|i| i.instance_id == "claudeAgent_explicit_default").unwrap();
        assert_eq!(exp.config_dir.as_deref(), Some(crate::runtime::clean_path_string(&home.join(".claude")).as_str()));

        let work = items.iter().find(|i| i.instance_id == "claudeAgent_work").unwrap();
        assert_eq!(work.config_dir.as_deref(), Some(crate::runtime::clean_path_string(&home.join(".claude-work")).as_str()));
        assert_eq!(
            work.binary_path.as_deref(),
            Some(crate::runtime::clean_path_string(&home.join(".local").join("bin").join("claude")).as_str())
        );
        assert!(!work.has_external_auth);

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn scan_root_marks_external_auth_keys_without_copying_values() {
        let root = temp_dir("ext-auth");
        fs::create_dir_all(root.join("userdata")).unwrap();
        fs::write(
            root.join("userdata").join("settings.json"),
            r#"{
              "providerInstances": {
                "claudeAgent": {
                  "driver": "claudeAgent",
                  "displayName": "Env Keyed",
                  "config": {
                    "env": { "ANTHROPIC_API_KEY": "redacted-test-placeholder" }
                  }
                },
                "claudeAgent_helper": {
                  "driver": "claudeAgent",
                  "displayName": "Helper Instance",
                  "config": {
                    "homePath": "~/.claude-helper",
                    "apiKeyHelper": "/bin/helper"
                  }
                },
                "claudeAgent_clean": {
                  "driver": "claudeAgent",
                  "displayName": "Clean Instance",
                  "config": {
                    "env": { "ANTHROPIC_API_KEY": "  ", "HTTP_PROXY": "http://127.0.0.1:7890" },
                    "apiKey": null
                  }
                }
              }
            }"#,
        )
        .unwrap();

        let items = scan_root(&root, &HashSet::new()).unwrap();
        assert_eq!(items.len(), 3);
        assert!(items.iter().find(|i| i.instance_id == "claudeAgent").unwrap().has_external_auth);
        assert!(items.iter().find(|i| i.instance_id == "claudeAgent_helper").unwrap().has_external_auth);
        assert!(!items.iter().find(|i| i.instance_id == "claudeAgent_clean").unwrap().has_external_auth);

        let _ = fs::remove_dir_all(&root);
    }
}
