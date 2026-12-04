import { createContext, useCallback, useContext, useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { hostOs } from "@/lib/defaults";

export const SIDEBAR_OPEN_KEY = "ccduo:sidebar-open";
export const SIDEBAR_WIDTH_KEY = "ccduo:sidebar-width:v2";
export const DEFAULT_SIDEBAR_WIDTH = 180;
export const MIN_SIDEBAR_WIDTH = 172;
export const MAX_SIDEBAR_WIDTH = 280;
export const COLLAPSE_DRAG_THRESHOLD = 100;

export function clampSidebarWidth(width: number): number {
  if (!Number.isFinite(width)) return DEFAULT_SIDEBAR_WIDTH;
  return Math.min(MAX_SIDEBAR_WIDTH, Math.max(MIN_SIDEBAR_WIDTH, Math.round(width)));
}

export function shouldCollapseOnDrag(rawClientX: number): boolean {
  return Number.isFinite(rawClientX) && rawClientX < COLLAPSE_DRAG_THRESHOLD;
}

export function readPersistedSidebarOpen(storage?: Pick<Storage, "getItem"> | null): boolean {
  try {
    const store = storage === undefined ? (typeof localStorage !== "undefined" ? localStorage : null) : storage;
    return store?.getItem(SIDEBAR_OPEN_KEY) !== "false";
  } catch {
    return true;
  }
}

export function readPersistedSidebarWidth(storage?: Pick<Storage, "getItem"> | null): number {
  try {
    const store = storage === undefined ? (typeof localStorage !== "undefined" ? localStorage : null) : storage;
    const raw = store?.getItem(SIDEBAR_WIDTH_KEY);
    if (!raw) return DEFAULT_SIDEBAR_WIDTH;
    return clampSidebarWidth(Number(raw));
  } catch {
    return DEFAULT_SIDEBAR_WIDTH;
  }
}

function writeStorage(key: string, value: string): void {
  try {
    if (typeof localStorage !== "undefined") {
      localStorage.setItem(key, value);
    }
  } catch {
    /* storage unavailable */
  }
}

export function sidebarShortcutLabel(): string {
  if (typeof navigator !== "undefined" && hostOs() === "macos") {
    return "⌘B";
  }
  return "Ctrl+B";
}

export interface SidebarState {
  open: boolean;
  width: number;
  isDragging: boolean;
  previewCollapsed: boolean;
  setOpen: (next: boolean) => void;
  toggleSidebar: () => void;
  setWidth: (next: number) => void;
  resetWidth: () => void;
  setDragging: (dragging: boolean) => void;
  setPreviewCollapsed: (collapsed: boolean) => void;
}

const SidebarContext = createContext<SidebarState | null>(null);

export function SidebarProvider({ children }: { children: ReactNode }) {
  const [open, setOpenState] = useState<boolean>(() => readPersistedSidebarOpen());
  const [width, setWidthState] = useState<number>(() => readPersistedSidebarWidth());
  const [isDragging, setDragging] = useState(false);
  const [previewCollapsed, setPreviewCollapsed] = useState(false);
  const restoreFocusRef = useRef(false);

  const setOpen = useCallback((next: boolean) => {
    setOpenState((prev) => {
      if (prev && !next && typeof document !== "undefined") {
        const active = document.activeElement;
        if (active instanceof HTMLElement && active.closest('[data-sidebar-root="true"]')) {
          restoreFocusRef.current = true;
        }
      }
      if (prev !== next) {
        writeStorage(SIDEBAR_OPEN_KEY, String(next));
      }
      return next;
    });
  }, []);

  const toggleSidebar = useCallback(() => {
    setOpenState((prev) => {
      const next = !prev;
      if (prev && !next && typeof document !== "undefined") {
        const active = document.activeElement;
        if (active instanceof HTMLElement && active.closest('[data-sidebar-root="true"]')) {
          restoreFocusRef.current = true;
        }
      }
      writeStorage(SIDEBAR_OPEN_KEY, String(next));
      return next;
    });
  }, []);

  const setWidth = useCallback((next: number) => {
    const clamped = clampSidebarWidth(next);
    setWidthState(clamped);
    writeStorage(SIDEBAR_WIDTH_KEY, String(clamped));
  }, []);

  const resetWidth = useCallback(() => {
    setWidth(DEFAULT_SIDEBAR_WIDTH);
  }, [setWidth]);

  useEffect(() => {
    if (open || !restoreFocusRef.current || typeof document === "undefined") return;
    restoreFocusRef.current = false;
    const frame = requestAnimationFrame(() => {
      document.querySelector<HTMLElement>('[data-sidebar-trigger="topbar"]')?.focus({ preventScroll: true });
    });
    return () => cancelAnimationFrame(frame);
  }, [open]);

  useEffect(() => {
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.defaultPrevented || event.isComposing) return;
      if (!(event.metaKey || event.ctrlKey) || event.altKey || event.shiftKey) return;
      if (event.key.toLowerCase() !== "b") return;
      event.preventDefault();
      event.stopPropagation();
      toggleSidebar();
    };
    window.addEventListener("keydown", onKeyDown, true);
    return () => window.removeEventListener("keydown", onKeyDown, true);
  }, [toggleSidebar]);

  const value = useMemo<SidebarState>(
    () => ({
      open,
      width,
      isDragging,
      previewCollapsed,
      setOpen,
      toggleSidebar,
      setWidth,
      resetWidth,
      setDragging,
      setPreviewCollapsed,
    }),
    [open, width, isDragging, previewCollapsed, setOpen, toggleSidebar, setWidth, resetWidth],
  );

  return <SidebarContext.Provider value={value}>{children}</SidebarContext.Provider>;
}

export function useSidebar(): SidebarState {
  const ctx = useContext(SidebarContext);
  if (!ctx) throw new Error("useSidebar must be used inside <SidebarProvider>");
  return ctx;
}
