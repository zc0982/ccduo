import { useMemo } from "react";
import { Select as BaseSelect } from "@base-ui/react/select";
import { Check, ChevronDown } from "lucide-react";
import { cx } from "@/lib/cx";
import styles from "./Select.module.css";

export const EMPTY_SELECT_SENTINEL = "__ccduo_empty__";

export function encodeSelectValue(
  value: string | null | undefined,
  hasEmptyOption: boolean,
): string | null {
  if (value === undefined || value === null) return null;
  if (value === "") return hasEmptyOption ? EMPTY_SELECT_SENTINEL : null;
  return value;
}

export function decodeSelectValue(raw: string | null): string {
  if (raw === null || raw === EMPTY_SELECT_SENTINEL) return "";
  return raw;
}

export interface SelectOption {
  value: string;
  label: string;
  disabled?: boolean;
}

export interface SelectChangeEvent {
  target: { value: string };
  currentTarget: { value: string };
}

export interface SelectProps {
  id?: string;
  size?: "md" | "lg";
  invalid?: boolean;
  mono?: boolean;
  disabled?: boolean;
  options: readonly SelectOption[];
  placeholder?: string;
  value?: string | null;
  defaultValue?: string;
  onChange?: (event: SelectChangeEvent) => void;
  onValueChange?: (value: string) => void;
  className?: string;
  wrapperClassName?: string;
  "aria-label"?: string;
  "aria-labelledby"?: string;
  "aria-describedby"?: string;
}

export function Select({
  id,
  size = "md",
  invalid,
  mono,
  disabled,
  options,
  placeholder,
  value,
  defaultValue,
  onChange,
  onValueChange,
  className,
  wrapperClassName,
  "aria-label": ariaLabel,
  "aria-labelledby": ariaLabelledBy,
  "aria-describedby": ariaDescribedBy,
}: SelectProps) {
  const hasEmptyOption = useMemo(() => options.some((o) => o.value === ""), [options]);

  const encodedItems = useMemo(
    () =>
      options.map((o) => ({
        value: o.value === "" ? EMPTY_SELECT_SENTINEL : o.value,
        label: o.label,
        disabled: o.disabled,
      })),
    [options],
  );

  const controlled = value !== undefined;
  const encodedValue = controlled ? encodeSelectValue(value, hasEmptyOption) : undefined;
  const encodedDefault =
    !controlled && defaultValue !== undefined
      ? encodeSelectValue(defaultValue, hasEmptyOption) ?? undefined
      : undefined;

  const handleValueChange = (raw: string | null) => {
    const next = decodeSelectValue(raw);
    onValueChange?.(next);
    onChange?.({ target: { value: next }, currentTarget: { value: next } });
  };

  return (
    <BaseSelect.Root
      items={encodedItems}
      value={encodedValue}
      defaultValue={encodedDefault}
      disabled={disabled}
      onValueChange={handleValueChange}
    >
      <BaseSelect.Trigger
        id={id}
        aria-label={ariaLabel}
        aria-labelledby={ariaLabelledBy}
        aria-describedby={ariaDescribedBy}
        aria-invalid={invalid || undefined}
        className={cx(
          styles.trigger,
          styles[size],
          invalid && styles.invalid,
          mono && styles.mono,
          className,
          wrapperClassName,
        )}
      >
        <BaseSelect.Value className={styles.value} placeholder={placeholder} />
        <BaseSelect.Icon className={styles.chevron}>
          <ChevronDown size={16} strokeWidth={2} aria-hidden />
        </BaseSelect.Icon>
      </BaseSelect.Trigger>

      <BaseSelect.Portal>
        <BaseSelect.Positioner side="bottom" align="start" sideOffset={6} alignItemWithTrigger={false} className={styles.positioner}>
          <BaseSelect.Popup className={styles.popup}>
            <BaseSelect.List className={styles.list}>
              {encodedItems.map((item) => (
                <BaseSelect.Item
                  key={item.value}
                  value={item.value}
                  disabled={item.disabled}
                  className={cx(styles.item, mono && styles.mono)}
                >
                  <BaseSelect.ItemText className={styles.itemText}>{item.label}</BaseSelect.ItemText>
                  <BaseSelect.ItemIndicator className={styles.indicator}>
                    <Check size={14} strokeWidth={2.2} aria-hidden />
                  </BaseSelect.ItemIndicator>
                </BaseSelect.Item>
              ))}
            </BaseSelect.List>
          </BaseSelect.Popup>
        </BaseSelect.Positioner>
      </BaseSelect.Portal>
    </BaseSelect.Root>
  );
}
