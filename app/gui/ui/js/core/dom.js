// @ts-check
// Small DOM helpers shared by every screen.

/**
 * Escape text for use inside an HTML template string.
 * @param {unknown} value
 * @returns {string}
 */
export function esc(value) {
  return String(value ?? "")
    .replace(/&/g, "&amp;")
    .replace(/</g, "&lt;")
    .replace(/>/g, "&gt;")
    .replace(/"/g, "&quot;")
    .replace(/'/g, "&#39;");
}

/**
 * Build an element from an HTML string with one root.
 * @param {string} html
 * @returns {HTMLElement}
 */
export function el(html) {
  const template = document.createElement("template");
  template.innerHTML = html.trim();
  return /** @type {HTMLElement} */ (template.content.firstElementChild);
}

/**
 * @template {Element} T
 * @param {ParentNode} root
 * @param {string} selector
 * @returns {T}
 */
export function $(root, selector) {
  return /** @type {T} */ (root.querySelector(selector));
}

/** True when the platform shortcut modifier is Cmd (macOS). */
export const isMac = typeof navigator !== "undefined" && /Mac|iPhone|iPad/.test(navigator.platform || "");

/** True on Linux desktops (where tray left-click opens the AppIndicator menu). */
export const isLinux = typeof navigator !== "undefined" && /Linux/i.test(navigator.platform || navigator.userAgent || "");

/** An app shortcut, whose "Ctrl" is Cmd on macOS. @param {string} combo e.g. "Ctrl+2" */
export function shortcutLabel(combo) {
  return isMac ? keysLabel(combo.replace("Ctrl", "Meta")) : combo;
}

const MAC_KEYS = /** @type {Record<string, string>} */ ({ Ctrl: "⌃", Alt: "⌥", Shift: "⇧", Meta: "⌘", Del: "⌫" });

/** Keys as they are, written the macOS way there: "Ctrl+Alt+P" is ⌃⌥P. @param {string} combo */
export function keysLabel(combo) {
  if (!isMac) return combo;
  const keys = combo.endsWith("++") ? [...combo.slice(0, -2).split("+"), "+"] : combo.split("+");
  return keys.map((key) => MAC_KEYS[key] ?? key).join("");
}

/** What showing a file in the system's file manager is called. */
export const REVEAL_LABEL = isMac ? "Show in Finder" : "Reveal in file manager";

/** Format a count with thousands separators. */
export function count(/** @type {number} */ n) {
  return n.toLocaleString("en-US");
}
