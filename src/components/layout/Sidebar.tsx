import { useEffect, useRef, type PointerEvent as ReactPointerEvent } from "react";
import type { LucideIcon } from "lucide-react";
import { CircleHelp, Folder, Globe, Monitor, Network, PanelLeftClose, PanelsTopLeft, UserRound } from "lucide-react";
import { Link, NavLink } from "react-router-dom";
import { Wordmark } from "@/components/brand/Wordmark";
import { Tooltip } from "@/components/ui";
import { isTauri } from "@/lib/api";
import { cx } from "@/lib/cx";
import { hostOs } from "@/lib/defaults";
import {
  clampSidebarWidth,
  shouldCollapseOnDrag,
  sidebarShortcutLabel,
  useSidebar,
} from "./SidebarContext";
import styles from "./Sidebar.module.css";

interface NavItem {
  to: string;
  label: string;
  icon: LucideIcon;
}

const ENVIRONMENT: NavItem[] = [
  { to: "/accounts", label: "账号管理", icon: UserRound },
  { to: "/proxies", label: "代理池管理", icon: Network },
  { to: "/network", label: "网络环境", icon: Globe },
  { to: "/windows", label: "浏览器窗口", icon: PanelsTopLeft },
  { to: "/system", label: "系统环境", icon: Monitor },
];

const GENERAL: NavItem[] = [
  { to: "/workspace", label: "工作区", icon: Folder },
  { to: "/help", label: "使用说明", icon: CircleHelp },
];

function NavList({ items }: { items: NavItem[] }) {
  return (
    <ul className={styles.list}>
      {items.map(({ to, label, icon: Icon }) => (
        <li key={to}>
          <NavLink to={to} className={({ isActive }) => cx(styles.item, isActive && styles.active)}>
            <Icon className={styles.icon} size={17} strokeWidth={1.6} aria-hidden />
            <span>{label}</span>
          </NavLink>
        </li>
      ))}
    </ul>
  );
}

export function Sidebar() {
  const {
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
  } = useSidebar();

  const asideRef = useRef<HTMLElement>(null);
  const dragRef = useRef<{
    active: boolean;
    pointerId: number;
    startX: number;
    initialWidth: number;
    moved: boolean;
    previewCollapsed: boolean;
  }>({
    active: false,
    pointerId: -1,
    startX: 0,
    initialWidth: width,
    moved: false,
    previewCollapsed: false,
  });

  const restoreDragRef = useRef<{ active: boolean; pointerId: number; startX: number; swiped: boolean }>({
    active: false,
    pointerId: -1,
    startX: 0,
    swiped: false,
  });

  useEffect(() => {
    const el = asideRef.current as (HTMLElement & { inert: boolean }) | null;
    if (el) {
      el.inert = !open;
    }
  }, [open]);

  const effectiveOpen = open && !previewCollapsed;
  const hasMacTrafficLights = isTauri && hostOs() === "macos";
  const shortcut = sidebarShortcutLabel();

  const onRailPointerDown = (e: ReactPointerEvent<HTMLDivElement>) => {
    if (e.button !== 0 || !open) return;
    e.preventDefault();
    e.currentTarget.setPointerCapture(e.pointerId);
    dragRef.current = {
      active: true,
      pointerId: e.pointerId,
      startX: e.clientX,
      initialWidth: width,
      moved: false,
      previewCollapsed: false,
    };
    setDragging(true);
  };

  const onRailPointerMove = (e: ReactPointerEvent<HTMLDivElement>) => {
    const drag = dragRef.current;
    if (!drag.active || e.pointerId !== drag.pointerId) return;
    if (!drag.moved && Math.abs(e.clientX - drag.startX) >= 3) {
      drag.moved = true;
    }
    if (!drag.moved) return;

    if (shouldCollapseOnDrag(e.clientX)) {
      if (!drag.previewCollapsed) {
        drag.previewCollapsed = true;
        setPreviewCollapsed(true);
      }
      return;
    }

    if (drag.previewCollapsed) {
      drag.previewCollapsed = false;
      setPreviewCollapsed(false);
    }
    setWidth(clampSidebarWidth(e.clientX));
  };

  const finishRailDrag = (e: ReactPointerEvent<HTMLDivElement>, cancelled: boolean) => {
    const drag = dragRef.current;
    if (!drag.active || e.pointerId !== drag.pointerId) return;
    drag.active = false;
    if (e.currentTarget.hasPointerCapture(e.pointerId)) {
      e.currentTarget.releasePointerCapture(e.pointerId);
    }
    setDragging(false);
    setPreviewCollapsed(false);

    if (cancelled) {
      setWidth(drag.initialWidth);
      return;
    }
    if (drag.moved && drag.previewCollapsed) {
      setWidth(drag.initialWidth);
      setOpen(false);
    }
  };

  const onRestorePointerDown = (e: ReactPointerEvent<HTMLButtonElement>) => {
    if (e.button !== 0) return;
    e.currentTarget.setPointerCapture(e.pointerId);
    restoreDragRef.current = { active: true, pointerId: e.pointerId, startX: e.clientX, swiped: false };
  };

  const onRestorePointerMove = (e: ReactPointerEvent<HTMLButtonElement>) => {
    const drag = restoreDragRef.current;
    if (!drag.active || e.pointerId !== drag.pointerId) return;
    if (!drag.swiped && e.clientX - drag.startX >= 24) {
      drag.swiped = true;
      drag.active = false;
      if (e.currentTarget.hasPointerCapture(e.pointerId)) {
        e.currentTarget.releasePointerCapture(e.pointerId);
      }
      setOpen(true);
    }
  };

  const onRestorePointerEnd = (e: ReactPointerEvent<HTMLButtonElement>) => {
    const drag = restoreDragRef.current;
    if (!drag.active || e.pointerId !== drag.pointerId) return;
    drag.active = false;
    if (e.currentTarget.hasPointerCapture(e.pointerId)) {
      e.currentTarget.releasePointerCapture(e.pointerId);
    }
  };

  return (
    <>
      <div
        className={styles.wrapper}
        data-sidebar-root="true"
        data-state={effectiveOpen ? "expanded" : "collapsed"}
        data-dragging={isDragging ? "true" : undefined}
      >
        <div className={styles.gap} aria-hidden />
        <aside ref={asideRef} className={styles.sidebar} aria-hidden={!open} aria-label="主侧边栏">
          {/* macOS draws native traffic lights here in Tauri (titleBarStyle: Overlay). */}
          <div className={cx(styles.titlebar, hasMacTrafficLights && styles.titlebarMacInset)}>
            {!isTauri && (
              <span className={styles.lights} aria-hidden>
                <i />
                <i />
                <i />
              </span>
            )}
            <Tooltip content="收起侧边栏" shortcut={shortcut} side="bottom">
              <button
                type="button"
                className={styles.collapseBtn}
                onClick={toggleSidebar}
                aria-label="收起侧边栏"
              >
                <PanelLeftClose size={16} strokeWidth={1.7} aria-hidden />
              </button>
            </Tooltip>
            <Link to="/workspace" className={styles.brandLink} aria-label="CCDuo 首页">
              <Wordmark compact />
            </Link>
            <div className={styles.dragSpacer} data-tauri-drag-region />
          </div>

          <nav className={styles.nav} aria-label="主导航">
            <p className={styles.sectionLabel}>环境管理</p>
            <NavList items={ENVIRONMENT} />
            <div className={cx(styles.divider, styles.dividerGap)} />
            <NavList items={GENERAL} />
          </nav>

          <footer className={styles.footer}>
            <div className={styles.workspace}>
              <p className={styles.workspaceName}>
                <Folder size={18} strokeWidth={1.6} aria-hidden />
                个人工作区
              </p>
              <p className={styles.meta}>本地保存 · 始终保留</p>
            </div>
            <NavLink to="/design" className={styles.meta}>
              CCDuo&nbsp;&nbsp;/&nbsp;&nbsp;Desktop
            </NavLink>
          </footer>

          {open && (
            <div
              role="separator"
              aria-orientation="vertical"
              aria-label="调整侧边栏宽度（双击恢复默认）"
              className={cx(styles.rail, isDragging && styles.railActive)}
              title="拖拽调整宽度 · 拉窄自动收起 · 双击恢复默认"
              onPointerDown={onRailPointerDown}
              onPointerMove={onRailPointerMove}
              onPointerUp={(e) => finishRailDrag(e, false)}
              onPointerCancel={(e) => finishRailDrag(e, true)}
              onDoubleClick={resetWidth}
            />
          )}
        </aside>
      </div>

      {!open && (
        <div className={styles.restoreEdge}>
          <Tooltip content="展开侧边栏" shortcut={shortcut} side="right">
            <button
              type="button"
              tabIndex={-1}
              className={styles.restoreHandle}
              aria-label="展开侧边栏"
              onPointerDown={onRestorePointerDown}
              onPointerMove={onRestorePointerMove}
              onPointerUp={onRestorePointerEnd}
              onPointerCancel={onRestorePointerEnd}
              onClick={() => {
                if (restoreDragRef.current.swiped) {
                  restoreDragRef.current.swiped = false;
                  return;
                }
                setOpen(true);
              }}
            />
          </Tooltip>
        </div>
      )}
    </>
  );
}
