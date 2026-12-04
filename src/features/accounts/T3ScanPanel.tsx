import { useEffect, useState } from "react";
import { RefreshCw, ScanSearch, X } from "lucide-react";
import { Badge, Button, Card, CardHeader, InlineNote, Spinner } from "@/components/ui";
import { modelLabel } from "@/lib/defaults";
import { cx } from "@/lib/cx";
import type { T3DiscoveredInstance } from "@/lib/types";
import styles from "./T3ScanPanel.module.css";

export function T3ScanPanel({
  instances,
  rootPath,
  loading,
  importing,
  error,
  onRescan,
  onImport,
  onClose,
}: {
  instances: readonly T3DiscoveredInstance[];
  rootPath: string | null;
  loading: boolean;
  importing: boolean;
  error: string | null;
  onRescan: () => void;
  onImport: (instanceIds: string[]) => void;
  onClose: () => void;
}) {
  const [selected, setSelected] = useState<string[]>([]);

  useEffect(() => {
    setSelected(instances.filter((i) => !i.alreadyImported).map((i) => i.instanceId));
  }, [instances]);

  const toggle = (id: string) => {
    setSelected((prev) => (prev.includes(id) ? prev.filter((x) => x !== id) : [...prev, id]));
  };

  const unimportedCount = instances.filter((i) => !i.alreadyImported).length;

  return (
    <Card className={styles.panel} aria-label="T3 Code Claude 实例扫描">
      <CardHeader
        title={
          <span className={styles.titleRow}>
            <ScanSearch size={18} strokeWidth={1.8} className={styles.titleIcon} aria-hidden />
            本机 T3 Code Claude 实例
          </span>
        }
        description={
          rootPath ? (
            <>
              只读扫描目录：<span className="mono">{rootPath}</span>（不会修改 T3 Code 配置）
            </>
          ) : (
            "仅只读扫描本机 T3 Code 配置目录（macOS ~/.t3 / Windows %USERPROFILE%\\.t3），不会修改原配置。"
          )
        }
        aside={
          <div className={styles.headerActions}>
            <Button size="sm" variant="ghost" icon={<RefreshCw size={14} strokeWidth={2} />} loading={loading} onClick={onRescan}>
              重新扫描
            </Button>
            <Button size="sm" variant="ghost" iconOnly aria-label="关闭扫描面板" icon={<X size={16} strokeWidth={2} />} onClick={onClose} />
          </div>
        }
      />

      {error && (
        <InlineNote tone="danger" className={styles.error}>
          扫描失败：{error}
        </InlineNote>
      )}

      {loading ? (
        <div className={styles.loading}>
          <Spinner label="正在扫描 T3 Code 实例…" />
        </div>
      ) : instances.length === 0 ? (
        <div className={styles.empty}>
          <p className={styles.emptyTitle}>未发现可导入的 T3 Code Claude 实例</p>
          <p className={styles.emptyHint}>
            请确认本机已运行过 T3 Code 并在 <span className="mono">userdata/settings.json</span> 中配置了{" "}
            <span className="mono">claudeAgent</span> 实例。
          </p>
        </div>
      ) : (
        <ul className={styles.list}>
          {instances.map((inst) => {
            const checked = inst.alreadyImported || selected.includes(inst.instanceId);
            return (
              <li key={inst.instanceId} className={cx(styles.item, inst.alreadyImported && styles.imported)}>
                <label className={styles.checkWrap}>
                  <input
                    type="checkbox"
                    className={styles.checkbox}
                    checked={checked}
                    disabled={inst.alreadyImported || importing}
                    onChange={() => toggle(inst.instanceId)}
                  />
                  <div className={styles.itemBody}>
                    <div className={styles.itemTop}>
                      <span className={styles.displayName}>{inst.displayName}</span>
                      <span className={cx("mono", styles.instanceId)}>{inst.instanceId}</span>
                      <div className={styles.badges}>
                        {inst.alreadyImported ? (
                          <Badge tone="success">已导入</Badge>
                        ) : inst.enabled ? (
                          <Badge tone="accent">已启用</Badge>
                        ) : (
                          <Badge tone="neutral">已禁用</Badge>
                        )}
                        {inst.version && <Badge tone="neutral">v{inst.version}</Badge>}
                      </div>
                    </div>
                    <div className={styles.itemMeta}>
                      <span>模型：{modelLabel(inst.defaultModel)}</span>
                      <span>状态：{inst.status ?? (inst.installed ? "已安装" : "未探测")}</span>
                      {inst.configDir && (
                        <span className="mono" title={inst.configDir}>
                          目录：{inst.configDir}
                        </span>
                      )}
                    </div>
                  </div>
                </label>
              </li>
            );
          })}
        </ul>
      )}

      <footer className={styles.footer}>
        <span className={styles.footerHint}>
          {unimportedCount > 0
            ? `已选择 ${selected.length} / ${unimportedCount} 个未导入实例，导入后可继续绑定独立浏览器与代理。`
            : "当前发现的 T3 Code 实例均已导入到 CCDuo。"}
        </span>
        <div className={styles.footerActions}>
          <Button size="sm" onClick={onClose}>
            收起
          </Button>
          <Button
            size="sm"
            variant="primary"
            loading={importing}
            disabled={loading || selected.length === 0}
            onClick={() => onImport(selected)}
          >
            导入选中实例{selected.length > 0 ? ` (${selected.length})` : ""}
          </Button>
        </div>
      </footer>
    </Card>
  );
}
