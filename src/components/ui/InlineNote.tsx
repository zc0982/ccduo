import type { ReactNode } from "react";
import { cx } from "@/lib/cx";
import styles from "./InlineNote.module.css";

/** 带图标的单行说明（安全提示、清理警告等）。 */
export function InlineNote({
  icon,
  tone = "muted",
  size = "small",
  role,
  ariaLive,
  children,
  className,
}: {
  icon?: ReactNode;
  tone?: "muted" | "accent" | "danger" | "success";
  size?: "small" | "micro";
  role?: "status" | "alert";
  ariaLive?: "polite" | "assertive";
  children: ReactNode;
  className?: string;
}) {
  return (
    <p
      className={cx(styles.note, styles[tone], styles[size], className)}
      role={role}
      aria-live={ariaLive}
    >
      {icon && <span className={styles.icon}>{icon}</span>}
      <span>{children}</span>
    </p>
  );
}
