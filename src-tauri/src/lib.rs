//! CCDuo desktop backend: account store, browser windows, proxy checks and workspace summary.

mod browser;
mod model;
mod network;
mod runtime;
mod store;
mod t3;
mod workspace;

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};

use tauri::{AppHandle, Manager, State};
use tauri_plugin_opener::OpenerExt;

use model::{
    Account, AccountInput, AppSnapshot, ConnectionResult, ProxyConfig, RuntimeLaunchInfo,
    T3DetectionSummary, T3DiscoveredInstance, T3TypographySettings, WorkspaceSummary,
};
use store::Store;

struct AppState {
    store: Mutex<Store>,
    data_dir: PathBuf,
}

impl AppState {
    fn store(&self) -> Result<MutexGuard<'_, Store>, String> {
        self.store.lock().map_err(|_| "账号数据被占用，请重试".to_string())
    }
}

/// Runs blocking work (network, process spawn, disk scans) off the async runtime.
async fn blocking<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> Result<T, String> {
    tauri::async_runtime::spawn_blocking(f).await.map_err(|e| e.to_string())
}

fn home_dir(app: &AppHandle) -> Result<PathBuf, String> {
    app.path().home_dir().map_err(|e| e.to_string())
}

#[tauri::command]
fn get_snapshot(state: State<'_, AppState>) -> Result<AppSnapshot, String> {
    Ok(state.store()?.snapshot())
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
    Ok(account)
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
    Ok(account)
}

#[tauri::command]
fn switch_account(id: String, state: State<'_, AppState>) -> Result<AppSnapshot, String> {
    state.store()?.switch_account(&id)
}

/// Opens the account's browser window at its startup pages and marks it as waiting for login.
#[tauri::command]
async fn launch_browser(id: String, state: State<'_, AppState>) -> Result<Account, String> {
    let (account, proxy) = {
        let store = state.store()?;
        let account = store.account(&id)?.clone();
        let proxies = store.snapshot().proxies;
        let proxy = network::resolve(account.proxy.as_ref(), &proxies)?;
        (account, proxy)
    };
    let data_dir = state.data_dir.clone();
    let to_launch = account.clone();
    blocking(move || browser::launch(&to_launch, proxy.as_ref(), &data_dir)).await??;
    state.store()?.mark_login_requested(&account.id)
}

#[tauri::command]
async fn test_connection(proxy: ProxyConfig, state: State<'_, AppState>) -> Result<ConnectionResult, String> {
    let pool = state.store()?.snapshot().proxies;
    blocking(move || network::test(&proxy, &pool)).await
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
    state.store()?.import_t3_instances(&selected, home.as_deref())
}

#[tauri::command]
async fn get_runtime_launch_info(
    id: String,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<RuntimeLaunchInfo, String> {
    let home = home_dir(&app)?;
    let (rt, proxy) = {
        let mut store = state.store()?;
        let rt = store.ensure_runtime(&id, &home, &state.data_dir)?;
        let account = store.account(&id)?.clone();
        let proxies = store.snapshot().proxies;
        let proxy = network::resolve(account.proxy.as_ref(), &proxies)?;
        (rt, proxy)
    };

    blocking(move || {
        let link_outcomes = runtime::prepare_instance_dir(
            &home,
            Path::new(&rt.config_dir),
            rt.workspace_mode,
            rt.external_config,
        )?;
        let binary = runtime::detect_claude_binary(&rt.binary_path);
        let env = runtime::build_env_map(&rt, &rt.config_dir, proxy.as_ref());
        let proxy_applied = rt.inject_proxy_env && proxy.is_some();
        let env_keys = env.keys().cloned().collect();
        let posix_command = runtime::format_cli_command(model::ShellKind::Posix, &binary, &env, &rt);
        let powershell_command = runtime::format_cli_command(model::ShellKind::PowerShell, &binary, &env, &rt);
        let cmd_command = runtime::format_cli_command(model::ShellKind::Cmd, &binary, &env, &rt);

        Ok(RuntimeLaunchInfo {
            config_dir: rt.config_dir,
            binary,
            default_shell: runtime::current_default_shell(),
            posix_command,
            powershell_command,
            cmd_command,
            env_keys,
            proxy_applied,
            link_outcomes,
        })
    })
    .await?
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .setup(|app| {
            let data_dir = app.path().app_data_dir()?;
            std::fs::create_dir_all(&data_dir)?;
            app.manage(AppState { store: Mutex::new(Store::load(&data_dir)), data_dir });
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            get_snapshot,
            create_account,
            update_account,
            switch_account,
            launch_browser,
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
        .run(tauri::generate_context!())
        .expect("error while running CCDuo");
}
