// @ts-check
// Applies Appearance settings (theme, accent, UI scale, compact mode) to <html>.

import * as store from "../core/state.js";
import { inTauri, invoke } from "../core/tauri.js";

export const ACCENTS = /** @type {Record<string, { label: string, value: string, strong: string }>} */ ({
  blue: { label: "Blue", value: "#3b82f6", strong: "#60a5fa" },
  violet: { label: "Violet", value: "#8b5cf6", strong: "#a78bfa" },
  green: { label: "Green", value: "#10b981", strong: "#34d399" },
  amber: { label: "Amber", value: "#f59e0b", strong: "#fbbf24" },
  rose: { label: "Rose", value: "#f43f5e", strong: "#fb7185" },
});

const systemDark = matchMedia("(prefers-color-scheme: dark)");
let drawn = false;
let painted = "";

/** Tells Rust the theme: that shows the window the first time, and colors what is behind the page. */
function paintWindow() {
  const theme = document.documentElement.dataset.theme ?? "dark";
  if (!inTauri || !drawn || theme === painted) return;
  painted = theme;
  invoke("window_paint", { dark: theme !== "light" }).catch((e) => console.warn("[window] paint failed:", e));
}

/** Call when the first screen is in the page. */
export function firstScreenDrawn() {
  drawn = true;
  paintWindow();
}

/** @param {typeof store.SETTINGS_DEFAULTS.appearance} [a] */
export function apply(a = store.get().settings.appearance) {
  const root = document.documentElement;
  const theme = a.theme === "system" ? (systemDark.matches ? "dark" : "light") : a.theme;
  root.dataset.theme = theme;
  const accent = ACCENTS[a.accent] ?? ACCENTS.blue;
  root.style.setProperty("--accent", accent.value);
  root.style.setProperty("--accent-strong", accent.strong);
  root.style.fontSize = `${Number(a.scale) / 100 * 13}px`;
  root.dataset.density = a.compact ? "compact" : "comfortable";
  paintWindow();
}

export function applyAppearance() {
  apply();
  store.subscribe((changed) => { if (changed.includes("settings")) apply(); });
  systemDark.addEventListener("change", () => apply());
}
