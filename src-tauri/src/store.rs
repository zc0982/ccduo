//! Local persistence: one JSON document in the app data directory.

use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::model::{
    Account, AccountInput, AccountSource, AccountStatus, AppSnapshot, Identity, ProviderRuntime,
    ProxyConfig, ProxyMode, T3DiscoveredInstance, WorkspaceLinkMode,
};
use crate::runtime;

const STATE_FILE: &str = "state.json";
pub const DEFAULT_ACCOUNT_ID: &str = "default";

pub struct Store {
    path: PathBuf,
    data: AppSnapshot,
}

impl Store {
    /// Loads `state.json`, falling back to a fresh state with the built-in 默认账号.
    /// A corrupt file is kept aside as `state.json.bak` rather than overwritten silently.
    pub fn load(dir: &Path) -> Self {
        let path = dir.join(STATE_FILE);
        let data = match fs::read_to_string(&path) {
            Ok(text) => serde_json::from_str::<AppSnapshot>(&text).unwrap_or_else(|err| {
                eprintln!("[ccduo] state.json unreadable ({err}); starting fresh");
                let _ = fs::rename(&path, dir.join("state.json.bak"));
                Self::initial()
            }),
            Err(_) => Self::initial(),
        };
        Store { path, data }
    }

    fn initial() -> AppSnapshot {
        AppSnapshot {
            accounts: vec![Account {
                id: DEFAULT_ACCOUNT_ID.into(),
                name: "默认账号".into(),
                source: AccountSource::Local,
                identity: None,
                proxy: None,
                browser: None,
                runtime: None,
                status: AccountStatus::Empty,
                created_at: now_ms(),
            }],
            current_account_id: DEFAULT_ACCOUNT_ID.into(),
            proxies: Vec::new(),
        }
    }

    fn save(&self) -> Result<(), String> {
        let text = serde_json::to_string_pretty(&self.data).map_err(|e| e.to_string())?;
        let tmp = self.path.with_extension("json.tmp");
        fs::write(&tmp, text).map_err(|e| format!("无法写入账号数据：{e}"))?;
        fs::rename(&tmp, &self.path).map_err(|e| format!("无法保存账号数据：{e}"))
    }

    pub fn snapshot(&self) -> AppSnapshot {
        self.data.clone()
    }

    pub fn account(&self, id: &str) -> Result<&Account, String> {
        self.data.accounts.iter().find(|a| a.id == id).ok_or_else(|| "账号不存在".to_string())
    }

    pub fn imported_t3_ids(&self) -> HashSet<String> {
        self.data
            .accounts
            .iter()
            .filter_map(|a| a.runtime.as_ref().and_then(|r| r.t3_instance_id.clone()))
            .collect()
    }

    pub fn create_account(&mut self, input: AccountInput, data_dir: &Path) -> Result<Account, String> {
        self.validate(&input, None)?;
        let id = new_id();
        let rt = normalize_runtime(input.runtime, &id, data_dir, None, false);
        let account = Account {
            id,
            name: input.name.trim().to_string(),
            source: AccountSource::Local,
            identity: None,
            proxy: Some(input.proxy),
            browser: Some(input.browser),
            runtime: Some(rt),
            status: AccountStatus::Empty,
            created_at: now_ms(),
        };
        self.data.accounts.push(account.clone());
        self.save()?;
        Ok(account)
    }

    pub fn update_account(&mut self, id: &str, input: AccountInput, data_dir: &Path) -> Result<Account, String> {
        self.validate(&input, Some(id))?;
        let account = self.data.accounts.iter_mut().find(|a| a.id == id).ok_or("账号不存在")?;
        let prev_rt = account.runtime.clone();
        let next_rt = match input.runtime {
            Some(rt) => Some(normalize_runtime(
                Some(rt),
                id,
                data_dir,
                prev_rt.as_ref(),
                account.source == AccountSource::T3Code,
            )),
            None => prev_rt.or_else(|| {
                if id == DEFAULT_ACCOUNT_ID {
                    None
                } else {
                    Some(normalize_runtime(None, id, data_dir, None, false))
                }
            }),
        };

        account.name = input.name.trim().to_string();
        account.proxy = Some(input.proxy);
        account.browser = Some(input.browser);
        account.runtime = next_rt;
        let updated = account.clone();
        self.save()?;
        Ok(updated)
    }

    /// Ensures the account has a concrete `ProviderRuntime` ready for CLI launch.
    pub fn ensure_runtime(&mut self, id: &str, home: &Path, data_dir: &Path) -> Result<ProviderRuntime, String> {
        let account = self.data.accounts.iter_mut().find(|a| a.id == id).ok_or("账号不存在")?;
        let mut changed = false;
        let mut rt = match account.runtime.clone() {
            Some(existing) => existing,
            None => {
                changed = true;
                if id == DEFAULT_ACCOUNT_ID {
                    ProviderRuntime {
                        config_dir: runtime::clean_path_string(&home.join(".claude")),
                        external_config: true,
                        ..ProviderRuntime::default()
                    }
                } else {
                    ProviderRuntime {
                        config_dir: runtime::clean_path_string(&runtime::default_instance_dir(data_dir, id)),
                        ..ProviderRuntime::default()
                    }
                }
            }
        };

        if rt.config_dir.trim().is_empty() {
            changed = true;
            rt.config_dir = if id == DEFAULT_ACCOUNT_ID || rt.external_config {
                runtime::clean_path_string(&home.join(".claude"))
            } else {
                runtime::clean_path_string(&runtime::default_instance_dir(data_dir, id))
            };
        }

        if changed {
            account.runtime = Some(rt.clone());
            self.save()?;
        }
        Ok(rt)
    }

    pub fn import_t3_instances(
        &mut self,
        instances: &[T3DiscoveredInstance],
        home: Option<&Path>,
    ) -> Result<AppSnapshot, String> {
        let mut imported = self.imported_t3_ids();
        let mut added = false;

        for inst in instances {
            if !imported.insert(inst.instance_id.clone()) {
                continue;
            }
            let ready = inst.status.as_deref() == Some("ready");
            let config_dir = inst
                .config_dir
                .clone()
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| {
                    home.map(|h| runtime::clean_path_string(&h.join(".claude")))
                        .unwrap_or_default()
                });

            let account = Account {
                id: new_id(),
                name: inst.display_name.clone(),
                source: AccountSource::T3Code,
                identity: ready.then(|| Identity {
                    label: format!("T3 · {}", inst.instance_id),
                }),
                proxy: Some(ProxyConfig {
                    mode: ProxyMode::System,
                    custom: None,
                    pool_proxy_id: None,
                }),
                browser: None,
                runtime: Some(ProviderRuntime {
                    t3_instance_id: Some(inst.instance_id.clone()),
                    config_dir,
                    binary_path: inst.binary_path.clone().unwrap_or_default(),
                    default_model: inst.default_model.clone().unwrap_or_default(),
                    effort: None,
                    fast_mode: false,
                    inject_proxy_env: true,
                    extra_env: BTreeMap::new(),
                    workspace_mode: WorkspaceLinkMode::SharedAssets,
                    external_config: true,
                }),
                status: if ready { AccountStatus::Active } else { AccountStatus::Empty },
                created_at: now_ms(),
            };
            self.data.accounts.push(account);
            added = true;
        }

        if added {
            self.save()?;
        }
        Ok(self.snapshot())
    }

    pub fn switch_account(&mut self, id: &str) -> Result<AppSnapshot, String> {
        self.account(id)?;
        self.data.current_account_id = id.to_string();
        self.save()?;
        Ok(self.snapshot())
    }

    pub fn mark_login_requested(&mut self, id: &str) -> Result<Account, String> {
        let account = self.data.accounts.iter_mut().find(|a| a.id == id).ok_or("账号不存在")?;
        if account.status != AccountStatus::Active {
            account.status = AccountStatus::PendingLogin;
        }
        let updated = account.clone();
        self.save()?;
        Ok(updated)
    }

    fn validate(&self, input: &AccountInput, editing: Option<&str>) -> Result<(), String> {
        if input.name.trim().is_empty() {
            return Err("请填写账号名称".into());
        }
        let window = input.browser.name.trim();
        if window.is_empty() {
            return Err("请填写浏览器名称".into());
        }
        let window_taken = self.data.accounts.iter().any(|a| {
            Some(a.id.as_str()) != editing && a.browser.as_ref().is_some_and(|b| b.name.trim() == window)
        });
        if window_taken {
            return Err(format!("浏览器窗口“{window}”已被其他账号使用"));
        }
        if input.browser.startup_urls.is_empty()
            || input
                .browser
                .startup_urls
                .iter()
                .any(|u| !(u.starts_with("http://") || u.starts_with("https://")))
        {
            return Err("启动网页需以 http:// 或 https:// 开头".into());
        }
        if let Some(rt) = &input.runtime {
            for key in rt.extra_env.keys() {
                if !runtime::is_valid_env_key(key) {
                    return Err(format!("环境变量名“{key}”无效"));
                }
            }
        }
        match input.proxy.mode {
            ProxyMode::System => Ok(()),
            ProxyMode::Custom => match &input.proxy.custom {
                Some(c) if !c.host.trim().is_empty() && c.port.is_some_and(|p| p > 0) => Ok(()),
                _ => Err("请填写代理主机与端口".into()),
            },
            ProxyMode::Pool => match &input.proxy.pool_proxy_id {
                Some(pid) if self.data.proxies.iter().any(|p| &p.id == pid) => Ok(()),
                _ => Err("所选代理不在代理池中".into()),
            },
        }
    }
}

fn normalize_runtime(
    input: Option<ProviderRuntime>,
    id: &str,
    data_dir: &Path,
    prev: Option<&ProviderRuntime>,
    is_t3: bool,
) -> ProviderRuntime {
    let mut rt = input.unwrap_or_default();
    if let Some(p) = prev {
        if rt.t3_instance_id.is_none() {
            rt.t3_instance_id = p.t3_instance_id.clone();
        }
        rt.external_config = rt.external_config || p.external_config;
        if rt.config_dir.trim().is_empty() {
            rt.config_dir = p.config_dir.clone();
        }
    }
    if is_t3 {
        rt.external_config = true;
    }

    let cleaned_dir = runtime::clean_path_str(rt.config_dir.trim());
    rt.config_dir = if cleaned_dir.is_empty() && !rt.external_config && id != DEFAULT_ACCOUNT_ID {
        runtime::clean_path_string(&runtime::default_instance_dir(data_dir, id))
    } else {
        cleaned_dir
    };
    rt.binary_path = runtime::clean_path_str(rt.binary_path.trim());
    rt.default_model = rt.default_model.trim().to_string();
    rt.effort = rt.effort.and_then(|e| {
        let trimmed = e.trim().to_string();
        if trimmed.is_empty() { None } else { Some(trimmed) }
    });
    rt
}

pub fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

fn new_id() -> String {
    static COUNTER: AtomicU32 = AtomicU32::new(0);
    format!("acc-{:x}{:03x}", now_ms(), COUNTER.fetch_add(1, Ordering::Relaxed) & 0xfff)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{BrowserEngine, BrowserOs, BrowserProfile, GeoPrompt, MatchMode};

    fn temp_dir(label: &str) -> PathBuf {
        let nanos = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
        let dir = std::env::temp_dir().join(format!("ccduo-store-test-{label}-{nanos}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn sample_input(name: &str, window: &str) -> AccountInput {
        AccountInput {
            name: name.into(),
            proxy: ProxyConfig {
                mode: ProxyMode::System,
                custom: None,
                pool_proxy_id: None,
            },
            browser: BrowserProfile {
                name: window.into(),
                os: BrowserOs::Macos,
                os_version: "host".into(),
                engine: BrowserEngine::Chrome,
                engine_version: "installed".into(),
                user_agent: String::new(),
                startup_urls: vec!["https://claude.ai/".into()],
                language: MatchMode::Ip,
                ui_language: MatchMode::Ip,
                timezone: MatchMode::Ip,
                geo_prompt: GeoPrompt::Block,
                geolocation: MatchMode::Ip,
                sound: true,
            },
            runtime: None,
        }
    }

    #[test]
    fn loads_legacy_state_json_without_source_or_runtime() {
        let dir = temp_dir("legacy");
        fs::write(
            dir.join(STATE_FILE),
            r#"{
              "accounts": [{
                "id": "default",
                "name": "默认账号",
                "identity": null,
                "proxy": null,
                "browser": null,
                "status": "empty",
                "createdAt": 1
              }],
              "currentAccountId": "default",
              "proxies": []
            }"#,
        )
        .unwrap();

        let store = Store::load(&dir);
        let acc = store.account("default").unwrap();
        assert_eq!(acc.source, AccountSource::Local);
        assert!(acc.runtime.is_none());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn t3_import_is_idempotent_and_update_preserves_t3_metadata() {
        let dir = temp_dir("t3-import");
        let home = dir.join("home");
        let mut store = Store::load(&dir);

        let discovered = vec![T3DiscoveredInstance {
            instance_id: "claudeAgent_2".into(),
            display_name: "Work Claude".into(),
            enabled: true,
            installed: true,
            version: Some("2.1.0".into()),
            status: Some("ready".into()),
            default_model: Some("claude-opus-5-5".into()),
            config_dir: None,
            binary_path: None,
            checked_at: None,
            already_imported: false,
        }];

        let snap1 = store.import_t3_instances(&discovered, Some(&home)).unwrap();
        assert_eq!(snap1.accounts.len(), 2);
        let imported = snap1.accounts.iter().find(|a| a.name == "Work Claude").unwrap();
        assert_eq!(imported.source, AccountSource::T3Code);
        assert_eq!(imported.status, AccountStatus::Active);
        assert!(imported.browser.is_none());
        assert_eq!(
            imported.runtime.as_ref().and_then(|r| r.t3_instance_id.as_deref()),
            Some("claudeAgent_2")
        );

        // Importing the same instance again does not duplicate
        let snap2 = store.import_t3_instances(&discovered, Some(&home)).unwrap();
        assert_eq!(snap2.accounts.len(), 2);

        // Associating a browser window later keeps source and t3InstanceId intact
        let mut patch = sample_input("Work Claude Updated", "win-work");
        patch.runtime = Some(ProviderRuntime {
            default_model: "claude-sonnet-5-5".into(),
            ..ProviderRuntime::default()
        });
        let updated = store.update_account(&imported.id, patch, &dir).unwrap();
        assert_eq!(updated.source, AccountSource::T3Code);
        assert_eq!(
            updated.runtime.as_ref().and_then(|r| r.t3_instance_id.as_deref()),
            Some("claudeAgent_2")
        );
        assert!(updated.runtime.as_ref().is_some_and(|r| r.external_config));
        assert_eq!(
            updated.runtime.as_ref().map(|r| r.default_model.as_str()),
            Some("claude-sonnet-5-5")
        );

        let _ = fs::remove_dir_all(&dir);
    }
}
