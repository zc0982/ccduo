import { Switch } from "@base-ui/react/switch";
import styles from "./Toggle.module.css";

export interface ToggleProps {
  checked: boolean;
  onChange: (checked: boolean) => void;
  disabled?: boolean;
  "aria-label"?: string;
  id?: string;
}

export function Toggle({ checked, onChange, disabled, id, ...aria }: ToggleProps) {
  return (
    <Switch.Root
      id={id}
      checked={checked}
      disabled={disabled}
      onCheckedChange={(next) => onChange(next)}
      className={styles.track}
      {...aria}
    >
      <Switch.Thumb className={styles.thumb} />
    </Switch.Root>
  );
}
