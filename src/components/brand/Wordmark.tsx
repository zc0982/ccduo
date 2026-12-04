import { DuoCards } from "./DuoCards";
import styles from "./Wordmark.module.css";

/** 侧栏品牌区：标准竖排（含副标题）或顶栏紧凑文字标识（CC Duo）。 */
export function Wordmark({
  tagline = "Claude Code Companion",
  compact = false,
}: {
  tagline?: string;
  compact?: boolean;
}) {
  if (compact) {
    return (
      <span className={styles.compact}>
        <span className={styles.compactPrimary}>CC</span>
        <span className={styles.compactSecondary}>Duo</span>
      </span>
    );
  }

  return (
    <div className={styles.wordmark}>
      <div className={styles.lockup}>
        <DuoCards size={32} />
        <span className={styles.name}>CCDuo</span>
      </div>
      {tagline && <p className={styles.tagline}>{tagline}</p>}
    </div>
  );
}
