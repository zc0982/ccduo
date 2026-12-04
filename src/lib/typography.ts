import type { T3TypographySettings } from "./types";

export const DEFAULT_T3_FONT_SANS =
  '-apple-system, BlinkMacSystemFont, "Inter Variable", "Inter", "Segoe UI", system-ui, sans-serif';

export const DEFAULT_T3_FONT_MONO =
  'ui-monospace, "SF Mono", "SFMono-Regular", Menlo, Consolas, "Liberation Mono", monospace';

export interface ResolvedTypographyVars {
  fontSans: string;
  fontMono: string;
  rootFontSizePx: number;
  fontScale: number;
  textCodePx: number;
  smoothing: boolean;
}

function clampFontSize(value: number, min: number, max: number, fallback: number): number {
  if (!Number.isFinite(value)) return fallback;
  return Math.min(max, Math.max(min, Math.round(value)));
}

function sanitizeFontToken(raw: string): string | null {
  const cleaned = raw.replace(/[;{}\\\r\n]/g, "").trim();
  if (!cleaned) return null;
  if (/^(['"]).*\1$/.test(cleaned)) {
    const inner = cleaned.slice(1, -1).replaceAll('"', "").trim();
    if (!inner) return null;
    return /^[a-zA-Z][a-zA-Z0-9-]*$/.test(inner) ? inner : `"${inner}"`;
  }
  if (/^[a-zA-Z][a-zA-Z0-9-]*$/.test(cleaned)) {
    return cleaned;
  }
  const unquoted = cleaned.replaceAll('"', "").replaceAll("'", "").trim();
  return unquoted ? `"${unquoted}"` : null;
}

/** Normalizes a comma-separated CSS font-family list and guards against CSS-breaking characters. */
export function normalizeFontFamilyList(raw: string): string | null {
  const parts = raw
    .split(",")
    .map(sanitizeFontToken)
    .filter((token): token is string => token !== null);
  return parts.length > 0 ? parts.join(", ") : null;
}

export function resolveTypographyVars(settings: T3TypographySettings): ResolvedTypographyVars {
  const customSans = normalizeFontFamilyList(settings.fontFamilySans);
  const customMono = normalizeFontFamilyList(settings.fontFamilyCode);
  const rootFontSizePx = clampFontSize(settings.fontSizeInterface, 12, 20, 16);
  const textCodePx = clampFontSize(settings.fontSizeCode, 10, 18, 13);

  return {
    fontSans: customSans ? `${customSans}, ${DEFAULT_T3_FONT_SANS}` : DEFAULT_T3_FONT_SANS,
    fontMono: customMono ? `${customMono}, ${DEFAULT_T3_FONT_MONO}` : DEFAULT_T3_FONT_MONO,
    rootFontSizePx,
    fontScale: Number((rootFontSizePx / 16).toFixed(4)),
    textCodePx,
    smoothing: settings.fontSmoothing,
  };
}

/** Applies synced T3 Code typography preferences onto the root stylesheet variables. */
export function applyT3Typography(settings: T3TypographySettings): void {
  if (typeof document === "undefined") return;
  const root = document.documentElement;
  if (!settings.synced) {
    root.style.removeProperty("--font-sans");
    root.style.removeProperty("--font-mono");
    root.style.removeProperty("--text-code");
    root.style.removeProperty("--font-scale");
    root.style.removeProperty("font-size");
    root.style.removeProperty("-webkit-font-smoothing");
    root.style.removeProperty("-moz-osx-font-smoothing");
    document.body?.style.removeProperty("-webkit-font-smoothing");
    document.body?.style.removeProperty("-moz-osx-font-smoothing");
    return;
  }

  const vars = resolveTypographyVars(settings);
  root.style.setProperty("--font-sans", vars.fontSans);
  root.style.setProperty("--font-mono", vars.fontMono);
  root.style.setProperty("--text-code", `${vars.textCodePx}px`);
  root.style.setProperty("--font-scale", String(vars.fontScale));
  root.style.fontSize = `${vars.rootFontSizePx}px`;

  const webkitSmoothing = vars.smoothing ? "antialiased" : "auto";
  const mozSmoothing = vars.smoothing ? "grayscale" : "auto";
  root.style.setProperty("-webkit-font-smoothing", webkitSmoothing);
  root.style.setProperty("-moz-osx-font-smoothing", mozSmoothing);
  document.body?.style.setProperty("-webkit-font-smoothing", webkitSmoothing);
  document.body?.style.setProperty("-moz-osx-font-smoothing", mozSmoothing);
}
