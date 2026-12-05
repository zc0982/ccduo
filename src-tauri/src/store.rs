//! Local persistence: one JSON document in the app data directory.

use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::Deserialize;

use crate::identity::{is_auth_env_key, AccountAuthProbe};
use crate::model::{
    Account, AccountInput, AccountSource, AccountStatus, AppSnapshot, BrowserProfile, BrowserWindow,
    BrowserWindowInput, ConfigBindMode, IpVersion, PoolProxy, ProviderRuntime, ProxyConfig, ProxyMode,
    ProxyProtocol, T3DiscoveredInstance, WindowExitCheck, WorkspaceLinkMode,
};
use crate::{runtime, ss_bridge};

const STATE_FILE: &str = "state.json";
const DEFAULT_SEED_ENV: &str = "CCDUO_SEED_PATH";
pub const DEFAULT_ACCOUNT_ID: &str = "default";
pub const DEFAULT_WINDOW_GROUP: &str = "默认分组";

/// Local private seed file schema (`~/.config/ccduo/default-seed.json`, mode `0600`, never in Git).
/// Applied only when `state.json` is initialized fresh (missing or unreadable).
#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct LocalSeed {
    #[serde(default)]
    proxies: Vec<PoolProxy>,
    #[serde(default)]
    windows: Vec<BrowserWindowInput>,
}

/// Resolves the private local seed file path (`$CCDUO_SEED_PATH` or `~/.config/ccduo/default-seed.json`).
pub fn default_seed_path(home: Option<&Path>) -> Option<PathBuf> {
    if let Some(override_path) = std::env::var_os(DEFAULT_SEED_ENV) {
        let trimmed = override_path.to_string_lossy().trim().to_string();
        if !trimmed.is_empty() {
            return Some(PathBuf::from(trimmed));
        }
    }
    home.map(|h| h.join(".config").join("ccduo").join("default-seed.json"))
}

pub struct Store {
    path: PathBuf,
    data: AppSnapshot,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccountProbeStamp {
    pub account_id: String,
    pub source: AccountSource,
    pub runtime: Option<ProviderRuntime>,
    pub login_requested_at: u64,
}

impl AccountProbeStamp {
    pub fn from_account(account: &Account) -> Self {
        Self {
            account_id: account.id.clone(),
            source: account.source,
            runtime: account.runtime.clone(),
            login_requested_at: account.login_requested_at,
        }
    }

    pub fn matches(&self, account: &Account) -> bool {
        account.id == self.account_id
            && account.source == self.source
            && account.runtime == self.runtime
            && account.login_requested_at == self.login_requested_at
    }
}

impl Store {
    /// Loads `state.json`, falling back to a fresh state with the built-in 默认账号.
    /// Does not read external host seed files (safe for isolated tests).
    #[allow(dead_code)]
    pub fn load(dir: &Path) -> Self {
        Self::load_with_seed(dir, None)
    }

    /// Loads `state.json`; when initializing fresh (missing or corrupt `state.json`),
    /// optionally seeds default windows/proxies from a private local file (`seed_path`).
    /// A corrupt `state.json` is kept aside as `state.json.bak` rather than overwritten silently.
    pub fn load_with_seed(dir: &Path, seed_path: Option<&Path>) -> Self {
        let path = dir.join(STATE_FILE);
        let had_file = path.exists();
        let mut fresh_state = !had_file;
        let data = match fs::read_to_string(&path) {
            Ok(text) => serde_json::from_str::<AppSnapshot>(&text).unwrap_or_else(|err| {
                eprintln!("[ccduo] state.json unreadable ({err}); starting fresh");
                let _ = fs::rename(&path, dir.join("state.json.bak"));
                fresh_state = true;
                Self::initial()
            }),
            Err(_) => {
                fresh_state = true;
                Self::initial()
            }
        };
        let mut store = Store { path, data };
        let migrated = store.normalize_and_migrate();
        let seeded = if fresh_state {
            seed_path.is_some_and(|p| store.apply_local_seed(p))
        } else {
            false
        };
        if (migrated && had_file) || seeded {
            let _ = store.save();
        }
        store
    }

    fn apply_local_seed(&mut self, seed_path: &Path) -> bool {
        let Ok(text) = fs::read_to_string(seed_path) else {
            return false;
        };
        let seed: LocalSeed = match serde_json::from_str(&text) {
            Ok(s) => s,
            Err(_) => {
                eprintln!("[ccduo] local seed file unreadable; skipping seed");
                return false;
            }
        };

        let mut applied = false;
        for proxy in seed.proxies {
            if !proxy.id.trim().is_empty() && !self.data.proxies.iter().any(|p| p.id == proxy.id) {
                self.data.proxies.push(proxy);
                applied = true;
            }
        }
        for win_input in seed.windows {
            if self.validate_window(&win_input, None).is_err() {
                eprintln!("[ccduo] skipped invalid window entry in local seed");
                continue;
            }
            let id = unique_window_id(&self.data.windows);
            let code = next_env_code(&self.data.windows);
            let group = normalize_group(&win_input.group);
            let account_id = normalize_account_id(win_input.account_id);
            let profile = normalize_browser_profile(win_input.profile);
            let proxy = normalize_proxy_config(win_input.proxy);

            self.data.windows.push(BrowserWindow {
                id: id.clone(),
                code,
                group,
                account_id: account_id.clone(),
                profile_key: id,
                proxy: proxy.clone(),
                profile: profile.clone(),
                last_check: None,
                created_at: now_ms(),
                last_launched_at: None,
            });
            if let Some(aid) = account_id.as_deref() {
                if let Some(acc) = self.data.accounts.iter_mut().find(|a| a.id == aid) {
                    acc.browser = Some(profile);
                    acc.proxy = Some(proxy);
                }
            }
            applied = true;
        }
        applied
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
                login_requested_at: 0,
            }],
            current_account_id: DEFAULT_ACCOUNT_ID.into(),
            proxies: Vec::new(),
            windows: Vec::new(),
        }
    }

    /// Migrates legacy `account.browser` entries into `windows` while keeping
    /// `profile_key == account.id` so existing `<data_dir>/profiles/<id>` data is preserved.
    fn normalize_and_migrate(&mut self) -> bool {
        let mut changed = false;
        let account_ids: HashSet<String> = self.data.accounts.iter().map(|a| a.id.clone()).collect();
        let mut claimed_accounts = HashSet::new();

        for w in &mut self.data.windows {
            if w.profile_key.trim().is_empty() {
                w.profile_key = w.id.clone();
                changed = true;
            }
            if w.group.trim().is_empty() {
                w.group = DEFAULT_WINDOW_GROUP.into();
                changed = true;
            }
            if let Some(aid) = w.account_id.clone() {
                if aid.trim().is_empty() || !account_ids.contains(&aid) || !claimed_accounts.insert(aid) {
                    w.account_id = None;
                    changed = true;
                }
            }
            if let Some(check) = w.last_check.as_mut() {
                if let Some(iana) = crate::network::resolve_iana_timezone(
                    check.country.as_deref(),
                    check.region.as_deref(),
                    check.city.as_deref(),
                    check.timezone.as_deref(),
                ) {
                    if check.timezone.as_deref() != Some(iana.as_str()) {
                        check.timezone = Some(iana);
                        changed = true;
                    }
                }
            }
        }

        let accounts_snapshot = self.data.accounts.clone();
        for account in accounts_snapshot {
            if let Some(profile) = account.browser {
                let has_window = self
                    .data
                    .windows
                    .iter()
                    .any(|w| w.account_id.as_deref() == Some(account.id.as_str()));
                if !has_window {
                    let win_id = unique_account_window_id(&self.data.windows, &account.id);
                    let code = next_env_code(&self.data.windows);
                    let proxy = account.proxy.unwrap_or_else(system_proxy);
                    self.data.windows.push(BrowserWindow {
                        id: win_id,
                        code,
                        group: DEFAULT_WINDOW_GROUP.into(),
                        account_id: Some(account.id.clone()),
                        profile_key: account.id.clone(),
                        proxy,
                        profile,
                        last_check: None,
                        created_at: account.created_at,
                        last_launched_at: None,
                    });
                    changed = true;
                }
            }
        }

        for idx in 0..self.data.windows.len() {
            if self.data.windows[idx].code.trim().is_empty() {
                let next_code = next_env_code(&self.data.windows);
                self.data.windows[idx].code = next_code;
                changed = true;
            }
        }

        changed
    }

    fn save(&self) -> Result<(), String> {
        let text = serde_json::to_string_pretty(&self.data).map_err(|e| e.to_string())?;
        let tmp = self.path.with_extension("json.tmp");
        #[cfg(unix)]
        {
            use std::io::Write;
            use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
            let mut file = fs::OpenOptions::new()
                .create(true)
                .truncate(true)
                .write(true)
                .mode(0o600)
                .open(&tmp)
                .map_err(|e| format!("无法写入账号数据：{e}"))?;
            file.write_all(text.as_bytes())
                .map_err(|e| format!("无法写入账号数据：{e}"))?;
            let _ = fs::set_permissions(&tmp, fs::Permissions::from_mode(0o600));
        }
        #[cfg(not(unix))]
        {
            fs::write(&tmp, text).map_err(|e| format!("无法写入账号数据：{e}"))?;
        }
        fs::rename(&tmp, &self.path).map_err(|e| format!("无法保存账号数据：{e}"))
    }

    pub fn snapshot(&self) -> AppSnapshot {
        self.data.clone()
    }

    pub fn account(&self, id: &str) -> Result<&Account, String> {
        self.data.accounts.iter().find(|a| a.id == id).ok_or_else(|| "账号不存在".to_string())
    }

    pub fn window(&self, id: &str) -> Result<&BrowserWindow, String> {
        self.data
            .windows
            .iter()
            .find(|w| w.id == id)
            .ok_or_else(|| "浏览器窗口不存在".to_string())
    }

    pub fn window_for_account(&self, account_id: &str) -> Option<&BrowserWindow> {
        self.data
            .windows
            .iter()
            .find(|w| w.account_id.as_deref() == Some(account_id))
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
        let existing_win_id = input
            .existing_window_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);

        let (proxy, profile) = if let Some(win_id) = existing_win_id.as_deref() {
            let win = self
                .data
                .windows
                .iter_mut()
                .find(|w| w.id == win_id)
                .ok_or_else(|| "浏览器窗口不存在".to_string())?;
            win.account_id = Some(id.clone());
            (win.proxy.clone(), win.profile.clone())
        } else {
            (
                normalize_proxy_config(input.proxy),
                normalize_browser_profile(input.browser),
            )
        };

        let account = Account {
            id: id.clone(),
            name: input.name.trim().to_string(),
            source: AccountSource::Local,
            identity: None,
            proxy: Some(proxy.clone()),
            browser: Some(profile.clone()),
            runtime: Some(rt),
            status: AccountStatus::Empty,
            created_at: now_ms(),
            login_requested_at: 0,
        };

        if existing_win_id.is_none() {
            let win_id = unique_account_window_id(&self.data.windows, &id);
            let code = next_env_code(&self.data.windows);
            self.data.windows.push(BrowserWindow {
                id: win_id,
                code,
                group: DEFAULT_WINDOW_GROUP.into(),
                account_id: Some(id),
                profile_key: account.id.clone(),
                proxy,
                profile,
                last_check: None,
                created_at: account.created_at,
                last_launched_at: None,
            });
        }

        self.data.accounts.push(account.clone());
        self.save()?;
        Ok(account)
    }

    pub fn update_account(&mut self, id: &str, input: AccountInput, data_dir: &Path) -> Result<Account, String> {
        self.validate(&input, Some(id))?;
        let idx = self
            .data
            .accounts
            .iter()
            .position(|a| a.id == id)
            .ok_or_else(|| "账号不存在".to_string())?;
        let (prev_rt, source, created_at) = {
            let acc = &self.data.accounts[idx];
            (acc.runtime.clone(), acc.source, acc.created_at)
        };
        let next_rt = match input.runtime {
            Some(rt) => Some(normalize_runtime(
                Some(rt),
                id,
                data_dir,
                prev_rt.as_ref(),
                source == AccountSource::T3Code,
            )),
            None => prev_rt.clone().or_else(|| {
                if id == DEFAULT_ACCOUNT_ID {
                    None
                } else {
                    Some(normalize_runtime(None, id, data_dir, None, false))
                }
            }),
        };

        let existing_win_id = input
            .existing_window_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);

        let (proxy, profile) = if let Some(win_id) = existing_win_id.as_deref() {
            // Unbind any different window previously attached to this account.
            for win in &mut self.data.windows {
                if win.account_id.as_deref() == Some(id) && win.id != win_id {
                    win.account_id = None;
                }
            }
            let target = self
                .data
                .windows
                .iter_mut()
                .find(|w| w.id == win_id)
                .ok_or_else(|| "浏览器窗口不存在".to_string())?;
            target.account_id = Some(id.to_string());
            (target.proxy.clone(), target.profile.clone())
        } else {
            let profile = normalize_browser_profile(input.browser);
            let proxy = normalize_proxy_config(input.proxy);
            if let Some(win) = self
                .data
                .windows
                .iter_mut()
                .find(|w| w.account_id.as_deref() == Some(id))
            {
                if win.proxy != proxy {
                    win.last_check = None;
                }
                win.proxy = proxy.clone();
                win.profile = profile.clone();
            } else {
                let win_id = unique_account_window_id(&self.data.windows, id);
                let code = next_env_code(&self.data.windows);
                self.data.windows.push(BrowserWindow {
                    id: win_id,
                    code,
                    group: DEFAULT_WINDOW_GROUP.into(),
                    account_id: Some(id.to_string()),
                    profile_key: id.to_string(),
                    proxy: proxy.clone(),
                    profile: profile.clone(),
                    last_check: None,
                    created_at,
                    last_launched_at: None,
                });
            }
            (proxy, profile)
        };

        let auth_target_changed = runtime_auth_changed(prev_rt.as_ref(), next_rt.as_ref());

        {
            let account = &mut self.data.accounts[idx];
            account.name = input.name.trim().to_string();
            account.proxy = Some(proxy);
            account.browser = Some(profile);
            account.runtime = next_rt;
            if auth_target_changed {
                account.identity = None;
                account.status = AccountStatus::Empty;
            }
        }

        let updated = self.data.accounts[idx].clone();
        self.save()?;
        Ok(updated)
    }

    pub fn create_window(&mut self, input: BrowserWindowInput) -> Result<(BrowserWindow, AppSnapshot), String> {
        self.validate_window(&input, None)?;
        let id = unique_window_id(&self.data.windows);
        let code = next_env_code(&self.data.windows);
        let group = normalize_group(&input.group);
        let account_id = normalize_account_id(input.account_id);
        let profile = normalize_browser_profile(input.profile);
        let proxy = normalize_proxy_config(input.proxy);

        let window = BrowserWindow {
            id: id.clone(),
            code,
            group,
            account_id: account_id.clone(),
            profile_key: id,
            proxy: proxy.clone(),
            profile: profile.clone(),
            last_check: None,
            created_at: now_ms(),
            last_launched_at: None,
        };
        self.data.windows.push(window.clone());

        if let Some(aid) = account_id.as_deref() {
            if let Some(acc) = self.data.accounts.iter_mut().find(|a| a.id == aid) {
                acc.browser = Some(profile);
                acc.proxy = Some(proxy);
            }
        }

        self.save()?;
        Ok((window, self.snapshot()))
    }

    pub fn update_window(&mut self, id: &str, input: BrowserWindowInput) -> Result<AppSnapshot, String> {
        self.validate_window(&input, Some(id))?;
        let idx = self
            .data
            .windows
            .iter()
            .position(|w| w.id == id)
            .ok_or_else(|| "浏览器窗口不存在".to_string())?;

        let old_account_id = self.data.windows[idx].account_id.clone();
        let new_account_id = normalize_account_id(input.account_id);
        let group = normalize_group(&input.group);
        let profile = normalize_browser_profile(input.profile);
        let proxy = normalize_proxy_config(input.proxy);

        {
            let win = &mut self.data.windows[idx];
            if win.proxy != proxy {
                win.last_check = None;
            }
            win.group = group;
            win.account_id = new_account_id.clone();
            win.proxy = proxy.clone();
            win.profile = profile.clone();
        }

        if old_account_id != new_account_id {
            if let Some(old_aid) = old_account_id.as_deref() {
                if let Some(acc) = self.data.accounts.iter_mut().find(|a| a.id == old_aid) {
                    acc.browser = None;
                }
            }
        }
        if let Some(new_aid) = new_account_id.as_deref() {
            if let Some(acc) = self.data.accounts.iter_mut().find(|a| a.id == new_aid) {
                acc.browser = Some(profile);
                acc.proxy = Some(proxy);
            }
        }

        self.save()?;
        Ok(self.snapshot())
    }

    pub fn delete_window(&mut self, id: &str) -> Result<(BrowserWindow, AppSnapshot), String> {
        let pos = self
            .data
            .windows
            .iter()
            .position(|w| w.id == id)
            .ok_or_else(|| "浏览器窗口不存在".to_string())?;
        let removed = self.data.windows.remove(pos);
        if let Some(aid) = removed.account_id.as_deref() {
            if let Some(acc) = self.data.accounts.iter_mut().find(|a| a.id == aid) {
                acc.browser = None;
            }
        }
        self.save()?;
        Ok((removed, self.snapshot()))
    }

    /// Persists a window exit check only when the window's proxy configuration still matches
    /// the config that was tested, preventing stale in-flight checks from overwriting newer configs.
    pub fn record_window_check_if_matching(
        &mut self,
        id: &str,
        expected_proxy: &ProxyConfig,
        check: WindowExitCheck,
    ) -> Result<bool, String> {
        let Some(idx) = self.data.windows.iter().position(|w| w.id == id) else {
            return Ok(false);
        };
        if &self.data.windows[idx].proxy != expected_proxy {
            return Ok(false);
        }
        self.data.windows[idx].last_check = Some(check);
        self.save()?;
        Ok(true)
    }

    #[allow(dead_code)]
    pub fn record_window_check(&mut self, id: &str, check: WindowExitCheck) -> Result<BrowserWindow, String> {
        let idx = self
            .data
            .windows
            .iter()
            .position(|w| w.id == id)
            .ok_or_else(|| "浏览器窗口不存在".to_string())?;
        self.data.windows[idx].last_check = Some(check);
        let updated = self.data.windows[idx].clone();
        self.save()?;
        Ok(updated)
    }

    pub fn mark_window_launched(&mut self, id: &str) -> Result<BrowserWindow, String> {
        let idx = self
            .data
            .windows
            .iter()
            .position(|w| w.id == id)
            .ok_or_else(|| "浏览器窗口不存在".to_string())?;
        self.data.windows[idx].last_launched_at = Some(now_ms());
        let updated = self.data.windows[idx].clone();
        self.save()?;
        Ok(updated)
    }

    /// Ensures the account has a concrete `ProviderRuntime` ready for CLI launch.
    pub fn ensure_runtime(&mut self, id: &str, home: &Path, data_dir: &Path) -> Result<ProviderRuntime, String> {
        let account = self.data.accounts.iter_mut().find(|a| a.id == id).ok_or("账号不存在")?;
        let mut changed = false;
        let is_t3 = account.source == AccountSource::T3Code;
        let mut rt = match account.runtime.clone() {
            Some(existing) => existing,
            None => {
                changed = true;
                if id == DEFAULT_ACCOUNT_ID {
                    ProviderRuntime {
                        config_dir: runtime::clean_path_string(&home.join(".claude")),
                        external_config: true,
                        config_bind_mode: Some(ConfigBindMode::AutoHostDefault),
                        ..ProviderRuntime::default()
                    }
                } else {
                    ProviderRuntime {
                        config_dir: runtime::clean_path_string(&runtime::default_instance_dir(data_dir, id)),
                        config_bind_mode: Some(ConfigBindMode::ExplicitPath),
                        ..ProviderRuntime::default()
                    }
                }
            }
        };

        if rt.config_dir.trim().is_empty() {
            if rt.config_bind_mode == Some(ConfigBindMode::UnverifiedExternal)
                || (is_t3 && rt.t3_instance_id.as_deref() != Some("claudeAgent"))
            {
                if rt.config_bind_mode != Some(ConfigBindMode::UnverifiedExternal) {
                    rt.config_bind_mode = Some(ConfigBindMode::UnverifiedExternal);
                    changed = true;
                }
            } else if rt.config_bind_mode == Some(ConfigBindMode::DefaultUnset)
                || (is_t3 && rt.t3_instance_id.as_deref() == Some("claudeAgent"))
            {
                changed = true;
                rt.config_dir = runtime::clean_path_string(&home.join(".claude"));
                rt.config_bind_mode = Some(ConfigBindMode::DefaultUnset);
            } else if id == DEFAULT_ACCOUNT_ID {
                changed = true;
                rt.config_dir = runtime::clean_path_string(&home.join(".claude"));
                rt.config_bind_mode = Some(ConfigBindMode::AutoHostDefault);
            } else if rt.external_config {
                if rt.config_bind_mode != Some(ConfigBindMode::UnverifiedExternal) {
                    rt.config_bind_mode = Some(ConfigBindMode::UnverifiedExternal);
                    changed = true;
                }
            } else {
                changed = true;
                rt.config_dir = runtime::clean_path_string(&runtime::default_instance_dir(data_dir, id));
                rt.config_bind_mode = Some(ConfigBindMode::ExplicitPath);
            }
        } else if rt.config_bind_mode.is_none() {
            changed = true;
            rt.config_bind_mode = Some(if id == DEFAULT_ACCOUNT_ID && runtime::is_host_default_claude_dir(&rt.config_dir, Some(home)) {
                ConfigBindMode::AutoHostDefault
            } else {
                ConfigBindMode::ExplicitPath
            });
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
            let explicit_dir = inst
                .config_dir
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(runtime::clean_path_str);

            let (config_dir, config_bind_mode) = if inst.has_external_auth {
                (explicit_dir.unwrap_or_default(), ConfigBindMode::UnverifiedExternal)
            } else {
                match explicit_dir {
                    Some(dir) => (dir, ConfigBindMode::ExplicitPath),
                    None if inst.instance_id == "claudeAgent" => (
                        home.map(|h| runtime::clean_path_string(&h.join(".claude")))
                            .unwrap_or_default(),
                        ConfigBindMode::DefaultUnset,
                    ),
                    None => (String::new(), ConfigBindMode::UnverifiedExternal),
                }
            };

            let account = Account {
                id: new_id(),
                name: inst.display_name.clone(),
                source: AccountSource::T3Code,
                identity: None,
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
                    inject_browser_env: true,
                    extra_env: BTreeMap::new(),
                    workspace_mode: WorkspaceLinkMode::SharedAssets,
                    external_config: true,
                    config_bind_mode: Some(config_bind_mode),
                }),
                status: AccountStatus::Empty,
                created_at: now_ms(),
                login_requested_at: 0,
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

    pub fn delete_account(&mut self, id: &str) -> Result<(Account, AppSnapshot), String> {
        if id == DEFAULT_ACCOUNT_ID {
            return Err("默认账号不能删除".into());
        }
        let pos = self
            .data
            .accounts
            .iter()
            .position(|a| a.id == id)
            .ok_or_else(|| "账号不存在".to_string())?;
        if self.data.accounts.len() <= 1 {
            return Err("至少需要保留一个账号".into());
        }

        let removed = self.data.accounts.remove(pos);

        for win in &mut self.data.windows {
            if win.account_id.as_deref() == Some(id) {
                win.account_id = None;
            }
        }

        if self.data.current_account_id == id {
            let fallback = self
                .data
                .accounts
                .iter()
                .find(|a| a.id == DEFAULT_ACCOUNT_ID)
                .or_else(|| self.data.accounts.first())
                .map(|a| a.id.clone())
                .unwrap_or_else(|| DEFAULT_ACCOUNT_ID.to_string());
            self.data.current_account_id = fallback;
        }

        self.save()?;
        Ok((removed, self.snapshot()))
    }

    pub fn mark_login_requested(&mut self, id: &str) -> Result<Account, String> {
        let account = self.data.accounts.iter_mut().find(|a| a.id == id).ok_or("账号不存在")?;
        account.login_requested_at = now_ms().max(account.login_requested_at + 1);
        if account.status != AccountStatus::Active {
            account.status = AccountStatus::PendingLogin;
        }
        let updated = account.clone();
        self.save()?;
        Ok(updated)
    }

    pub fn capture_probe_stamps(&self) -> Vec<(Account, AccountProbeStamp)> {
        self.data
            .accounts
            .iter()
            .map(|a| (a.clone(), AccountProbeStamp::from_account(a)))
            .collect()
    }

    pub fn capture_one_probe_stamp(&self, id: &str) -> Result<(Account, AccountProbeStamp), String> {
        let account = self.account(id)?;
        Ok((account.clone(), AccountProbeStamp::from_account(account)))
    }

    /// Applies Claude CLI authentication probe results when the account's probe stamp still matches,
    /// rolling back in-memory changes if persisting `state.json` fails.
    pub fn apply_identity_probes(
        &mut self,
        results: &[(AccountProbeStamp, AccountAuthProbe)],
    ) -> Result<bool, String> {
        let prev_accounts = self.data.accounts.clone();
        let mut changed = false;

        for (stamp, probe) in results {
            let Some(account) = self.data.accounts.iter_mut().find(|a| a.id == stamp.account_id) else {
                continue;
            };
            if !stamp.matches(account) {
                continue;
            }
            match probe {
                AccountAuthProbe::LoggedIn { identity } => {
                    if account.identity.as_ref() != Some(identity) || account.status != AccountStatus::Active {
                        account.identity = Some(identity.clone());
                        account.status = AccountStatus::Active;
                        changed = true;
                    }
                }
                AccountAuthProbe::NotLoggedIn => {
                    if account.identity.is_some() || account.status == AccountStatus::Active {
                        account.identity = None;
                        account.status = AccountStatus::Empty;
                        changed = true;
                    }
                }
                AccountAuthProbe::Unavailable { .. } => {}
            }
        }

        if changed {
            if let Err(err) = self.save() {
                self.data.accounts = prev_accounts;
                return Err(err);
            }
        }
        Ok(changed)
    }

    fn validate(&self, input: &AccountInput, editing: Option<&str>) -> Result<(), String> {
        if input.name.trim().is_empty() {
            return Err("请填写账号名称".into());
        }
        if let Some(rt) = &input.runtime {
            for key in rt.extra_env.keys() {
                if !runtime::is_valid_env_key(key) {
                    return Err(format!("环境变量名“{key}”无效"));
                }
            }
        }
        if let Some(win_id) = input
            .existing_window_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            let win = self.window(win_id)?;
            if let Some(owner_id) = win.account_id.as_deref() {
                if Some(owner_id) != editing {
                    let owner_name = self
                        .data
                        .accounts
                        .iter()
                        .find(|a| a.id == owner_id)
                        .map(|a| a.name.as_str())
                        .unwrap_or(owner_id);
                    return Err(format!(
                        "浏览器窗口“{}”已关联账号“{}”，请先解除关联或选择其他窗口",
                        win.profile.name, owner_name
                    ));
                }
            }
            return Ok(());
        }
        let window = input.browser.name.trim();
        if window.is_empty() {
            return Err("请填写浏览器名称".into());
        }
        if window.chars().count() > 40 {
            return Err("浏览器名称不能超过 40 个字符".into());
        }
        let window_taken = self.data.accounts.iter().any(|a| {
            Some(a.id.as_str()) != editing && a.browser.as_ref().is_some_and(|b| b.name.trim() == window)
        }) || self.data.windows.iter().any(|w| {
            w.account_id.as_deref() != editing && w.profile.name.trim() == window
        });
        if window_taken {
            return Err(format!("浏览器窗口“{window}”已被其他账号或环境使用"));
        }
        validate_startup_urls(&input.browser.startup_urls)?;
        self.validate_proxy_config(&input.proxy)
    }

    fn validate_window(&self, input: &BrowserWindowInput, editing_window_id: Option<&str>) -> Result<(), String> {
        let name = input.profile.name.trim();
        if name.is_empty() {
            return Err("请填写浏览器名称".into());
        }
        if name.chars().count() > 40 {
            return Err("浏览器名称不能超过 40 个字符".into());
        }
        if self
            .data
            .windows
            .iter()
            .any(|w| Some(w.id.as_str()) != editing_window_id && w.profile.name.trim() == name)
        {
            return Err(format!("浏览器窗口“{name}”已存在"));
        }

        let group = input.group.trim();
        if !group.is_empty() {
            if group.chars().count() > 24 {
                return Err("环境分组名称不能超过 24 个字符".into());
            }
            if group
                .chars()
                .any(|c| c.is_control() || matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|'))
            {
                return Err("环境分组不能包含 / \\ : * ? \" < > | 等特殊字符".into());
            }
        }

        validate_startup_urls(&input.profile.startup_urls)?;
        self.validate_proxy_config(&input.proxy)?;

        if let Some(aid) = normalize_account_id(input.account_id.clone()) {
            let account = self.account(&aid)?;
            if let Some(taken_by) = self.data.windows.iter().find(|w| {
                Some(w.id.as_str()) != editing_window_id && w.account_id.as_deref() == Some(aid.as_str())
            }) {
                return Err(format!(
                    "账号“{}”已关联窗口“{}”，请先解除关联或直接编辑该窗口",
                    account.name, taken_by.profile.name
                ));
            }
        }

        Ok(())
    }

    fn validate_proxy_config(&self, proxy: &ProxyConfig) -> Result<(), String> {
        match proxy.mode {
            ProxyMode::System => Ok(()),
            ProxyMode::Custom => match &proxy.custom {
                Some(c) if !c.host.trim().is_empty() && c.port.is_some_and(|p| p > 0) => {
                    if c.protocol == ProxyProtocol::Ss {
                        ss_bridge::validate_ss_fields(
                            &c.host,
                            c.port,
                            &c.cipher,
                            &c.password,
                            c.ip_version == IpVersion::Ipv4,
                        )?;
                        return Ok(());
                    }
                    let refresh = c.refresh_url.trim();
                    if !refresh.is_empty()
                        && !(refresh.starts_with("http://") || refresh.starts_with("https://"))
                    {
                        return Err("刷新 URL 需以 http:// 或 https:// 开头".into());
                    }
                    Ok(())
                }
                _ => Err("请填写代理主机与端口".into()),
            },
            ProxyMode::Pool => match &proxy.pool_proxy_id {
                Some(pid) => {
                    let pool_entry = self
                        .data
                        .proxies
                        .iter()
                        .find(|p| &p.id == pid)
                        .ok_or_else(|| "所选代理不在代理池中".to_string())?;
                    if pool_entry.protocol == ProxyProtocol::Ss {
                        ss_bridge::validate_ss_fields(
                            &pool_entry.host,
                            Some(pool_entry.port),
                            &pool_entry.cipher,
                            &pool_entry.password,
                            !pool_entry.host.contains(':'),
                        )?;
                    }
                    Ok(())
                }
                None => Err("所选代理不在代理池中".into()),
            },
        }
    }
}

fn normalize_proxy_config(mut proxy: ProxyConfig) -> ProxyConfig {
    if let Some(c) = proxy.custom.as_mut() {
        c.host = c.host.trim().to_string();
        if c.protocol == ProxyProtocol::Ss {
            c.cipher = c.cipher.trim().to_ascii_lowercase();
            c.username.clear();
            c.refresh_url.clear();
        } else {
            c.cipher.clear();
            c.username = c.username.trim().to_string();
            c.refresh_url = c.refresh_url.trim().to_string();
        }
    }
    proxy
}

fn system_proxy() -> ProxyConfig {
    ProxyConfig {
        mode: ProxyMode::System,
        custom: None,
        pool_proxy_id: None,
    }
}

fn validate_startup_urls(urls: &[String]) -> Result<(), String> {
    let valid_urls: Vec<&str> = urls.iter().map(|u| u.trim()).filter(|u| !u.is_empty()).collect();
    if valid_urls.is_empty()
        || valid_urls
            .iter()
            .any(|u| !(u.starts_with("http://") || u.starts_with("https://")))
    {
        return Err("启动网页需以 http:// 或 https:// 开头".into());
    }
    Ok(())
}

fn normalize_group(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        DEFAULT_WINDOW_GROUP.into()
    } else {
        trimmed.to_string()
    }
}

fn normalize_account_id(raw: Option<String>) -> Option<String> {
    raw.and_then(|s| {
        let trimmed = s.trim().to_string();
        if trimmed.is_empty() { None } else { Some(trimmed) }
    })
}

fn normalize_browser_profile(mut profile: BrowserProfile) -> BrowserProfile {
    profile.name = profile.name.trim().to_string();
    profile.user_agent = profile.user_agent.trim().to_string();
    profile.startup_urls = profile
        .startup_urls
        .into_iter()
        .map(|u| u.trim().to_string())
        .filter(|u| !u.is_empty())
        .collect();
    profile
}

fn next_env_code(windows: &[BrowserWindow]) -> String {
    let max_n = windows
        .iter()
        .filter_map(|w| w.code.strip_prefix("ENV-").and_then(|n| n.parse::<u32>().ok()))
        .max()
        .unwrap_or(0);
    format!("ENV-{:02}", max_n + 1)
}

fn unique_account_window_id(windows: &[BrowserWindow], account_id: &str) -> String {
    let preferred = format!("win-{account_id}");
    if !windows.iter().any(|w| w.id == preferred) {
        preferred
    } else {
        unique_window_id(windows)
    }
}

fn unique_window_id(windows: &[BrowserWindow]) -> String {
    loop {
        let candidate = new_window_id();
        if !windows.iter().any(|w| w.id == candidate) {
            return candidate;
        }
    }
}

fn new_window_id() -> String {
    static WIN_COUNTER: AtomicU32 = AtomicU32::new(0);
    format!("win-{:x}{:03x}", now_ms(), WIN_COUNTER.fetch_add(1, Ordering::Relaxed) & 0xfff)
}

fn runtime_auth_changed(prev: Option<&ProviderRuntime>, next: Option<&ProviderRuntime>) -> bool {
    let extract = |rt: Option<&ProviderRuntime>| {
        let Some(r) = rt else {
            return (None, String::new(), String::new(), false, None, BTreeMap::new());
        };
        let auth_env: BTreeMap<String, String> = r
            .extra_env
            .iter()
            .filter(|(k, _)| is_auth_env_key(k))
            .map(|(k, v)| (k.trim().to_ascii_uppercase(), v.clone()))
            .collect();
        (
            r.t3_instance_id.clone(),
            runtime::clean_path_str(r.config_dir.trim()),
            runtime::clean_path_str(r.binary_path.trim()),
            r.external_config,
            r.config_bind_mode,
            auth_env,
        )
    };
    extract(prev) != extract(next)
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
        if rt.config_bind_mode.is_none() {
            rt.config_bind_mode = p.config_bind_mode;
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

    let prev_dir = prev
        .map(|p| runtime::clean_path_str(p.config_dir.trim()))
        .unwrap_or_default();
    let prev_bind_mode = prev.and_then(|p| p.config_bind_mode);
    let added_auth_env = rt.extra_env.iter().any(|(k, v)| {
        !v.trim().is_empty()
            && is_auth_env_key(k)
            && prev.is_none_or(|p| {
                !p.extra_env
                    .iter()
                    .any(|(pk, pv)| pk.eq_ignore_ascii_case(k.trim()) && pv == v)
            })
    });

    if prev_bind_mode == Some(ConfigBindMode::UnverifiedExternal) {
        if !rt.config_dir.is_empty() && (prev_dir != rt.config_dir || added_auth_env) {
            rt.config_bind_mode = Some(ConfigBindMode::ExplicitPath);
        } else {
            rt.config_bind_mode = Some(ConfigBindMode::UnverifiedExternal);
        }
    } else if !rt.config_dir.is_empty() {
        if id != DEFAULT_ACCOUNT_ID {
            if is_t3
                || rt.config_bind_mode.is_none()
                || (!prev_dir.is_empty() && prev_dir != rt.config_dir)
                || prev_dir.is_empty()
            {
                rt.config_bind_mode = Some(ConfigBindMode::ExplicitPath);
            }
        } else if prev_dir != rt.config_dir && !prev_dir.is_empty() {
            rt.config_bind_mode = Some(ConfigBindMode::ExplicitPath);
        } else if rt.config_bind_mode.is_none() {
            rt.config_bind_mode = Some(ConfigBindMode::AutoHostDefault);
        }
    } else if is_t3 {
        rt.config_bind_mode = Some(if rt.t3_instance_id.as_deref() == Some("claudeAgent") {
            ConfigBindMode::DefaultUnset
        } else {
            ConfigBindMode::UnverifiedExternal
        });
    } else if id == DEFAULT_ACCOUNT_ID {
        rt.config_bind_mode = Some(ConfigBindMode::AutoHostDefault);
    }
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
    use crate::model::{
        BrowserEngine, BrowserOs, BrowserProfile, CustomProxy, GeoPrompt, Identity, IpChecker, MatchMode,
    };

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
                disable_ipv6: true,
            },
            runtime: None,
            existing_window_id: None,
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
            has_external_auth: false,
        }];

        let snap1 = store.import_t3_instances(&discovered, Some(&home)).unwrap();
        assert_eq!(snap1.accounts.len(), 2);
        let imported = snap1.accounts.iter().find(|a| a.name == "Work Claude").unwrap();
        assert_eq!(imported.source, AccountSource::T3Code);
        assert_eq!(imported.status, AccountStatus::Empty);
        assert!(imported.identity.is_none());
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

    #[test]
    fn migrates_legacy_account_browser_preserving_profile_key() {
        let dir = temp_dir("migrate-windows");
        fs::write(
            dir.join(STATE_FILE),
            r#"{
              "accounts": [{
                "id": "acc-legacy-1",
                "name": "旧版账号",
                "identity": null,
                "proxy": { "mode": "system", "custom": null, "poolProxyId": null },
                "browser": {
                  "name": "20261028-01",
                  "os": "macos",
                  "osVersion": "host",
                  "engine": "chrome",
                  "engineVersion": "installed",
                  "userAgent": "",
                  "startupUrls": ["https://claude.ai/"],
                  "language": "ip",
                  "uiLanguage": "ip",
                  "timezone": "ip",
                  "geoPrompt": "block",
                  "geolocation": "ip",
                  "sound": true
                },
                "status": "active",
                "createdAt": 123
              }],
              "currentAccountId": "acc-legacy-1",
              "proxies": []
            }"#,
        )
        .unwrap();

        let store = Store::load(&dir);
        let snap = store.snapshot();
        assert_eq!(snap.windows.len(), 1);
        let win = &snap.windows[0];
        assert_eq!(win.code, "ENV-01");
        assert_eq!(win.group, DEFAULT_WINDOW_GROUP);
        assert_eq!(win.account_id.as_deref(), Some("acc-legacy-1"));
        assert_eq!(win.profile_key, "acc-legacy-1");
        assert_eq!(win.profile.name, "20261028-01");

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn window_crud_validates_groups_accounts_and_syncs_bidirectionally() {
        use crate::model::{CustomProxy, IpChecker, IpVersion, ProxyProtocol};

        let dir = temp_dir("window-crud");
        let mut store = Store::load(&dir);

        // Create account -> creates linked window
        let acc = store.create_account(sample_input("主账号", "win-main"), &dir).unwrap();
        assert_eq!(store.snapshot().windows.len(), 1);
        let linked = store.window_for_account(&acc.id).unwrap().clone();
        assert_eq!(linked.profile_key, acc.id);
        assert_eq!(linked.code, "ENV-01");

        // Invalid group rejected
        let bad_group = BrowserWindowInput {
            group: "bad/group".into(),
            account_id: None,
            proxy: system_proxy(),
            profile: sample_input("x", "win-free").browser,
        };
        assert!(store.create_window(bad_group).is_err());

        // Account already bound rejected
        let conflict = BrowserWindowInput {
            group: "办公".into(),
            account_id: Some(acc.id.clone()),
            proxy: system_proxy(),
            profile: sample_input("x", "win-free").browser,
        };
        assert!(store.create_window(conflict).is_err());

        // Create standalone window
        let (created, _) = store
            .create_window(BrowserWindowInput {
                group: "  临时测试 ".into(),
                account_id: None,
                proxy: system_proxy(),
                profile: sample_input("x", "win-standalone").browser,
            })
            .unwrap();
        assert_eq!(created.group, "临时测试");
        assert_eq!(created.code, "ENV-02");
        assert_eq!(created.profile_key, created.id);

        // Record check then change proxy -> last_check cleared
        store
            .record_window_check(
                &created.id,
                WindowExitCheck {
                    ok: true,
                    exit_ip: Some("192.0.2.1".into()),
                    exit_ipv6: None,
                    ipv6_checked: true,
                    country: Some("US".into()),
                    region: None,
                    city: None,
                    timezone: Some("America/Los_Angeles".into()),
                    latency_ms: Some(120),
                    message: "ok".into(),
                    checked_at: 1000,
                },
            )
            .unwrap();
        assert!(store.window(&created.id).unwrap().last_check.is_some());

        // Unbind acc from linked window and bind to created with custom proxy
        store
            .update_window(
                &linked.id,
                BrowserWindowInput {
                    group: String::new(),
                    account_id: None,
                    proxy: linked.proxy.clone(),
                    profile: linked.profile.clone(),
                },
            )
            .unwrap();
        assert!(store.account(&acc.id).unwrap().browser.is_none());

        let custom_proxy = ProxyConfig {
            mode: ProxyMode::Custom,
            custom: Some(CustomProxy {
                protocol: ProxyProtocol::Socks5,
                host: "127.0.0.1".into(),
                port: Some(1080),
                username: String::new(),
                password: String::new(),
                cipher: String::new(),
                ip_version: IpVersion::Ipv4,
                refresh_url: String::new(),
                checker: IpChecker::Ipinfo,
            }),
            pool_proxy_id: None,
        };
        store
            .update_window(
                &created.id,
                BrowserWindowInput {
                    group: "工作".into(),
                    account_id: Some(acc.id.clone()),
                    proxy: custom_proxy,
                    profile: created.profile.clone(),
                },
            )
            .unwrap();
        assert!(store.window(&created.id).unwrap().last_check.is_none());
        assert_eq!(
            store.account(&acc.id).unwrap().browser.as_ref().map(|b| b.name.as_str()),
            Some("win-standalone")
        );

        // Delete window clears account.browser but preserves account
        let (removed, snap) = store.delete_window(&created.id).unwrap();
        assert_eq!(removed.id, created.id);
        assert_eq!(snap.windows.len(), 1);
        assert!(store.account(&acc.id).unwrap().browser.is_none());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn ss_proxy_validation_normalization_and_stale_check_guard() {
        use crate::model::{CustomProxy, IpChecker, IpVersion, ProxyProtocol, WindowExitCheck};

        let dir = temp_dir("ss-store");
        let mut store = Store::load(&dir);

        // Reject unsupported cipher
        let bad_ss = ProxyConfig {
            mode: ProxyMode::Custom,
            custom: Some(CustomProxy {
                protocol: ProxyProtocol::Ss,
                host: "ss.example.com".into(),
                port: Some(8388),
                username: "ignored".into(),
                password: "secret".into(),
                cipher: "rc4-md5".into(),
                ip_version: IpVersion::Ipv4,
                refresh_url: "https://refresh.example.com".into(),
                checker: IpChecker::Ipinfo,
            }),
            pool_proxy_id: None,
        };
        assert!(store
            .create_window(BrowserWindowInput {
                group: "SS".into(),
                account_id: None,
                proxy: bad_ss,
                profile: sample_input("a", "win-bad-ss").browser,
            })
            .is_err());

        // Valid SS normalizes cipher lowercase and clears username/refresh_url
        let good_ss = ProxyConfig {
            mode: ProxyMode::Custom,
            custom: Some(CustomProxy {
                protocol: ProxyProtocol::Ss,
                host: " ss.example.com ".into(),
                port: Some(8388),
                username: "leftover-user".into(),
                password: "secret-password".into(),
                cipher: " AES-256-GCM ".into(),
                ip_version: IpVersion::Ipv4,
                refresh_url: "https://leftover.example.com".into(),
                checker: IpChecker::Ipinfo,
            }),
            pool_proxy_id: None,
        };
        let (win, _) = store
            .create_window(BrowserWindowInput {
                group: "SS".into(),
                account_id: None,
                proxy: good_ss,
                profile: sample_input("a", "win-good-ss").browser,
            })
            .unwrap();
        let saved_custom = win.proxy.custom.as_ref().unwrap();
        assert_eq!(saved_custom.host, "ss.example.com");
        assert_eq!(saved_custom.cipher, "aes-256-gcm");
        assert!(saved_custom.username.is_empty());
        assert!(saved_custom.refresh_url.is_empty());

        // Stale exit check for an older proxy does NOT overwrite a newer config
        let check = WindowExitCheck {
            ok: true,
            exit_ip: Some("198.51.100.1".into()),
            exit_ipv6: None,
            ipv6_checked: true,
            country: Some("JP".into()),
            region: None,
            city: None,
            timezone: Some("Asia/Tokyo".into()),
            latency_ms: Some(80),
            message: "出口 IP 198.51.100.1 · JP".into(),
            checked_at: 1000,
        };
        assert!(!store
            .record_window_check_if_matching(&win.id, &system_proxy(), check.clone())
            .unwrap());
        assert!(store.window(&win.id).unwrap().last_check.is_none());

        assert!(store
            .record_window_check_if_matching(&win.id, &win.proxy, check)
            .unwrap());
        assert_eq!(
            store.window(&win.id).unwrap().last_check.as_ref().and_then(|c| c.exit_ip.as_deref()),
            Some("198.51.100.1")
        );

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn load_with_seed_imports_on_fresh_state_and_does_not_resurrect_after_delete() {
        let dir = temp_dir("seed-test");
        let seed_file = dir.join("default-seed.json");
        let seed_json = r#"{
          "windows": [
            {
              "group": "my-default-group",
              "accountId": null,
              "proxy": {
                "mode": "custom",
                "custom": {
                  "protocol": "ss",
                  "host": "ss.example.com",
                  "port": 8388,
                  "username": "",
                  "password": "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=",
                  "cipher": "2022-blake3-aes-256-gcm",
                  "ipVersion": "ipv4",
                  "refreshUrl": "",
                  "checker": "ip2location"
                },
                "poolProxyId": null
              },
              "profile": {
                "name": "my-default-win",
                "os": "macos",
                "osVersion": "host",
                "engine": "chrome",
                "engineVersion": "installed",
                "userAgent": "Mozilla/5.0",
                "startupUrls": ["https://google.com/"],
                "language": "ip",
                "uiLanguage": "ip",
                "timezone": "ip",
                "geoPrompt": "block",
                "geolocation": "ip",
                "sound": true
              }
            }
          ]
        }"#;
        fs::write(&seed_file, seed_json).unwrap();

        // 1. Fresh state (no state.json) -> imports seeded window and saves state.json
        let data_dir = dir.join("app-data");
        fs::create_dir_all(&data_dir).unwrap();
        let mut store = Store::load_with_seed(&data_dir, Some(&seed_file));
        assert_eq!(store.snapshot().windows.len(), 1);
        let win = &store.snapshot().windows[0];
        assert_eq!(win.profile.name, "my-default-win");
        assert_eq!(win.group, "my-default-group");
        assert_eq!(win.profile.startup_urls, vec!["https://google.com/"]);
        assert!(data_dir.join("state.json").exists());

        // 2. Subsequent reload with existing state.json does not duplicate
        let reloaded = Store::load_with_seed(&data_dir, Some(&seed_file));
        assert_eq!(reloaded.snapshot().windows.len(), 1);

        // 3. Deliberately deleting the window persists empty list; reload must NOT resurrect it
        let win_id = store.snapshot().windows[0].id.clone();
        store.delete_window(&win_id).unwrap();
        assert!(store.snapshot().windows.is_empty());
        let after_del_reload = Store::load_with_seed(&data_dir, Some(&seed_file));
        assert!(after_del_reload.snapshot().windows.is_empty());

        // 4. Clearing state.json restores the seeded default window automatically
        fs::remove_file(data_dir.join("state.json")).unwrap();
        let restored = Store::load_with_seed(&data_dir, Some(&seed_file));
        assert_eq!(restored.snapshot().windows.len(), 1);
        assert_eq!(restored.snapshot().windows[0].profile.name, "my-default-win");

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn account_can_bind_existing_window_preserving_profile_and_rejecting_conflict() {
        let dir = temp_dir("bind-existing-win");
        let mut store = Store::load_with_seed(&dir, None);

        // 1. Create a standalone window with a recorded exit check
        let win_input = BrowserWindowInput {
            group: "常用分组".into(),
            account_id: None,
            proxy: ProxyConfig {
                mode: ProxyMode::Custom,
                custom: Some(CustomProxy {
                    protocol: ProxyProtocol::Socks5,
                    host: "198.51.100.8".into(),
                    port: Some(1080),
                    username: String::new(),
                    password: String::new(),
                    cipher: String::new(),
                    ip_version: IpVersion::Ipv4,
                    refresh_url: String::new(),
                    checker: IpChecker::Ipinfo,
                }),
                pool_proxy_id: None,
            },
            profile: sample_input("占位", "已建好窗口").browser,
        };
        let (standalone, _) = store.create_window(win_input).unwrap();
        let orig_profile_key = standalone.profile_key.clone();
        store
            .record_window_check(
                &standalone.id,
                WindowExitCheck {
                    ok: true,
                    exit_ip: Some("198.51.100.8".into()),
                    exit_ipv6: None,
                    ipv6_checked: true,
                    country: Some("US".into()),
                    region: Some("Hawaii".into()),
                    city: Some("Honolulu".into()),
                    timezone: Some("Pacific/Honolulu".into()),
                    latency_ms: Some(42),
                    message: "ok".into(),
                    checked_at: 999,
                },
            )
            .unwrap();

        // 2. Bind this existing window to default account via update_account
        let mut bind_default = sample_input("默认账号", "占位名");
        bind_default.existing_window_id = Some(standalone.id.clone());
        let updated = store.update_account("default", bind_default, &dir).unwrap();

        // Window count stays 1, profile_key & last_check & group are preserved, account inherits window proxy/profile
        assert_eq!(store.snapshot().windows.len(), 1);
        let bound = store.window(&standalone.id).unwrap();
        assert_eq!(bound.account_id.as_deref(), Some("default"));
        assert_eq!(bound.profile_key, orig_profile_key);
        assert_eq!(bound.group, "常用分组");
        assert_eq!(bound.last_check.as_ref().and_then(|c| c.exit_ip.as_deref()), Some("198.51.100.8"));
        assert_eq!(updated.browser.as_ref().map(|b| b.name.as_str()), Some("已建好窗口"));
        assert_eq!(
            updated.proxy.as_ref().and_then(|p| p.custom.as_ref()).map(|c| c.host.as_str()),
            Some("198.51.100.8")
        );

        // 3. Another account attempting to bind the already-occupied window must be rejected
        let mut conflict_input = sample_input("第二个账号", "占位名2");
        conflict_input.existing_window_id = Some(standalone.id.clone());
        let conflict = store.create_account(conflict_input, &dir);
        assert!(conflict.is_err());
        assert!(conflict.unwrap_err().contains("已关联账号"));

        // 4. Create a second standalone window and bind it directly on create_account
        let (second_win, _) = store
            .create_window(BrowserWindowInput {
                group: "工作组".into(),
                account_id: None,
                proxy: system_proxy(),
                profile: sample_input("占位", "空闲窗口2").browser,
            })
            .unwrap();
        let mut create_bound = sample_input("第二个账号", "ignored");
        create_bound.existing_window_id = Some(second_win.id.clone());
        let created = store.create_account(create_bound, &dir).unwrap();
        assert_eq!(store.snapshot().windows.len(), 2);
        assert_eq!(
            store.window(&second_win.id).unwrap().account_id.as_deref(),
            Some(created.id.as_str())
        );
        assert_eq!(created.browser.as_ref().map(|b| b.name.as_str()), Some("空闲窗口2"));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn delete_account_unbinds_window_switches_active_and_protects_default() {
        let dir = temp_dir("delete-account");
        let mut store = Store::load(&dir);

        // Built-in default account cannot be deleted.
        let err = store.delete_account(DEFAULT_ACCOUNT_ID).unwrap_err();
        assert!(err.contains("默认账号不能删除"));

        // Create an account with its own window, switch to it, then delete it.
        let created = store.create_account(sample_input("工作账号", "工作窗口"), &dir).unwrap();
        let linked_win_id = store.window_for_account(&created.id).unwrap().id.clone();
        store.switch_account(&created.id).unwrap();
        assert_eq!(store.snapshot().current_account_id, created.id);

        let (removed, snap) = store.delete_account(&created.id).unwrap();
        assert_eq!(removed.id, created.id);
        assert_eq!(snap.current_account_id, DEFAULT_ACCOUNT_ID);
        assert_eq!(snap.accounts.len(), 1);
        // Linked browser window is preserved and cleanly unbound.
        assert_eq!(snap.windows.len(), 1);
        let win = snap.windows.iter().find(|w| w.id == linked_win_id).unwrap();
        assert_eq!(win.account_id, None);
        assert_eq!(win.profile.name, "工作窗口");

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn t3_import_distinguishes_unverified_external_unset_default_and_explicit_path() {
        let dir = temp_dir("t3-bind-modes");
        let home = dir.join("home");
        let mut store = Store::load(&dir);

        let discovered = vec![
            T3DiscoveredInstance {
                instance_id: "claudeAgent".into(),
                display_name: "默认 T3".into(),
                enabled: true,
                installed: true,
                version: None,
                status: Some("ready".into()),
                default_model: None,
                config_dir: None,
                binary_path: None,
                checked_at: None,
                already_imported: false,
                has_external_auth: false,
            },
            T3DiscoveredInstance {
                instance_id: "claudeAgent_no_dir".into(),
                display_name: "无目录 T3".into(),
                enabled: true,
                installed: true,
                version: None,
                status: Some("ready".into()),
                default_model: None,
                config_dir: None,
                binary_path: None,
                checked_at: None,
                already_imported: false,
                has_external_auth: false,
            },
            T3DiscoveredInstance {
                instance_id: "claudeAgent_explicit_host".into(),
                display_name: "显式宿主槽".into(),
                enabled: true,
                installed: true,
                version: None,
                status: Some("ready".into()),
                default_model: None,
                config_dir: Some(home.join(".claude").to_string_lossy().to_string()),
                binary_path: None,
                checked_at: None,
                already_imported: false,
                has_external_auth: false,
            },
            T3DiscoveredInstance {
                instance_id: "claudeAgent_ext_auth".into(),
                display_name: "外部认证 T3".into(),
                enabled: true,
                installed: true,
                version: None,
                status: Some("ready".into()),
                default_model: None,
                config_dir: Some(dir.join("t3-ext-dir").to_string_lossy().to_string()),
                binary_path: None,
                checked_at: None,
                already_imported: false,
                has_external_auth: true,
            },
        ];

        let snap = store.import_t3_instances(&discovered, Some(&home)).unwrap();
        for acc in snap.accounts.iter().filter(|a| a.source == AccountSource::T3Code) {
            assert_eq!(acc.status, AccountStatus::Empty);
            assert!(acc.identity.is_none());
        }

        let def = snap.accounts.iter().find(|a| a.name == "默认 T3").unwrap();
        assert_eq!(def.runtime.as_ref().and_then(|r| r.config_bind_mode), Some(ConfigBindMode::DefaultUnset));

        let unverified = snap.accounts.iter().find(|a| a.name == "无目录 T3").unwrap();
        assert_eq!(unverified.runtime.as_ref().map(|r| r.config_dir.as_str()), Some(""));
        assert_eq!(
            unverified.runtime.as_ref().and_then(|r| r.config_bind_mode),
            Some(ConfigBindMode::UnverifiedExternal)
        );

        let explicit = snap.accounts.iter().find(|a| a.name == "显式宿主槽").unwrap();
        assert_eq!(explicit.runtime.as_ref().and_then(|r| r.config_bind_mode), Some(ConfigBindMode::ExplicitPath));

        let ext_auth = snap.accounts.iter().find(|a| a.name == "外部认证 T3").unwrap();
        assert_eq!(
            ext_auth.runtime.as_ref().and_then(|r| r.config_bind_mode),
            Some(ConfigBindMode::UnverifiedExternal)
        );

        // Editing only default_model on UnverifiedExternal must NOT promote it to ExplicitPath.
        let mut keep_unverified = sample_input("外部认证 T3", "win-ext");
        keep_unverified.runtime = Some(ProviderRuntime {
            config_dir: ext_auth.runtime.as_ref().unwrap().config_dir.clone(),
            default_model: "claude-sonnet-5-5".into(),
            ..ProviderRuntime::default()
        });
        let kept = store.update_account(&ext_auth.id, keep_unverified, &dir).unwrap();
        assert_eq!(
            kept.runtime.as_ref().and_then(|r| r.config_bind_mode),
            Some(ConfigBindMode::UnverifiedExternal)
        );

        // Changing config_dir upgrades UnverifiedExternal to ExplicitPath.
        let mut upgrade_by_dir = sample_input("外部认证 T3", "win-ext");
        upgrade_by_dir.runtime = Some(ProviderRuntime {
            config_dir: dir.join("t3-ext-dir-new").to_string_lossy().to_string(),
            ..ProviderRuntime::default()
        });
        let upgraded = store.update_account(&ext_auth.id, upgrade_by_dir, &dir).unwrap();
        assert_eq!(
            upgraded.runtime.as_ref().and_then(|r| r.config_bind_mode),
            Some(ConfigBindMode::ExplicitPath)
        );

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn apply_identity_probes_guards_aba_races_clears_on_dir_change_and_rolls_back_on_save_error() {
        let dir = temp_dir("aba-rollback");
        let mut store = Store::load(&dir);

        // 1. Capture stamp before user initiates browser login (mark_login_requested bumps login_requested_at)
        let (_, stale_stamp) = store.capture_one_probe_stamp(DEFAULT_ACCOUNT_ID).unwrap();
        store.mark_login_requested(DEFAULT_ACCOUNT_ID).unwrap();
        assert_eq!(store.account(DEFAULT_ACCOUNT_ID).unwrap().status, AccountStatus::PendingLogin);

        let id_info = Identity {
            label: "Alice · alice@example.com".into(),
            email: Some("alice@example.com".into()),
            plan: Some("Claude Pro".into()),
            auth_method: Some("claude.ai".into()),
            explicit_default_slot: false,
        };
        assert!(!store
            .apply_identity_probes(&[(
                stale_stamp,
                AccountAuthProbe::LoggedIn {
                    identity: id_info.clone(),
                },
            )])
            .unwrap());
        assert_eq!(store.account(DEFAULT_ACCOUNT_ID).unwrap().status, AccountStatus::PendingLogin);
        assert!(store.account(DEFAULT_ACCOUNT_ID).unwrap().identity.is_none());

        // 2. Fresh stamp applies cleanly
        let (_, fresh_stamp) = store.capture_one_probe_stamp(DEFAULT_ACCOUNT_ID).unwrap();
        assert!(store
            .apply_identity_probes(&[(
                fresh_stamp,
                AccountAuthProbe::LoggedIn {
                    identity: id_info.clone(),
                },
            )])
            .unwrap());
        assert_eq!(store.account(DEFAULT_ACCOUNT_ID).unwrap().status, AccountStatus::Active);

        // 3. Updating runtime config_dir clears stale identity
        let mut patch = sample_input("默认账号", "win-def");
        patch.runtime = Some(ProviderRuntime {
            config_dir: dir.join("other-claude").to_string_lossy().to_string(),
            ..ProviderRuntime::default()
        });
        let updated = store.update_account(DEFAULT_ACCOUNT_ID, patch, &dir).unwrap();
        assert_eq!(updated.status, AccountStatus::Empty);
        assert!(updated.identity.is_none());

        // 4. Save failure rolls back in-memory mutation so next probe retries cleanly
        let (_, stamp_before_err) = store.capture_one_probe_stamp(DEFAULT_ACCOUNT_ID).unwrap();
        fs::create_dir_all(dir.join("state.json.tmp")).unwrap();
        let save_res = store.apply_identity_probes(&[(
            stamp_before_err.clone(),
            AccountAuthProbe::LoggedIn { identity: id_info.clone() },
        )]);
        assert!(save_res.is_err());
        assert_eq!(store.account(DEFAULT_ACCOUNT_ID).unwrap().status, AccountStatus::Empty);
        assert!(store.account(DEFAULT_ACCOUNT_ID).unwrap().identity.is_none());

        // Remove blocker directory -> retry now succeeds and persists!
        fs::remove_dir_all(dir.join("state.json.tmp")).unwrap();
        assert!(store
            .apply_identity_probes(&[(
                stamp_before_err,
                AccountAuthProbe::LoggedIn { identity: id_info },
            )])
            .unwrap());
        assert_eq!(store.account(DEFAULT_ACCOUNT_ID).unwrap().status, AccountStatus::Active);

        let _ = fs::remove_dir_all(&dir);
    }
}
