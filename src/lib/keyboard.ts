/** Checks whether a keyboard event occurred during an IME composition session (including Safari keyCode 229). */
export function isImeComposing(event: { nativeEvent?: { isComposing?: boolean }; isComposing?: boolean; keyCode?: number }): boolean {
  return Boolean(event.isComposing || event.nativeEvent?.isComposing || event.keyCode === 229);
}

/** Moves keyboard focus to the first invalid form control after React commits aria-invalid="true". */
export function focusFirstInvalidControl(): void {
  if (typeof window === "undefined" || typeof document === "undefined") return;
  window.requestAnimationFrame(() => {
    const first = document.querySelector<HTMLElement>('[aria-invalid="true"]');
    first?.focus();
  });
}
