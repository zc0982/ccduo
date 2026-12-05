import type {
  Account,
  AccountInput,
  AppSnapshot,
  BrowserWindowInput,
  ConnectionResult,
  IdentityRefreshResult,
  ProxyConfig,
  RuntimeLaunchInfo,
  T3DetectionSummary,
  T3DiscoveredInstance,
  T3TypographySettings,
  WindowCheckReport,
  WindowRuntimeState,
  WorkspaceSummary,
} from "./types";
import { mockBackend } from "./mock";

/** True inside the Tauri webview; false in a plain browser (`pnpm dev`). */
export const isTauri = typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;

async function call<T>(command: string, args?: Record<string, unknown>): Promise<T> {
  if (!isTauri) return mockBackend(command, args) as Promise<T>;
  const { invoke } = await import("@tauri-apps/api/core");
  return invoke<T>(command, args);
}

export const api = {
  snapshot: () => call<AppSnapshot>("get_snapshot"),
  refreshAccountsIdentity: () => call<IdentityRefreshResult>("refresh_accounts_identity"),
  createAccount: (input: AccountInput) => call<Account>("create_account", { input }),
  updateAccount: (id: string, input: AccountInput) => call<Account>("update_account", { id, input }),
  switchAccount: (id: string) => call<AppSnapshot>("switch_account", { id }),
  deleteAccount: (id: string, removeRuntimeData = false) =>
    call<AppSnapshot>("delete_account", { id, removeRuntimeData }),
  /** Opens the account's browser window at its startup URLs. Rejects with a readable message. */
  launchBrowser: (id: string) => call<Account>("launch_browser", { id }),
  createWindow: (input: BrowserWindowInput) => call<AppSnapshot>("create_window", { input }),
  updateWindow: (id: string, input: BrowserWindowInput) => call<AppSnapshot>("update_window", { id, input }),
  deleteWindow: (id: string, removeProfileData: boolean) =>
    call<AppSnapshot>("delete_window", { id, removeProfileData }),
  windowStatuses: () => call<WindowRuntimeState[]>("get_window_statuses"),
  launchWindow: (id: string) => call<WindowRuntimeState>("launch_window", { id }),
  stopWindow: (id: string) => call<WindowRuntimeState>("stop_window", { id }),
  checkWindow: (id: string) => call<WindowCheckReport>("check_window", { id }),
  openWindowProfileDir: (id: string) => call<void>("open_window_profile_dir", { id }),
  testConnection: (proxy: ProxyConfig) => call<ConnectionResult>("test_connection", { proxy }),
  /** Calls a dynamic proxy's refresh URL to rotate its exit IP; resolves with a status line. */
  refreshProxyIp: (url: string) => call<string>("refresh_proxy_ip", { url }),
  workspaceSummary: () => call<WorkspaceSummary>("workspace_summary"),
  /** Opens `~/.claude/<sub>` (or the directory itself) with the system default app. */
  openWorkspacePath: (sub = "") => call<void>("open_workspace_path", { sub }),
  detectT3Instances: () => call<T3DetectionSummary>("detect_t3_instances"),
  scanT3Instances: () => call<T3DiscoveredInstance[]>("scan_t3_instances"),
  importT3Instances: (instanceIds: string[]) => call<AppSnapshot>("import_t3_instances", { instanceIds }),
  getRuntimeLaunchInfo: (id: string) => call<RuntimeLaunchInfo>("get_runtime_launch_info", { id }),
  getT3Typography: () => call<T3TypographySettings>("get_t3_typography"),
};

export function errorMessage(error: unknown): string {
  if (typeof error === "string") return error;
  if (error instanceof Error) return error.message;
  return "未知错误";
}
