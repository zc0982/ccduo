//! CCDuo desktop backend: account store, browser windows, proxy checks, SS local bridges
//! and workspace summary.

mod browser;
mod identity;
mod model;
mod network;
mod runtime;
mod ss_bridge;
mod store;
mod t3;
mod workspace;

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};

use tauri::{AppHandle, Manager, RunEvent, State};
use tauri_plugin_opener::OpenerExt;

pub use browser::try_handle_cli_browser_open;

use browser::{BrowserLaunchHints, LaunchProxyMeta};
use model::{
    Account, AccountInput, AppSnapshot, BrowserProfile, BrowserWindow, BrowserWindowInput,
    ConfigBindMode, ConnectionResult, IdentityRefreshResult, MatchMode, PoolProxy, ProxyConfig,
    RuntimeLaunchInfo, T3DetectionSummary, T3DiscoveredInstance, T3TypographySettings,
    WindowCheckReport, WindowExitCheck, WindowRuntimeState, WorkspaceSummary,
};
use network::ResolvedProxy;
use ss_bridge::SsBridgeManager;
use store::{AccountProbeStamp, Store};

struct AppState {
    store: Mutex<Store>,
    browser_manager: Arc<Mutex<browser::BrowserManager>>,
    ss_bridge: Arc<SsBridgeManager>,
    profile_locks: Arc<tokio::sync::Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>>,
    data_dir: PathBuf,
}

impl AppState {
    fn store(&self) -> Result<MutexGuard<'_, Store>, String> {
        self.store.lock().map_err(|_| "账号数据被占用，请重试".to_string())
    }

    async fn profile_lock(&self, profile_key: &str) -> Arc<tokio::sync::Mutex<()>> {
        let mut guard = self.profile_locks.lock().await;
        Arc::clone(
            guard
                .entry(profile_key.to_string())
                .or_insert_with(|| Arc::new(tokio::sync::Mutex::new(()))),
        )
    }

    async fn reap_exited_windows(&self) {
        let manager = Arc::clone(&self.browser_manager);
        let exited = blocking(move || {
            let Ok(mut mgr) = lock_browser_manager(&manager) else {
                return Vec::new();
            };
            mgr.reap_exited()
        })
        .await
        .unwrap_or_default();

        for profile_key in exited {
            self.ss_bridge.release_window(&profile_key).await;
        }
    }

    async fn window_runtime_states(&self, windows: Vec<BrowserWindow>, proxies: Vec<PoolProxy>) -> Result<Vec<WindowRuntimeState>, String> {
        self.reap_exited_windows().await;

        let saved_meta: Vec<(Option<String>, Option<ss_bridge::SsNodeSpec>)> = windows
            .iter()
            .map(|w| match network::resolve(Some(&w.proxy), &proxies) {
                Ok(Some(resolved)) => {
                    let fp = resolved.fingerprint();
                    let ss = resolved.ss_spec().ok().flatten();
                    (Some(fp), ss)
                }
                _ => (None, None),
            })
            .collect();

        let data_dir = self.data_dir.clone();
        let manager = Arc::clone(&self.browser_manager);
        let windows_clone = windows.clone();
        let saved_fps: Vec<(Option<String>, bool)> = saved_meta
            .iter()
            .map(|(fp, ss)| (fp.clone(), ss.is_some()))
            .collect();

        let mut states = blocking(move || {
            let mut mgr = lock_browser_manager(&manager)?;
            Ok::<Vec<WindowRuntimeState>, String>(
                windows_clone
                    .iter()
                    .zip(saved_fps.iter())
                    .map(|(win, (fp, is_ss))| mgr.runtime_state(win, &data_dir, fp.as_deref(), *is_ss))
                    .collect(),
            )
        })
        .await??;

        // If a stopped window's SS node already has an active persistent bridge (shared with
        // another window or pinned by CLI), surface that live read-only address.
        for (state, (_, ss_spec)) in states.iter_mut().zip(saved_meta.iter()) {
            if state.status == model::WindowRunStatus::Stopped {
                if let Some(spec) = ss_spec {
                    if let Some(ep) = self.ss_bridge.lookup_persistent(spec).await {
                        state.local_socks5_url = Some(ep.socks5_url);
                    }
                }
            }
        }
        Ok(states)
    }
}

fn lock_browser_manager(
    manager: &Arc<Mutex<browser::BrowserManager>>,
) -> Result<MutexGuard<'_, browser::BrowserManager>, String> {
    manager.lock().map_err(|_| "浏览器状态锁被占用，请重试".to_string())
}

/// Runs blocking work (network, process spawn, disk scans) off the async runtime.
async fn blocking<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> Result<T, String> {
    tauri::async_runtime::spawn_blocking(f).await.map_err(|e| e.to_string())
}

fn home_dir(app: &AppHandle) -> Result<PathBuf, String> {
    app.path().home_dir().map_err(|e| e.to_string())
}

async fn sync_all_identities(
    app: &AppHandle,
    state: &State<'_, AppState>,
) -> Result<IdentityRefreshResult, String> {
    let stamped = state.store()?.capture_probe_stamps();
    let home = home_dir(app).ok();
    let data_dir = state.data_dir.clone();
    let probes = blocking(move || {
        identity::probe_batch(&stamped, |(acc, _)| acc, home.as_deref(), &data_dir)
            .into_iter()
            .zip(stamped.into_iter().map(|(_, s)| s))
            .map(|(probe, stamp)| (stamp, probe))
            .collect::<Vec<_>>()
    })
    .await?;

    let checked = probes.len() as u32;
    let mut unavailable = 0u32;
    let mut unavailable_reason: Option<String> = None;
    for (_, probe) in &probes {
        if let identity::AccountAuthProbe::Unavailable { reason } = probe {
            unavailable += 1;
            if unavailable_reason.is_none() {
                unavailable_reason = reason.clone();
            }
        }
    }

    let snapshot = {
        let mut store = state.store()?;
        let _ = store.apply_identity_probes(&probes)?;
        store.snapshot()
    };
    let active = snapshot
        .accounts
        .iter()
        .filter(|a| a.status == model::AccountStatus::Active)
        .count() as u32;

    Ok(IdentityRefreshResult {
        snapshot,
        checked,
        active,
        unavailable,
        unavailable_reason,
    })
}

async fn sync_one_identity(
    id: &str,
    app: &AppHandle,
    state: &State<'_, AppState>,
) -> Result<Account, String> {
    let (account, stamp) = state.store()?.capture_one_probe_stamp(id)?;
    let home = home_dir(app).ok();
    let data_dir = state.data_dir.clone();
    let probe = blocking(move || identity::probe_account(&account, home.as_deref(), &data_dir)).await?;
    let mut store = state.store()?;
    let _ = store.apply_identity_probes(&[(stamp, probe)])?;
    Ok(store.account(id)?.clone())
}

async fn run_proxy_check(
    proxy: &ProxyConfig,
    proxies: &[PoolProxy],
    ss_bridge: &Arc<SsBridgeManager>,
) -> ConnectionResult {
    let resolved = match network::resolve(Some(proxy), proxies) {
        Ok(r) => r,
        Err(e) => return network::failure(e),
    };
    let checker = network::checker_for(proxy);

    if let Some(ref raw) = resolved {
        if let Ok(Some(spec)) = raw.ss_spec() {
            let lease = match ss_bridge.acquire_ephemeral(&spec).await {
                Ok(l) => l,
                Err(e) => return network::failure(e),
            };
            let ep = lease.endpoint().clone();
            let effective = ResolvedProxy::local_ss_bridge(ep.port);
            let persistent_url = ep.persistent.then_some(ep.socks5_url);
            let upstream_host = spec.host.clone();
            let upstream_port = spec.port;
            let upstream_ipv4_only = spec.ipv4_only;

            let res = blocking(move || {
                network::test_resolved(
                    Some(&effective),
                    Some((upstream_host.as_str(), upstream_port, upstream_ipv4_only)),
                    checker,
                    persistent_url,
                )
            })
            .await
            .unwrap_or_else(network::failure);

            lease.release().await;
            return res;
        }
    }

    blocking(move || network::test_resolved(resolved.as_ref(), None, checker, None))
        .await
        .unwrap_or_else(network::failure)
}

#[tauri::command]
async fn get_snapshot(app: AppHandle, state: State<'_, AppState>) -> Result<AppSnapshot, String> {
    Ok(sync_all_identities(&app, &state).await?.snapshot)
}

#[tauri::command]
async fn refresh_accounts_identity(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<IdentityRefreshResult, String> {
    sync_all_identities(&app, &state).await
}

#[tauri::command]
async fn create_account(
    input: AccountInput,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<Account, String> {
    let account = state.store()?.create_account(input, &state.data_dir)?;
    if let (Ok(home), Some(rt)) = (home_dir(&app), account.runtime.clone()) {
        if !rt.config_dir.is_empty() {
            let _ = blocking(move || {
                runtime::prepare_instance_dir(
                    &home,
                    Path::new(&rt.config_dir),
                    rt.workspace_mode,
                    rt.external_config,
                )
            })
            .await?;
        }
    }
    sync_one_identity(&account.id, &app, &state).await
}

#[tauri::command]
async fn update_account(
    id: String,
    input: AccountInput,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<Account, String> {
    let account = state.store()?.update_account(&id, input, &state.data_dir)?;
    if let (Ok(home), Some(rt)) = (home_dir(&app), account.runtime.clone()) {
        if !rt.config_dir.is_empty() {
            let _ = blocking(move || {
                runtime::prepare_instance_dir(
                    &home,
                    Path::new(&rt.config_dir),
                    rt.workspace_mode,
                    rt.external_config,
                )
            })
            .await?;
        }
    }
    sync_one_identity(&account.id, &app, &state).await
}

#[tauri::command]
fn switch_account(id: String, state: State<'_, AppState>) -> Result<AppSnapshot, String> {
    state.store()?.switch_account(&id)
}

#[tauri::command]
async fn delete_account(
    id: String,
    remove_runtime_data: Option<bool>,
    state: State<'_, AppState>,
) -> Result<AppSnapshot, String> {
    let (removed, snap) = state.store()?.delete_account(&id)?;
    let still_used_by_window = snap.windows.iter().any(|w| w.profile_key == removed.id);
    if !still_used_by_window {
        browser::remove_cli_browser_launcher(&state.data_dir, &removed.id);
    }

    let is_external = removed.runtime.as_ref().is_some_and(|rt| rt.external_config);
    if remove_runtime_data.unwrap_or(false) && !is_external && removed.id != store::DEFAULT_ACCOUNT_ID {
        let data_dir = state.data_dir.clone();
        let account_id = removed.id.clone();
        blocking(move || runtime::remove_instance_dir(&data_dir, &account_id)).await??;
    }
    Ok(snap)
}

fn hints_from_check(check: Option<&WindowExitCheck>) -> BrowserLaunchHints {
    let Some(c) = check.filter(|c| c.ok) else {
        return BrowserLaunchHints::default();
    };
    let timezone = network::resolve_iana_timezone(
        c.country.as_deref(),
        c.region.as_deref(),
        c.city.as_deref(),
        c.timezone.as_deref(),
    );
    BrowserLaunchHints {
        timezone,
        country: c.country.clone(),
    }
}

fn needs_ip_hints(profile: &BrowserProfile) -> bool {
    profile.timezone == MatchMode::Ip
        || profile.language == MatchMode::Ip
        || profile.ui_language == MatchMode::Ip
}

async fn resolve_hints_with_auto_check(
    state: &AppState,
    window_id: Option<&str>,
    proxy_cfg: Option<&ProxyConfig>,
    proxies: &[PoolProxy],
    profile: &BrowserProfile,
    existing_check: Option<&WindowExitCheck>,
) -> BrowserLaunchHints {
    let hints = hints_from_check(existing_check);
    if !needs_ip_hints(profile) || (hints.timezone.is_some() && hints.country.is_some()) {
        return hints;
    }
    let Some(cfg) = proxy_cfg else {
        return hints;
    };
    let conn = run_proxy_check(cfg, proxies, &state.ss_bridge).await;
    if !conn.ok {
        return hints;
    }
    let exit_check = network::to_exit_check(&conn, store::now_ms());
    if let Some(wid) = window_id {
        if let Ok(mut store) = state.store() {
            let _ = store.record_window_check_if_matching(wid, cfg, exit_check.clone());
        }
    }
    hints_from_check(Some(&exit_check))
}

async fn launch_profile_serialized(
    state: &AppState,
    window_id: Option<&str>,
    profile_key: &str,
    profile: &BrowserProfile,
    proxy_cfg: Option<&ProxyConfig>,
    proxies: &[PoolProxy],
    raw_proxy: Option<ResolvedProxy>,
    existing_check: Option<&WindowExitCheck>,
) -> Result<(), String> {
    let lock = state.profile_lock(profile_key).await;
    let _guard = lock.lock().await;

    // 1. If already running, simply focus the existing process without touching its active bridge.
    let data_dir = state.data_dir.clone();
    let manager = Arc::clone(&state.browser_manager);
    let pk_check = profile_key.to_string();
    let engine = profile.engine;
    let existing = blocking(move || {
        let mut mgr = lock_browser_manager(&manager)?;
        mgr.focus_if_running(&pk_check, engine, &data_dir)
    })
    .await??;
    if existing.is_some() {
        return Ok(());
    }

    // 2. Stopped: ensure IP-matched timezone/language hints exist before spawning.
    let hints = resolve_hints_with_auto_check(
        state,
        window_id,
        proxy_cfg,
        proxies,
        profile,
        existing_check,
    )
    .await;

    // 3. Acquire SS bridge (if SS) and launch fresh.
    let mut acquired_ss = false;
    let (effective_proxy, proxy_meta) = match raw_proxy {
        None => (None, LaunchProxyMeta::default()),
        Some(raw) => {
            if let Some(spec) = raw.ss_spec()? {
                let ep = state.ss_bridge.acquire_for_window(profile_key, &spec).await?;
                acquired_ss = true;
                let meta = LaunchProxyMeta {
                    fingerprint: Some(raw.fingerprint()),
                    label: Some(raw.display_label()),
                    local_socks5_url: Some(ep.socks5_url),
                };
                (Some(ResolvedProxy::local_ss_bridge(ep.port)), meta)
            } else {
                let meta = LaunchProxyMeta {
                    fingerprint: Some(raw.fingerprint()),
                    label: Some(raw.display_label()),
                    local_socks5_url: None,
                };
                (Some(raw), meta)
            }
        }
    };

    let data_dir = state.data_dir.clone();
    let manager = Arc::clone(&state.browser_manager);
    let pk_launch = profile_key.to_string();
    let prof_launch = profile.clone();
    let outcome = blocking(move || {
        let mut mgr = lock_browser_manager(&manager)?;
        mgr.launch_or_focus(
            &pk_launch,
            &prof_launch,
            effective_proxy.as_ref(),
            proxy_meta,
            &hints,
            &data_dir,
        )
    })
    .await?;

    match outcome {
        Ok(res) => {
            if acquired_ss && res.reused_existing {
                // Raced with an externally launched process: do not claim the new bridge is attached.
                state.ss_bridge.release_window(profile_key).await;
            }
            Ok(())
        }
        Err(err) => {
            if acquired_ss {
                state.ss_bridge.release_window(profile_key).await;
            }
            Err(err)
        }
    }
}

/// Opens the account's browser window at its startup pages and marks it as waiting for login.
#[tauri::command]
async fn launch_browser(id: String, state: State<'_, AppState>) -> Result<Account, String> {
    let (account, proxies, proxy, linked_window) = {
        let store = state.store()?;
        let account = store.account(&id)?.clone();
        let proxies = store.snapshot().proxies;
        let proxy = network::resolve(account.proxy.as_ref(), &proxies)?;
        let linked = store.window_for_account(&id).cloned();
        (account, proxies, proxy, linked)
    };
    let profile = account
        .browser
        .clone()
        .ok_or_else(|| "账号尚未关联浏览器窗口".to_string())?;
    let profile_key = linked_window
        .as_ref()
        .map(|w| w.profile_key.clone())
        .unwrap_or_else(|| account.id.clone());

    launch_profile_serialized(
        &state,
        linked_window.as_ref().map(|w| w.id.as_str()),
        &profile_key,
        &profile,
        account.proxy.as_ref(),
        &proxies,
        proxy,
        linked_window.as_ref().and_then(|w| w.last_check.as_ref()),
    )
    .await?;

    let mut store = state.store()?;
    if let Some(win) = linked_window {
        let _ = store.mark_window_launched(&win.id);
    }
    store.mark_login_requested(&account.id)
}

#[tauri::command]
fn create_window(input: BrowserWindowInput, state: State<'_, AppState>) -> Result<AppSnapshot, String> {
    let (_, snap) = state.store()?.create_window(input)?;
    Ok(snap)
}

#[tauri::command]
fn update_window(
    id: String,
    input: BrowserWindowInput,
    state: State<'_, AppState>,
) -> Result<AppSnapshot, String> {
    state.store()?.update_window(&id, input)
}

#[tauri::command]
async fn delete_window(
    id: String,
    remove_profile_data: bool,
    state: State<'_, AppState>,
) -> Result<AppSnapshot, String> {
    let window = state.store()?.window(&id)?.clone();
    let lock = state.profile_lock(&window.profile_key).await;
    let _guard = lock.lock().await;

    let data_dir = state.data_dir.clone();
    let manager = Arc::clone(&state.browser_manager);
    let win_for_check = window.clone();

    let is_running = blocking(move || {
        let dir = browser::profile_dir(&data_dir, &win_for_check.profile_key)?;
        let mut mgr = lock_browser_manager(&manager)?;
        Ok::<bool, String>(
            mgr.detect_running_pid(&win_for_check.profile_key, &dir, win_for_check.profile.engine)
                .is_some(),
        )
    })
    .await??;

    if is_running {
        return Err("该窗口正在运行，请先停止浏览器后再删除".into());
    }

    let (removed, snap) = state.store()?.delete_window(&id)?;
    state.ss_bridge.release_window(&removed.profile_key).await;
    browser::remove_cli_browser_launcher(&state.data_dir, &removed.profile_key);
    if remove_profile_data {
        let data_dir = state.data_dir.clone();
        blocking(move || browser::remove_profile_dir(&data_dir, &removed.profile_key)).await??;
    }
    Ok(snap)
}

#[tauri::command]
async fn get_window_statuses(state: State<'_, AppState>) -> Result<Vec<WindowRuntimeState>, String> {
    let snap = state.store()?.snapshot();
    state.window_runtime_states(snap.windows, snap.proxies).await
}

#[tauri::command]
async fn launch_window(id: String, state: State<'_, AppState>) -> Result<WindowRuntimeState, String> {
    let (window, proxies, proxy) = {
        let store = state.store()?;
        let window = store.window(&id)?.clone();
        let proxies = store.snapshot().proxies;
        let proxy = network::resolve(Some(&window.proxy), &proxies)?;
        (window, proxies, proxy)
    };
    launch_profile_serialized(
        &state,
        Some(&window.id),
        &window.profile_key,
        &window.profile,
        Some(&window.proxy),
        &proxies,
        proxy,
        window.last_check.as_ref(),
    )
    .await?;

    state.store()?.mark_window_launched(&id)?;
    let states = state.window_runtime_states(vec![window], proxies).await?;
    states
        .into_iter()
        .next()
        .ok_or_else(|| "无法读取窗口运行状态".to_string())
}

#[tauri::command]
async fn stop_window(id: String, state: State<'_, AppState>) -> Result<WindowRuntimeState, String> {
    let (window, proxies) = {
        let store = state.store()?;
        (store.window(&id)?.clone(), store.snapshot().proxies)
    };
    let lock = state.profile_lock(&window.profile_key).await;
    let _guard = lock.lock().await;

    let data_dir = state.data_dir.clone();
    let manager = Arc::clone(&state.browser_manager);
    let pk = window.profile_key.clone();
    let engine = window.profile.engine;

    blocking(move || {
        let mut mgr = lock_browser_manager(&manager)?;
        mgr.stop(&pk, &data_dir, engine)
    })
    .await??;

    state.ss_bridge.release_window(&window.profile_key).await;

    let states = state.window_runtime_states(vec![window], proxies).await?;
    states
        .into_iter()
        .next()
        .ok_or_else(|| "无法读取窗口运行状态".to_string())
}

#[tauri::command]
async fn check_window(id: String, state: State<'_, AppState>) -> Result<WindowCheckReport, String> {
    let (window, proxies) = {
        let store = state.store()?;
        (store.window(&id)?.clone(), store.snapshot().proxies)
    };

    let conn = run_proxy_check(&window.proxy, &proxies, &state.ss_bridge).await;
    let exit_check = network::to_exit_check(&conn, store::now_ms());

    // Only persist if the window's proxy configuration did not change while the check was in flight.
    let _ = state
        .store()?
        .record_window_check_if_matching(&id, &window.proxy, exit_check.clone())?;

    let (latest_win, latest_proxies) = {
        let store = state.store()?;
        let w = store.window(&id).cloned().unwrap_or(window);
        (w, store.snapshot().proxies)
    };
    let runtime = state
        .window_runtime_states(vec![latest_win], latest_proxies)
        .await?
        .into_iter()
        .next()
        .ok_or_else(|| "无法读取窗口运行状态".to_string())?;

    Ok(WindowCheckReport {
        window_id: id,
        runtime,
        exit_check,
    })
}

#[tauri::command]
fn open_window_profile_dir(
    id: String,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<(), String> {
    let profile_key = state.store()?.window(&id)?.profile_key.clone();
    let dir = browser::profile_dir(&state.data_dir, &profile_key)?;
    std::fs::create_dir_all(&dir).map_err(|e| format!("无法创建窗口数据目录：{e}"))?;
    app.opener()
        .open_path(dir.display().to_string(), None::<&str>)
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn test_connection(proxy: ProxyConfig, state: State<'_, AppState>) -> Result<ConnectionResult, String> {
    let pool = state.store()?.snapshot().proxies;
    Ok(run_proxy_check(&proxy, &pool, &state.ss_bridge).await)
}

#[tauri::command]
async fn refresh_proxy_ip(url: String) -> Result<String, String> {
    blocking(move || network::refresh_ip(&url)).await?
}

#[tauri::command]
async fn workspace_summary(app: AppHandle) -> Result<WorkspaceSummary, String> {
    let home = home_dir(&app)?;
    blocking(move || workspace::summary(&home)).await
}

/// Opens `~/.claude/<sub>` in Finder / the default app. Paths outside the workspace are rejected.
#[tauri::command]
fn open_workspace_path(sub: String, app: AppHandle) -> Result<(), String> {
    let target = workspace::resolve_inside(&home_dir(&app)?, &sub)?;
    app.opener()
        .open_path(target.display().to_string(), None::<&str>)
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn detect_t3_instances(app: AppHandle, state: State<'_, AppState>) -> Result<T3DetectionSummary, String> {
    let imported = state.store()?.imported_t3_ids();
    let home = home_dir(&app).ok();
    blocking(move || t3::detect(home.as_deref(), &imported)).await
}

#[tauri::command]
async fn scan_t3_instances(app: AppHandle, state: State<'_, AppState>) -> Result<Vec<T3DiscoveredInstance>, String> {
    let imported = state.store()?.imported_t3_ids();
    let home = home_dir(&app).ok();
    blocking(move || t3::scan(home.as_deref(), &imported)).await?
}

#[tauri::command]
async fn get_t3_typography(app: AppHandle) -> Result<T3TypographySettings, String> {
    let home = home_dir(&app).ok();
    blocking(move || t3::read_typography(home.as_deref())).await
}

#[tauri::command]
async fn import_t3_instances(
    instance_ids: Vec<String>,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<AppSnapshot, String> {
    let want: HashSet<String> = instance_ids.into_iter().collect();
    if want.is_empty() {
        return Ok(state.store()?.snapshot());
    }
    let imported = state.store()?.imported_t3_ids();
    let home = home_dir(&app).ok();
    let home_for_scan = home.clone();
    let discovered = blocking(move || t3::scan(home_for_scan.as_deref(), &imported)).await??;
    let selected: Vec<T3DiscoveredInstance> = discovered
        .into_iter()
        .filter(|inst| want.contains(&inst.instance_id))
        .collect();
    state.store()?.import_t3_instances(&selected, home.as_deref())?;
    Ok(sync_all_identities(&app, &state).await?.snapshot)
}

#[tauri::command]
async fn get_runtime_launch_info(
    id: String,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<RuntimeLaunchInfo, String> {
    let home = home_dir(&app)?;
    let (rt, account, stamp, raw_proxy, linked_window) = {
        let mut store = state.store()?;
        let rt = store.ensure_runtime(&id, &home, &state.data_dir)?;
        let account = store.account(&id)?.clone();
        let stamp = AccountProbeStamp::from_account(&account);
        let proxies = store.snapshot().proxies;
        let raw_proxy = network::resolve(account.proxy.as_ref(), &proxies)?;
        let linked = store.window_for_account(&id).cloned();
        (rt, account, stamp, raw_proxy, linked)
    };

    if rt.config_bind_mode == Some(ConfigBindMode::UnverifiedExternal) {
        return Err("该 T3 Code 实例未声明独立配置目录或使用了外部认证配置，请先在账号设置中完善配置后再生成启动命令".into());
    }

    let bound_profile = linked_window
        .as_ref()
        .map(|w| w.profile.clone())
        .or_else(|| account.browser.clone());
    let profile_key = linked_window
        .as_ref()
        .map(|w| w.profile_key.clone())
        .unwrap_or_else(|| account.id.clone());
    let hints = hints_from_check(linked_window.as_ref().and_then(|w| w.last_check.as_ref()));

    let needs_bridge = rt.inject_proxy_env || (rt.inject_browser_env && bound_profile.is_some());
    let (effective_proxy, local_socks5_url, local_http_url) = match raw_proxy {
        None => (None, None, None),
        Some(raw) => {
            if let Some(spec) = raw.ss_spec()? {
                if needs_bridge {
                    // Pinned for the lifetime of this CCDuo session so copied CLI commands keep working.
                    let ep = state.ss_bridge.acquire_for_cli(&spec).await?;
                    (
                        Some(ResolvedProxy::local_ss_bridge(ep.port)),
                        Some(ep.socks5_url),
                        Some(ep.http_url),
                    )
                } else {
                    (None, None, None)
                }
            } else {
                (Some(raw), None, None)
            }
        }
    };

    let data_dir = state.data_dir.clone();
    let probe_data_dir = data_dir.clone();
    let account_id = id.clone();
    let (mut info, probe) = blocking(move || {
        let link_outcomes = runtime::prepare_instance_dir(
            &home,
            Path::new(&rt.config_dir),
            rt.workspace_mode,
            rt.external_config,
        )?;
        let probe = identity::probe_account(&account, Some(&home), &probe_data_dir);
        let bind_mode = rt.config_bind_mode.unwrap_or_else(|| {
            if account_id == store::DEFAULT_ACCOUNT_ID {
                ConfigBindMode::AutoHostDefault
            } else if account.source == model::AccountSource::T3Code && rt.config_dir.trim().is_empty() {
                ConfigBindMode::DefaultUnset
            } else {
                ConfigBindMode::ExplicitPath
            }
        });
        let include_config_dir = match bind_mode {
            ConfigBindMode::DefaultUnset => false,
            ConfigBindMode::AutoHostDefault => match &probe {
                identity::AccountAuthProbe::LoggedIn { identity } => identity.explicit_default_slot,
                identity::AccountAuthProbe::NotLoggedIn => false,
                identity::AccountAuthProbe::Unavailable { .. } => account
                    .identity
                    .as_ref()
                    .is_some_and(|i| i.explicit_default_slot),
            },
            ConfigBindMode::ExplicitPath | ConfigBindMode::UnverifiedExternal => true,
        };
        let binary = runtime::detect_claude_binary(&rt.binary_path);

        let browser_launcher = if rt.inject_browser_env {
            if let Some(profile) = bound_profile.as_ref() {
                browser::write_cli_browser_launcher(
                    &data_dir,
                    &profile_key,
                    profile,
                    effective_proxy.as_ref(),
                    &hints,
                )?
            } else {
                None
            }
        } else {
            None
        };

        let settings_browser_override =
            runtime::detect_settings_browser_override(&home, Path::new(&rt.config_dir));
        let env = runtime::build_env_map_with_options(
            &rt,
            &rt.config_dir,
            effective_proxy.as_ref(),
            browser_launcher.as_ref(),
            include_config_dir,
        );
        let unset_keys = runtime::compute_launch_unset_keys(&env, include_config_dir);
        let proxy_applied = rt.inject_proxy_env && effective_proxy.is_some();
        let browser_applied = rt.inject_browser_env && browser_launcher.is_some();
        let bound_browser_name = bound_profile.as_ref().map(|p| p.name.clone());
        let bound_browser_engine = bound_profile.as_ref().map(|p| p.engine);
        let env_keys = env.keys().cloned().collect();
        let posix_command = runtime::format_cli_command_with_unsets(model::ShellKind::Posix, &binary, &env, &unset_keys, &rt);
        let powershell_command = runtime::format_cli_command_with_unsets(model::ShellKind::PowerShell, &binary, &env, &unset_keys, &rt);
        let cmd_command = runtime::format_cli_command_with_unsets(model::ShellKind::Cmd, &binary, &env, &unset_keys, &rt);

        let info = RuntimeLaunchInfo {
            config_dir: rt.config_dir,
            binary,
            default_shell: runtime::current_default_shell(),
            posix_command,
            powershell_command,
            cmd_command,
            env_keys,
            proxy_applied,
            local_socks5_url: proxy_applied.then_some(local_socks5_url).flatten(),
            local_http_url: proxy_applied.then_some(local_http_url).flatten(),
            browser_applied,
            bound_browser_name,
            bound_browser_engine,
            settings_browser_override,
            link_outcomes,
            updated_account: None,
        };
        Ok::<(RuntimeLaunchInfo, identity::AccountAuthProbe), String>((info, probe))
    })
    .await??;

    let updated_account = {
        let mut store = state.store()?;
        store.apply_identity_probes(&[(stamp, probe)])?;
        store.account(&id).ok().cloned()
    };
    info.updated_account = updated_account;
    Ok(info)
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let app = tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .setup(|app| {
            let data_dir = app.path().app_data_dir()?;
            std::fs::create_dir_all(&data_dir)?;
            let home = app.path().home_dir().ok();
            let seed_path = store::default_seed_path(home.as_deref());
            app.manage(AppState {
                store: Mutex::new(Store::load_with_seed(&data_dir, seed_path.as_deref())),
                browser_manager: Arc::new(Mutex::new(browser::BrowserManager::new())),
                ss_bridge: Arc::new(SsBridgeManager::new()),
                profile_locks: Arc::new(tokio::sync::Mutex::new(HashMap::new())),
                data_dir,
            });
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            get_snapshot,
            refresh_accounts_identity,
            create_account,
            update_account,
            switch_account,
            delete_account,
            launch_browser,
            create_window,
            update_window,
            delete_window,
            get_window_statuses,
            launch_window,
            stop_window,
            check_window,
            open_window_profile_dir,
            test_connection,
            refresh_proxy_ip,
            workspace_summary,
            open_workspace_path,
            detect_t3_instances,
            scan_t3_instances,
            import_t3_instances,
            get_runtime_launch_info,
            get_t3_typography,
        ])
        .build(tauri::generate_context!())
        .expect("error while building CCDuo");

    app.run(|app_handle, event| {
        if matches!(event, RunEvent::Exit) {
            if let Some(state) = app_handle.try_state::<AppState>() {
                let bridge = Arc::clone(&state.ss_bridge);
                tauri::async_runtime::block_on(async move {
                    bridge.shutdown_all().await;
                });
            }
        }
    });
}
