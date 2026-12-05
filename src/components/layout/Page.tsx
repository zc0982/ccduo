import { Fragment, useEffect, type ReactNode } from "react";
import { PanelLeftOpen } from "lucide-react";
import { Link } from "react-router-dom";
import { Wordmark } from "@/components/brand/Wordmark";
import { Tooltip } from "@/components/ui";
import { isTauri } from "@/lib/api";
import { cx } from "@/lib/cx";
import { hostOs } from "@/lib/defaults";
import { sidebarShortcutLabel, useSidebar } from "./SidebarContext";
import styles from "./Page.module.css";

export interface Crumb {
  label: string;
  to?: string;
}

export interface PageProps {
  crumbs: Crumb[];
  title: ReactNode;
  subtitle?: ReactNode;
  actions?: ReactNode;
  /** Bottom bar: note on the left, actions on the right. */
  footer?: { note?: ReactNode; actions?: ReactNode; divider?: boolean };
  children: ReactNode;
  className?: string;
}

export function formatDocumentTitle(title: ReactNode, crumbs: readonly Crumb[]): string {
  if (typeof title === "string" && title.trim()) {
    return `${title.trim()} · CCDuo`;
  }
  const last = crumbs.at(-1)?.label?.trim();
  return last ? `${last} · CCDuo` : "CCDuo";
}

/** Page frame: top bar with breadcrumbs, page header, scrollable body and footer bar. */
export function Page({ crumbs, title, subtitle, actions, footer, children, className }: PageProps) {
  const { open, toggleSidebar } = useSidebar();
  const needsMacTrafficInset = !open && isTauri && hostOs() === "macos";
  const shortcut = sidebarShortcutLabel();

  useEffect(() => {
    document.title = formatDocumentTitle(title, crumbs);
  }, [title, crumbs]);

  return (
    <div className={styles.frame}>
      <header className={cx(styles.topbar, !open && styles.topbarCollapsed, needsMacTrafficInset && styles.topbarMacInset)}>
        <div className={styles.topbarLeft}>
          {!open && (
            <>
              <div className={styles.topbarBrandGroup}>
                <Tooltip content="展开侧边栏" shortcut={shortcut} side="bottom">
                  <button
                    type="button"
                    data-sidebar-trigger="topbar"
                    className={styles.expandBtn}
                    onClick={toggleSidebar}
                    aria-label="展开侧边栏"
                  >
                    <PanelLeftOpen size={16} strokeWidth={1.7} aria-hidden />
                  </button>
                </Tooltip>
                <Link to="/workspace" className={styles.brandLink} aria-label="CCDuo 首页">
                  <Wordmark compact />
                </Link>
              </div>
              <span className={styles.topbarSep} aria-hidden />
            </>
          )}
          <nav aria-label="面包屑" className={styles.crumbs}>
            {crumbs.map((crumb, index) => {
              const last = index === crumbs.length - 1;
              return (
                <Fragment key={crumb.label}>
                  {index > 0 && (
                    <span className={styles.sep} aria-hidden>
                      /
                    </span>
                  )}
                  {crumb.to && !last ? (
                    <Link to={crumb.to} className={styles.crumb}>
                      {crumb.label}
                    </Link>
                  ) : (
                    <span className={cx(styles.crumb, last && styles.current)} aria-current={last ? "page" : undefined}>
                      {crumb.label}
                    </span>
                  )}
                </Fragment>
              );
            })}
          </nav>
        </div>

        <div className={styles.dragSpacer} data-tauri-drag-region />

        <Tooltip content={isTauri ? "CCDuo 桌面端（本机数据）" : "浏览器预览（内置演示数据）"} side="bottom">
          <span className={styles.env}>
            <span className={cx(styles.envDot, isTauri ? styles.envLocal : styles.envPreview)} aria-hidden />
            {isTauri ? "本机环境" : "预览环境"}
          </span>
        </Tooltip>
      </header>

      <div className={styles.scroll}>
        <div className={cx(styles.page, className)}>
          <div className={styles.header}>
            <div className={styles.headings}>
              <h1 className={styles.title}>{title}</h1>
              {subtitle && <p className={styles.subtitle}>{subtitle}</p>}
            </div>
            {actions && <div className={styles.actions}>{actions}</div>}
          </div>

          <div className={styles.body}>{children}</div>

          {footer && (
            <footer className={cx(styles.footer, footer.divider && styles.footerDivider)}>
              <p className={styles.footerNote}>{footer.note}</p>
              {footer.actions && <div className={styles.footerActions}>{footer.actions}</div>}
            </footer>
          )}
        </div>
      </div>
    </div>
  );
}
