import { useCallback, useEffect, useMemo, useState } from "react";
import {
  normalizeCustomProxyForConfig,
  parseUrls,
  proxyDraftFromConfig,
  toProxyConfig,
  useBrowserFormDraft,
} from "@/features/add-account/useBrowserFormDraft";
import { api, errorMessage } from "@/lib/api";
import { defaultBrowserProfile, nextWindowName } from "@/lib/defaults";
import { focusFirstInvalidControl } from "@/lib/keyboard";
import { useAppData } from "@/lib/store";
import type { BrowserWindow, BrowserWindowInput } from "@/lib/types";
import { DEFAULT_WINDOW_GROUP, validateGroupName } from "./windowUtils";

export function useWindowForm(editingWindow?: BrowserWindow | null) {
  const { snapshot, setSnapshot, refreshWindowStatuses } = useAppData();
  const proxies = snapshot?.proxies ?? [];
  const windows = snapshot?.windows ?? [];
  const accounts = snapshot?.accounts ?? [];

  const takenNames = useMemo(
    () =>
      windows
        .filter((w) => w.id !== editingWindow?.id)
        .map((w) => w.profile.name),
    [editingWindow?.id, windows],
  );

  const draft = useBrowserFormDraft({
    initialName: editingWindow?.profile.name ?? nextWindowName(takenNames),
    takenNames,
    proxies,
  });

  const [group, setGroup] = useState(editingWindow?.group ?? DEFAULT_WINDOW_GROUP);
  const [accountId, setAccountId] = useState<string>(editingWindow?.accountId ?? "");
  const [submitting, setSubmitting] = useState(false);
  const [submitError, setSubmitError] = useState<string | null>(null);
  const [seededKey, setSeededKey] = useState<string | null>(null);

  const seedTarget = editingWindow ? `${editingWindow.id}:${editingWindow.createdAt}` : snapshot ? "__new__" : null;
  const { setProxy: setDraftProxy, setBrowser: setDraftBrowser, setStartupUrlsText: setDraftUrls } = draft;

  useEffect(() => {
    if (!snapshot || !seedTarget || seededKey === seedTarget) return;
    setSeededKey(seedTarget);
    if (editingWindow) {
      setGroup(editingWindow.group || DEFAULT_WINDOW_GROUP);
      setAccountId(editingWindow.accountId ?? "");
      setDraftProxy(proxyDraftFromConfig(editingWindow.proxy, proxies[0]?.id ?? ""));
      setDraftBrowser({
        ...editingWindow.profile,
        disableIpv6: editingWindow.profile.disableIpv6 ?? true,
      });
      setDraftUrls(editingWindow.profile.startupUrls.join("\n") || "https://claude.ai/");
    } else {
      setGroup(DEFAULT_WINDOW_GROUP);
      setAccountId("");
      setDraftBrowser(defaultBrowserProfile(nextWindowName(takenNames)));
      setDraftUrls("https://claude.ai/");
    }
  }, [editingWindow, proxies, seedTarget, seededKey, setDraftBrowser, setDraftProxy, setDraftUrls, snapshot, takenNames]);

  const rawGroupError = useMemo(() => validateGroupName(group), [group]);
  const groupError = draft.showErrors ? rawGroupError : undefined;

  const rawAccountError = useMemo(() => {
    if (!accountId) return undefined;
    const conflict = windows.find((w) => w.id !== editingWindow?.id && w.accountId === accountId);
    if (!conflict) return undefined;
    const acc = accounts.find((a) => a.id === accountId);
    return `账号“${acc?.name ?? accountId}”已关联窗口“${conflict.profile.name}”`;
  }, [accountId, accounts, editingWindow?.id, windows]);
  const accountError = draft.showErrors ? rawAccountError : undefined;

  const accountOptions = useMemo(() => {
    const takenMap = new Map<string, string>();
    for (const w of windows) {
      if (w.id !== editingWindow?.id && w.accountId) {
        takenMap.set(w.accountId, w.profile.name);
      }
    }
    return [
      { value: "", label: "不关联账号（独立浏览器环境）" },
      ...accounts.map((acc) => {
        const usedBy = takenMap.get(acc.id);
        return {
          value: acc.id,
          label: usedBy ? `${acc.name}（已关联 ${usedBy}）` : acc.name,
          disabled: Boolean(usedBy),
        };
      }),
    ];
  }, [accounts, editingWindow?.id, windows]);

  const dirty = useMemo(() => {
    if (!editingWindow) return true;
    const currentInput: BrowserWindowInput = {
      group: group.trim() || DEFAULT_WINDOW_GROUP,
      accountId: accountId || null,
      proxy: toProxyConfig(draft.proxy),
      profile: {
        ...draft.browser,
        name: draft.browser.name.trim(),
        startupUrls: parseUrls(draft.startupUrlsText),
        disableIpv6: draft.browser.disableIpv6 ?? true,
      },
    };
    const baselineProxy =
      editingWindow.proxy.mode === "custom" && editingWindow.proxy.custom
        ? {
            mode: "custom" as const,
            custom: normalizeCustomProxyForConfig(editingWindow.proxy.custom),
            poolProxyId: null,
          }
        : editingWindow.proxy;
    const baseline: BrowserWindowInput = {
      group: editingWindow.group.trim() || DEFAULT_WINDOW_GROUP,
      accountId: editingWindow.accountId,
      proxy: baselineProxy,
      profile: {
        ...editingWindow.profile,
        name: editingWindow.profile.name.trim(),
        startupUrls: editingWindow.profile.startupUrls,
        disableIpv6: editingWindow.profile.disableIpv6 ?? true,
      },
    };
    return JSON.stringify(currentInput) !== JSON.stringify(baseline);
  }, [accountId, draft.browser, draft.proxy, draft.startupUrlsText, editingWindow, group]);

  const buildInput = useCallback((): BrowserWindowInput => {
    return {
      group: group.trim() || DEFAULT_WINDOW_GROUP,
      accountId: accountId || null,
      proxy: toProxyConfig(draft.proxy),
      profile: {
        ...draft.browser,
        name: draft.browser.name.trim(),
        startupUrls: parseUrls(draft.startupUrlsText),
        disableIpv6: draft.browser.disableIpv6 ?? true,
      },
    };
  }, [accountId, draft.browser, draft.proxy, draft.startupUrlsText, group]);

  const submitCreate = useCallback(async (): Promise<BrowserWindow | null> => {
    draft.setShowErrors(true);
    setSubmitError(null);
    if (Object.values(draft.rawErrors).some(Boolean) || rawGroupError || rawAccountError) {
      focusFirstInvalidControl();
      return null;
    }
    setSubmitting(true);
    try {
      const prevIds = new Set(windows.map((w) => w.id));
      const next = await api.createWindow(buildInput());
      setSnapshot(next);
      void refreshWindowStatuses();
      return next.windows.find((w) => !prevIds.has(w.id)) ?? next.windows[next.windows.length - 1] ?? null;
    } catch (error) {
      setSubmitError(errorMessage(error));
      return null;
    } finally {
      setSubmitting(false);
    }
  }, [buildInput, draft, rawAccountError, rawGroupError, refreshWindowStatuses, setSnapshot, windows]);

  const submitUpdate = useCallback(async (): Promise<boolean> => {
    if (!editingWindow) return false;
    draft.setShowErrors(true);
    setSubmitError(null);
    if (Object.values(draft.rawErrors).some(Boolean) || rawGroupError || rawAccountError) {
      focusFirstInvalidControl();
      return false;
    }
    setSubmitting(true);
    try {
      const next = await api.updateWindow(editingWindow.id, buildInput());
      setSnapshot(next);
      void refreshWindowStatuses();
      draft.setShowErrors(false);
      return true;
    } catch (error) {
      setSubmitError(errorMessage(error));
      return false;
    } finally {
      setSubmitting(false);
    }
  }, [buildInput, draft, editingWindow, rawAccountError, rawGroupError, refreshWindowStatuses, setSnapshot]);

  return {
    ...draft,
    group,
    setGroup,
    groupError,
    rawGroupError,
    accountId,
    setAccountId,
    accountError,
    accountOptions,
    dirty,
    submitting,
    submitError,
    setSubmitError,
    submitCreate,
    submitUpdate,
  };
}
