import { FolderOpen } from "lucide-react";
import { Button, Card, CardHeader, FormRow, Select, TextInput, type SelectOption } from "@/components/ui";
import { cx } from "@/lib/cx";
import { DEFAULT_WINDOW_GROUP, formatBytes } from "./windowUtils";
import styles from "./WindowForm.module.css";

interface WindowMetaCardProps {
  title: string;
  description: string;
  code: string;
  group: string;
  onGroupChange: (value: string) => void;
  groupError?: string;
  existingGroups: readonly string[];
  groupCounts: ReadonlyMap<string, number>;
  accountId: string;
  onAccountIdChange: (value: string) => void;
  accountOptions: readonly SelectOption[];
  accountError?: string;
  profileDir?: string;
  profileSizeBytes?: number;
  profileExists?: boolean;
  onOpenProfileDir?: () => void;
}

export function WindowMetaCard({
  title,
  description,
  code,
  group,
  onGroupChange,
  groupError,
  existingGroups,
  groupCounts,
  accountId,
  onAccountIdChange,
  accountOptions,
  accountError,
  profileDir,
  profileSizeBytes,
  profileExists,
  onOpenProfileDir,
}: WindowMetaCardProps) {
  const normalizedGroup = group.trim() || DEFAULT_WINDOW_GROUP;
  const activeCount = groupCounts.get(normalizedGroup) ?? 0;

  return (
    <Card className={styles.metaCard}>
      <CardHeader title={title} description={description} />

      <div className={styles.metaGrid}>
        <div>
          <FormRow
            layout="stacked"
            label="环境分组"
            error={groupError}
            hint={
              activeCount > 0
                ? `「${normalizedGroup}」已有 ${activeCount} 个环境，留空则归入默认分组`
                : `将创建或归入「${normalizedGroup}」（支持最多 24 个字符）`
            }
          >
            {(id, describedBy) => (
              <TextInput
                id={id}
                aria-describedby={describedBy}
                maxLength={28}
                placeholder={DEFAULT_WINDOW_GROUP}
                value={group}
                invalid={Boolean(groupError)}
                onChange={(e) => onGroupChange(e.target.value)}
              />
            )}
          </FormRow>

          {existingGroups.length > 0 && (
            <div className={styles.groupSuggestions}>
              <span className={styles.suggestionsLabel}>已有分组：</span>
              {existingGroups.map((item) => (
                <button
                  key={item}
                  type="button"
                  className={cx(styles.suggestionChip, normalizedGroup === item && styles.suggestionChipActive)}
                  onClick={() => onGroupChange(item)}
                >
                  {item}
                </button>
              ))}
            </div>
          )}
        </div>

        <FormRow layout="stacked" label="环境编号" hint="系统自动分配">
          <div className={cx(styles.codeBox, "mono")}>{code}</div>
        </FormRow>

        <FormRow
          layout="stacked"
          label="关联 Claude 账号"
          error={accountError}
          hint="绑定后将在账号管理表同步显示，并共享同一份浏览器配置"
        >
          {(id, describedBy) => (
            <Select
              id={id}
              aria-describedby={describedBy}
              options={accountOptions}
              value={accountId}
              invalid={Boolean(accountError)}
              onValueChange={onAccountIdChange}
            />
          )}
        </FormRow>
      </div>

      {profileDir && (
        <div className={styles.profileBar}>
          <div className={styles.profileInfo}>
            <span className={styles.suggestionsLabel}>Profile 目录：</span>
            <span className={cx(styles.profilePath, "mono")} title={profileDir}>
              {profileDir}
            </span>
            <span className={styles.profileSize}>
              {profileExists ? formatBytes(profileSizeBytes ?? 0) : "尚未创建"}
            </span>
          </div>
          {onOpenProfileDir && (
            <Button size="sm" variant="secondary" icon={<FolderOpen size={14} strokeWidth={1.9} />} onClick={onOpenProfileDir}>
              打开目录
            </Button>
          )}
        </div>
      )}
    </Card>
  );
}
