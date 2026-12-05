import { errorMessage } from "@/lib/api";
import type { Account, IdentityRefreshResult, RuntimeLaunchInfo } from "@/lib/types";

export const DEFAULT_IDENTITY_REFRESH_THROTTLE_MS = 3000;

export interface RefreshNotice {
  tone: "success" | "accent" | "danger";
  text: string;
}

export function formatRefreshResultNotice(res: IdentityRefreshResult): RefreshNotice {
  if (res.unavailable > 0) {
    const reason = res.unavailableReason ? `（${res.unavailableReason}）` : "";
    return {
      tone: "accent",
      text: `已检查 ${res.checked} 个账号：${res.active} 个已登录，${res.unavailable} 个未能验证${reason}，已保留原有状态。`,
    };
  }
  return {
    tone: "success",
    text: `已同步本机登录状态：${res.checked} 个账号中 ${res.active} 个已登录。`,
  };
}

export function formatRefreshErrorNotice(error: unknown): RefreshNotice {
  return {
    tone: "danger",
    text: `刷新登录状态失败：${errorMessage(error)}`,
  };
}

export interface IdentityRefreshControllerOptions {
  run: () => Promise<IdentityRefreshResult>;
  throttleMs?: number;
  now?: () => number;
  onStart?: (opts: { silent: boolean }) => void;
  onBusyChange?: (busy: boolean) => void;
  onSuccess?: (res: IdentityRefreshResult, opts: { silent: boolean }) => void;
  onError?: (error: unknown, opts: { silent: boolean }) => void;
}

export interface IdentityRefreshController {
  trigger: (opts?: { silent?: boolean }) => Promise<boolean>;
  seedLastRefresh: (timestamp?: number) => void;
  isInFlight: () => boolean;
}

export function createIdentityRefreshController(
  getOptions: () => IdentityRefreshControllerOptions,
): IdentityRefreshController {
  let inFlight = false;
  let lastRefreshAt = 0;

  return {
    seedLastRefresh(timestamp) {
      if (lastRefreshAt === 0) {
        const now = getOptions().now ?? Date.now;
        lastRefreshAt = timestamp ?? now();
      }
    },
    isInFlight() {
      return inFlight;
    },
    async trigger(opts) {
      const currentOpts = getOptions();
      const silent = opts?.silent ?? false;
      const now = currentOpts.now ?? Date.now;
      const throttleMs = currentOpts.throttleMs ?? DEFAULT_IDENTITY_REFRESH_THROTTLE_MS;
      if (inFlight) return false;
      if (silent && now() - lastRefreshAt < throttleMs) return false;

      inFlight = true;
      currentOpts.onStart?.({ silent });
      if (!silent) {
        currentOpts.onBusyChange?.(true);
      }
      try {
        const res = await currentOpts.run();
        getOptions().onSuccess?.(res, { silent });
        return true;
      } catch (error) {
        getOptions().onError?.(error, { silent });
        return false;
      } finally {
        inFlight = false;
        const finishNow = getOptions().now ?? Date.now;
        lastRefreshAt = finishNow();
        if (!silent) {
          getOptions().onBusyChange?.(false);
        }
      }
    },
  };
}

export interface RuntimeLaunchState {
  targetId: string | null;
  runtimeState: { accountId: string; info: RuntimeLaunchInfo } | null;
  loading: boolean;
  error: string | null;
}

export interface RuntimeSwitchControllerOptions {
  load: (accountId: string) => Promise<RuntimeLaunchInfo>;
  onStateChange: (state: RuntimeLaunchState) => void;
  onAccountUpdated?: (account: Account) => void;
}

export interface RuntimeSwitchController {
  select: (accountId: string) => Promise<boolean>;
  toggle: (accountId: string) => Promise<boolean>;
  close: () => void;
  clearIfTarget: (accountId: string) => void;
  getTargetId: () => string | null;
}

export function createRuntimeSwitchController(
  getOptions: () => RuntimeSwitchControllerOptions,
): RuntimeSwitchController {
  let seq = 0;
  let activeTargetId: string | null = null;

  const close = () => {
    seq += 1;
    activeTargetId = null;
    getOptions().onStateChange({
      targetId: null,
      runtimeState: null,
      loading: false,
      error: null,
    });
  };

  const select = async (accountId: string) => {
    const currentSeq = ++seq;
    activeTargetId = accountId;
    getOptions().onStateChange({
      targetId: accountId,
      runtimeState: null,
      loading: true,
      error: null,
    });
    try {
      const info = await getOptions().load(accountId);
      if (currentSeq !== seq || activeTargetId !== accountId) return false;
      getOptions().onStateChange({
        targetId: accountId,
        runtimeState: { accountId, info },
        loading: false,
        error: null,
      });
      if (info.updatedAccount) {
        getOptions().onAccountUpdated?.(info.updatedAccount);
      }
      return true;
    } catch (error) {
      if (currentSeq !== seq || activeTargetId !== accountId) return false;
      getOptions().onStateChange({
        targetId: accountId,
        runtimeState: null,
        loading: false,
        error: errorMessage(error),
      });
      return false;
    }
  };

  return {
    select,
    async toggle(accountId) {
      if (activeTargetId === accountId) {
        close();
        return false;
      }
      return select(accountId);
    },
    close,
    clearIfTarget(accountId) {
      if (activeTargetId === accountId) {
        close();
      }
    },
    getTargetId() {
      return activeTargetId;
    },
  };
}
