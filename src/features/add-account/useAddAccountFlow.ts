import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { useSearchParams } from "react-router-dom";
import { api, errorMessage } from "@/lib/api";
import { defaultBrowserProfile, defaultProviderRuntime, nextWindowName } from "@/lib/defaults";
import { focusFirstInvalidControl } from "@/lib/keyboard";
import { useAppData } from "@/lib/store";
import type { Account, ProviderRuntime, ProxyMode } from "@/lib/types";
import { createIdentityRefreshController, type IdentityRefreshControllerOptions } from "../accounts/accountRefresh";
import {
  parseUrls,
  proxyDraftFromConfig,
  toProxyConfig,
  useBrowserFormDraft,
  type BrowserFormFlow,
  type ProxyDraft,
  type TestState,
  type WindowErrors,
} from "./useBrowserFormDraft";

export { toProxyConfig, type BrowserFormFlow, type ProxyDraft, type TestState, type WindowErrors };
export type Phase = "window" | "confirm" | "waiting" | "failed";
export type WindowBindingMode = "existing" | "new";

export function useAddAccountFlow() {
  const [searchParams] = useSearchParams();
  const editId = searchParams.get("accountId");
  const { snapshot, windowStatuses, putAccount, setSnapshot, refresh, refreshWindowStatuses } = useAppData();
  const proxies = snapshot?.proxies ?? [];
  const windows = snapshot?.windows ?? [];
  const accounts = snapshot?.accounts ?? [];

  const editingAccount = useMemo(
    () => (editId ? snapshot?.accounts.find((a) => a.id === editId) ?? null : null),
    [editId, snapshot],
  );

  const selectableWindows = useMemo(
    () => windows.filter((w) => !w.accountId || (editingAccount && w.accountId === editingAccount.id)),
    [editingAccount, windows],
  );

  const takenNames = useMemo(() => {
    const names = new Set<string>();
    for (const acc of snapshot?.accounts ?? []) {
      if (acc.id !== editingAccount?.id && acc.browser?.name) names.add(acc.browser.name);
    }
    for (const win of snapshot?.windows ?? []) {
      if (win.accountId !== editingAccount?.id && win.profile.name) names.add(win.profile.name);
    }
    return [...names];
  }, [editingAccount?.id, snapshot]);

  const [phase, setPhase] = useState<Phase>("window");
  const [windowBindingMode, setWindowBindingModeState] = useState<WindowBindingMode>("new");
  const [selectedWindowId, setSelectedWindowIdState] = useState<string>("");
  const [existingWindowTouched, setExistingWindowTouched] = useState(false);

  const draft = useBrowserFormDraft({
    initialName: nextWindowName(takenNames),
    takenNames,
    proxies,
  });
  const [accountName, setAccountName] = useState(() => `新账号 ${(snapshot?.accounts.length ?? 0) + 1}`);
  const [accountId, setAccountId] = useState<string | null>(null);
  const [fallbackAccount, setFallbackAccount] = useState<Account | null>(null);
  const [runtime, setRuntime] = useState<ProviderRuntime>(() => defaultProviderRuntime());
  const [submitting, setSubmitting] = useState(false);
  const [launchError, setLaunchError] = useState<string | null>(null);
  const [submitError, setSubmitError] = useState<string | null>(null);
  const [refreshingIdentity, setRefreshingIdentity] = useState(false);
  const [identityStatusMessage, setIdentityStatusMessage] = useState<string | null>(null);
  const waitingTargetId = accountId ?? editingAccount?.id ?? null;

  const refreshOptionsRef = useRef<IdentityRefreshControllerOptions | null>(null);
  refreshOptionsRef.current = {
    run: () => api.refreshAccountsIdentity(),
    onStart: ({ silent }) => {
      if (!silent) {
        setIdentityStatusMessage(null);
      }
    },
    onBusyChange: setRefreshingIdentity,
    onSuccess: (res, { silent }) => {
      setSnapshot(res.snapshot);
      if (!silent) {
        const updated = waitingTargetId ? res.snapshot.accounts.find((a) => a.id === waitingTargetId) : null;
        if (updated?.identity) {
          setIdentityStatusMessage(`已同步登录身份：${updated.identity.label}`);
        } else if (res.unavailable > 0 && res.unavailableReason) {
          setIdentityStatusMessage(`未能验证本机 CLI 状态（${res.unavailableReason}）`);
        } else {
          setIdentityStatusMessage("暂未检测到本机 Claude CLI 登录态；网页端登录不影响本地 CLI 身份。");
        }
      }
    },
    onError: (error, { silent }) => {
      if (!silent) {
        setIdentityStatusMessage(`刷新失败：${errorMessage(error)}`);
      }
    },
  };
  const refreshControllerRef = useRef<ReturnType<typeof createIdentityRefreshController> | null>(null);
  if (!refreshControllerRef.current) {
    refreshControllerRef.current = createIdentityRefreshController(() => refreshOptionsRef.current!);
  }

  const selectedWindow = useMemo(
    () => selectableWindows.find((w) => w.id === selectedWindowId) ?? null,
    [selectableWindows, selectedWindowId],
  );

  const setWindowBindingMode = useCallback(
    (mode: WindowBindingMode) => {
      setWindowBindingModeState(mode);
      setExistingWindowTouched(false);
      if (mode === "existing" && !selectableWindows.some((w) => w.id === selectedWindowId)) {
        setSelectedWindowIdState(selectableWindows[0]?.id ?? "");
      }
    },
    [selectableWindows, selectedWindowId],
  );

  const setSelectedWindowId = useCallback((id: string) => {
    setSelectedWindowIdState(id);
    setExistingWindowTouched(false);
  }, []);

  // Seed defaults or prefill from existing account once snapshot is loaded.
  const [seededFor, setSeededFor] = useState<string | null>(null);
  const seedKey = snapshot ? (editId ?? "__new__") : null;
  const { setProxy: setDraftProxy, setBrowser: setDraftBrowser, setStartupUrlsText: setDraftUrls } = draft;
  useEffect(() => {
    if (!snapshot || !seedKey || seededFor === seedKey || phase !== "window") return;
    setSeededFor(seedKey);
    const currentLinked = editingAccount
      ? snapshot.windows.find((w) => w.accountId === editingAccount.id) ?? null
      : null;
    const firstAvailable = currentLinked ?? snapshot.windows.find((w) => !w.accountId) ?? null;

    if (firstAvailable) {
      setWindowBindingModeState("existing");
      setSelectedWindowIdState(firstAvailable.id);
    } else {
      setWindowBindingModeState("new");
      setSelectedWindowIdState("");
    }

    if (editingAccount) {
      setAccountId(editingAccount.id);
      setFallbackAccount(editingAccount);
      setAccountName(editingAccount.name);
      if (editingAccount.proxy) {
        setDraftProxy(proxyDraftFromConfig(editingAccount.proxy, proxies[0]?.id ?? ""));
      }
      if (editingAccount.browser) {
        setDraftBrowser({
          ...editingAccount.browser,
          disableIpv6: editingAccount.browser.disableIpv6 ?? true,
        });
        setDraftUrls(editingAccount.browser.startupUrls.join("\n") || "https://claude.ai/");
      } else {
        setDraftBrowser(defaultBrowserProfile(nextWindowName(takenNames)));
      }
      setRuntime(editingAccount.runtime ? { ...editingAccount.runtime } : defaultProviderRuntime());
    } else if (!editId) {
      setDraftBrowser((b) => ({ ...b, name: nextWindowName(takenNames) }));
      setAccountName(`新账号 ${snapshot.accounts.length + 1}`);
    }
  }, [editId, editingAccount, phase, proxies, seedKey, seededFor, setDraftBrowser, setDraftProxy, setDraftUrls, snapshot, takenNames]);

  const existingWindowError =
    existingWindowTouched && windowBindingMode === "existing" && !selectedWindow
      ? selectableWindows.length > 0
        ? "请选择一个要关联的浏览器窗口"
        : "当前没有可用的空闲浏览器窗口，请切换为「新建浏览器窗口」"
      : undefined;

  const updateRuntime = useCallback((patch: Partial<ProviderRuntime>) => {
    setRuntime((r) => ({ ...r, ...patch }));
  }, []);

  const goConfirm = useCallback(() => {
    if (windowBindingMode === "existing") {
      if (!selectedWindow) {
        setExistingWindowTouched(true);
        return false;
      }
      setExistingWindowTouched(false);
      setPhase("confirm");
      return true;
    }
    draft.setShowErrors(true);
    if (Object.values(draft.rawErrors).some(Boolean)) {
      focusFirstInvalidControl();
      return false;
    }
    draft.setShowErrors(false);
    setPhase("confirm");
    return true;
  }, [draft, selectedWindow, windowBindingMode]);

  const editWindow = useCallback(
    (mode?: ProxyMode) => {
      if (mode) {
        setWindowBindingModeState("new");
        draft.setProxy((p) => ({ ...p, mode }));
      }
      setPhase("window");
    },
    [draft],
  );

  const launch = useCallback(
    async (id: string) => {
      setSubmitting(true);
      setLaunchError(null);
      try {
        const launched = await api.launchBrowser(id);
        putAccount(launched);
        setFallbackAccount(launched);
        void refreshWindowStatuses();
        setPhase("waiting");
      } catch (error) {
        setLaunchError(errorMessage(error));
        setPhase("failed");
      } finally {
        setSubmitting(false);
      }
    },
    [putAccount, refreshWindowStatuses],
  );

  /** 添加账号: save (create or update) then open the linked browser. */
  const submit = useCallback(async () => {
    if (!accountName.trim()) {
      draft.setShowErrors(true);
      focusFirstInvalidControl();
      return;
    }
    if (windowBindingMode === "existing" && !selectedWindow) {
      setSubmitError("所选浏览器窗口已不可用，请返回上一步重新选择。");
      return;
    }
    setSubmitting(true);
    setSubmitError(null);
    const input =
      windowBindingMode === "existing" && selectedWindow
        ? {
            name: accountName.trim(),
            proxy: selectedWindow.proxy,
            browser: selectedWindow.profile,
            runtime,
            existingWindowId: selectedWindow.id,
          }
        : {
            name: accountName.trim(),
            proxy: toProxyConfig(draft.proxy),
            browser: {
              ...draft.browser,
              name: draft.browser.name.trim(),
              startupUrls: parseUrls(draft.startupUrlsText),
              disableIpv6: draft.browser.disableIpv6 ?? true,
            },
            runtime,
          };
    try {
      const account = accountId ? await api.updateAccount(accountId, input) : await api.createAccount(input);
      putAccount(account);
      setFallbackAccount(account);
      setAccountId(account.id);
      await refresh();
      await launch(account.id);
    } catch (error) {
      setSubmitError(errorMessage(error));
      setSubmitting(false);
    }
  }, [accountId, accountName, draft, launch, putAccount, refresh, runtime, selectedWindow, windowBindingMode]);

  const currentAccount = useMemo(() => {
    const targetId = accountId ?? editingAccount?.id ?? null;
    if (!targetId) return null;
    return snapshot?.accounts.find((a) => a.id === targetId) ?? fallbackAccount ?? editingAccount;
  }, [accountId, editingAccount, fallbackAccount, snapshot?.accounts]);

  const refreshWaitingIdentity = useCallback(
    (options?: { silent?: boolean }) => refreshControllerRef.current!.trigger(options),
    [],
  );

  return {
    phase,
    isEditing: Boolean(editingAccount),
    editingAccountId: editingAccount?.id ?? null,
    editingSource: editingAccount?.source ?? "local",
    currentAccount,
    refreshingIdentity,
    identityStatusMessage,
    refreshWaitingIdentity,
    windows,
    accounts,
    windowStatuses,
    selectableWindows,
    windowBindingMode,
    setWindowBindingMode,
    selectedWindowId,
    setSelectedWindowId,
    selectedWindow,
    existingWindowError,
    proxies: draft.proxies,
    proxy: draft.proxy,
    setProxy: draft.setProxy,
    updateCustom: draft.updateCustom,
    applyPaste: draft.applyPaste,
    browser: draft.browser,
    setBrowser: draft.setBrowser,
    runtime,
    updateRuntime,
    startupUrlsText: draft.startupUrlsText,
    setStartupUrlsText: draft.setStartupUrlsText,
    accountName,
    setAccountName,
    accountNameError: draft.showErrors && !accountName.trim() ? "请填写账号名称" : undefined,
    errors: draft.errors,
    test: draft.test,
    runTest: draft.runTest,
    refresh: draft.refresh,
    refreshIp: draft.refreshIp,
    goConfirm,
    editWindow,
    submit,
    submitting,
    submitError,
    relaunch: () => accountId && void launch(accountId),
    launchError,
    showFailure: () => {
      setLaunchError(null);
      setPhase("failed");
    },
  };
}

export type AddAccountFlow = ReturnType<typeof useAddAccountFlow>;
