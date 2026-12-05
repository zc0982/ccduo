import { forwardRef, type InputHTMLAttributes, type ReactNode, type TextareaHTMLAttributes } from "react";
import { cx } from "@/lib/cx";
import styles from "./Field.module.css";

export { Select, type SelectChangeEvent, type SelectOption, type SelectProps } from "./Select";

type FieldSize = "md" | "lg";

interface FieldStyleProps {
  size?: FieldSize;
  invalid?: boolean;
  mono?: boolean;
}

export type TextInputProps = Omit<InputHTMLAttributes<HTMLInputElement>, "size"> & FieldStyleProps;

export const TextInput = forwardRef<HTMLInputElement, TextInputProps>(function TextInput(
  { size = "md", invalid, mono, className, autoComplete = "off", ...rest },
  ref,
) {
  return (
    <input
      ref={ref}
      className={cx(styles.field, styles[size], invalid && styles.invalid, mono && styles.mono, className)}
      aria-invalid={invalid || undefined}
      spellCheck={false}
      autoComplete={autoComplete}
      {...rest}
    />
  );
});

export type TextAreaProps = TextareaHTMLAttributes<HTMLTextAreaElement> & Omit<FieldStyleProps, "size">;

export const TextArea = forwardRef<HTMLTextAreaElement, TextAreaProps>(function TextArea(
  { invalid, mono, className, rows = 2, ...rest },
  ref,
) {
  return (
    <textarea
      ref={ref}
      rows={rows}
      className={cx(styles.field, styles.textarea, invalid && styles.invalid, mono && styles.mono, className)}
      aria-invalid={invalid || undefined}
      spellCheck={false}
      {...rest}
    />
  );
});

/** Field with a trailing control (e.g. 刷新 URL + refresh button). */
export function FieldGroup({ children, className }: { children: ReactNode; className?: string }) {
  return <div className={cx(styles.group, className)}>{children}</div>;
}
