import { createContext, useCallback, useContext, useEffect, useMemo, useState, type ReactNode } from "react";
import { api, errorMessage } from "./api";
import { applyT3Typography } from "./typography";
import type { Account, AppSnapshot, WindowExitCheck, WindowRuntimeState } from "./types";

interface AppData {
  snapshot: AppSnapshot | null;
  loadError: string | null;
  currentAccount: Account | null;
  windowStatuses: Record<string, WindowRuntimeState>;
  refresh: () => Promise<void>;
  refreshWindowStatuses: () => Promise<void>;
  setSnapshot: (next: AppSnapshot) => void;
  /** Replace or append one account without refetching. */
  putAccount: (account: Account) => void;
  putWindowStatus: (status: WindowRuntimeState) => void;
  putWindowCheck: (windowId: string, check: WindowExitCheck) => void;
}

const AppDataContext = createContext<AppData | null>(null);

export function AppDataProvider({ children }: { children: ReactNode }) {
  const [snapshot, setSnapshot] = useState<AppSnapshot | null>(null);
  const [loadError, setLoadError] = useState<string | null>(null);
  const [windowStatuses, setWindowStatuses] = useState<Record<string, WindowRuntimeState>>({});

  const refreshWindowStatuses = useCallback(async () => {
    try {
      const list = await api.windowStatuses();
      setWindowStatuses(Object.fromEntries(list.map((item) => [item.windowId, item])));
    } catch {
      /* ignore background status refresh failures */
    }
  }, []);

  const refresh = useCallback(async () => {
    try {
      setSnapshot(await api.snapshot());
      setLoadError(null);
      void refreshWindowStatuses();
    } catch (error) {
      setLoadError(errorMessage(error));
    }
  }, [refreshWindowStatuses]);

  useEffect(() => {
    void refresh();
    void api.getT3Typography().then(applyT3Typography).catch(() => undefined);
  }, [refresh]);

  const putAccount = useCallback((account: Account) => {
    setSnapshot((prev) => {
      if (!prev) return prev;
      const exists = prev.accounts.some((a) => a.id === account.id);
      return {
        ...prev,
        accounts: exists ? prev.accounts.map((a) => (a.id === account.id ? account : a)) : [...prev.accounts, account],
      };
    });
  }, []);

  const putWindowStatus = useCallback((status: WindowRuntimeState) => {
    setWindowStatuses((prev) => ({ ...prev, [status.windowId]: status }));
  }, []);

  const putWindowCheck = useCallback((windowId: string, check: WindowExitCheck) => {
    setSnapshot((prev) => {
      if (!prev) return prev;
      return {
        ...prev,
        windows: prev.windows.map((w) => (w.id === windowId ? { ...w, lastCheck: check } : w)),
      };
    });
  }, []);

  const value = useMemo<AppData>(
    () => ({
      snapshot,
      loadError,
      currentAccount: snapshot?.accounts.find((a) => a.id === snapshot.currentAccountId) ?? null,
      windowStatuses,
      refresh,
      refreshWindowStatuses,
      setSnapshot,
      putAccount,
      putWindowStatus,
      putWindowCheck,
    }),
    [
      snapshot,
      loadError,
      windowStatuses,
      refresh,
      refreshWindowStatuses,
      putAccount,
      putWindowStatus,
      putWindowCheck,
    ],
  );

  return <AppDataContext.Provider value={value}>{children}</AppDataContext.Provider>;
}

export function useAppData(): AppData {
  const ctx = useContext(AppDataContext);
  if (!ctx) throw new Error("useAppData must be used inside <AppDataProvider>");
  return ctx;
}
