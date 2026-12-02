// @ts-check
// Draws a stroke's keys in steno-order columns, for the paper tape window and
// its preview in Settings. Settings > Paper tape picks the colours, the gaps
// between banks and whether unpressed keys show faintly.

import { comboWords, parseShortcut } from "../core/keycaps.js";

/** One letter per key, in steno order. */
export const KEYS = "#STKPWHRAO*EUFRPBLGTSDZ";

/** The theory's name for each key: what Custom colours are saved under. */
export const KEY_NAMES = ["#", "S-", "T-", "K-", "P-", "W-", "H-", "R-", "A-", "O-", "*", "-E", "-U", "-F", "-R", "-P", "-B", "-L", "-G", "-T", "-S", "-D", "-Z"];

/** The bank of each key; style.css has a `--tape-<bank>` colour for each. */
export const BANK = KEY_NAMES.map((_, i) => i === 0 ? "num" : i < 8 ? "left" : i === 10 ? "star" : i < 13 ? "vowel" : "right");

/** A gap goes before these keys: after #, before the vowels, after them. */
const GAP_BEFORE = new Set([1, 8, 13]);

const HEX = /^#[0-9a-f]{6}$/i;

/** @typedef {{ colors: string, gaps: boolean, idleKeys: string, keyColors: Record<string, string>, textSize?: string, font?: string }} TapeLook */

/** Text sizes, in % of 1.08rem; Ctrl+= and Ctrl+- in the tape step through them. 115 is the default. */
export const SIZES = ["80", "90", "100", "115", "130", "150", "175", "200"];

/** Fixed-width fonts only, so the keys stay in columns. Each falls back to the app's own. */
export const FONTS = /** @type {Record<string, { label: string, stack: string }>} */ ({
  default: { label: "Default (Cascadia Mono)", stack: "var(--mono)" },
  consolas: { label: "Consolas", stack: "Consolas, var(--mono)" },
  courier: { label: "Courier New", stack: "\"Courier New\", Courier, var(--mono)" },
  lucida: { label: "Lucida Console", stack: "\"Lucida Console\", Monaco, var(--mono)" },
  jetbrains: { label: "JetBrains Mono", stack: "\"JetBrains Mono\", var(--mono)" },
  menlo: { label: "Menlo / SF Mono", stack: "Menlo, \"SF Mono\", var(--mono)" },
});

/**
 * Sets the tape's text size and font on `host` (as --tape-size, --tape-font).
 * @param {HTMLElement} host
 * @param {TapeLook} look
 */
export function applyText(host, look) {
  host.style.setProperty("--tape-size", `${1.08 * Number(look.textSize ?? 115) / 100}rem`);
  host.style.setProperty("--tape-font", (FONTS[look.font ?? "default"] ?? FONTS.default).stack);
}

/** A key's colour as CSS, or "" when colours are off. @param {number} i @param {TapeLook} look */
export function colorOf(i, look) {
  if (look.colors === "off") return "";
  const own = look.colors === "custom" ? look.keyColors[KEY_NAMES[i]] : "";
  return own && HEX.test(own) ? own : `var(--tape-${BANK[i]})`;
}

/** The bank colour as a hex value, for a colour picker. @param {number} i */
export function bankHex(i) {
  return getComputedStyle(document.documentElement).getPropertyValue(`--tape-${BANK[i]}`).trim() || "#888888";
}

/**
 * Fills `host` with the keys of one stroke.
 * @param {HTMLElement} host
 * @param {string} tape the stroke in columns: a key's letter where pressed, a space where not
 * @param {TapeLook} look
 */
export function drawKeys(host, tape, look) {
  host.replaceChildren();
  let plain = "";
  const flush = () => { if (plain) host.append(plain); plain = ""; };
  for (let i = 0; i < KEYS.length; i++) {
    if (look.gaps && GAP_BEFORE.has(i)) plain += " ";
    const on = (tape[i] ?? " ") !== " ";
    const color = on ? colorOf(i, look) : "";
    if (!on && look.idleKeys !== "faint") { plain += " "; continue; }
    if (on && !color) { plain += KEYS[i]; continue; }
    flush();
    const key = document.createElement("span");
    key.textContent = KEYS[i];
    if (on) key.style.color = color;
    else key.className = "tape-idle";
    host.append(key);
  }
  flush();
}

/** @typedef {{ type: string, count?: number, text?: string, combo?: string, command?: string }} TapeOutput */
/** @typedef {{ id: number, outline: string, tape?: string, english: string | null, undid: number[] | null, output: TapeOutput[], error: string, running: boolean }} TapeTranslated */
/** @typedef {{ text: string, kind: string, shortcut: import("../core/keycaps.js").Shortcut | null, repeatKey: string | null, title: string }} TapeDescription */

const COMMAND_RE = /^\{(?:PLOVER|MODE):[^{}]+\}$/i;

/**
 * Fallback for `{:key_combo:...}` entries whose `output` is a single repeated
 * combo even though `parseShortcut` only parses `{#...}` syntax.
 * @param {TapeOutput[]} out
 * @returns {import("../core/keycaps.js").Shortcut | null}
 */
function comboOutputShortcut(out) {
  if (!out.length || out.some((o) => o.type !== "combo" || !o.combo)) return null;
  const combo = /** @type {string} */ (out[0].combo);
  if (out.some((o) => o.combo !== combo)) return null;
  return { combo, repeat: out.length, before: false, after: false, glueEach: false };
}

/**
 * What a stroke did, as the tape shows it: plain text or keycaps (`shortcut`),
 * plus a `repeatKey` for commands/shortcuts/undo that reuse the same line and
 * blink on consecutive repeats instead of spamming new lines.
 * @param {TapeTranslated} t
 * @returns {TapeDescription}
 */
export function describeStroke(t) {
  const tape = t.tape ?? "";
  const out = t.output ?? [];
  if (t.error) {
    return { text: t.error, kind: "is-error", shortcut: null, repeatKey: null, title: [t.outline, t.error].filter(Boolean).join("  →  ") };
  }
  if (t.undid) {
    return { text: "*", kind: "is-undo", shortcut: null, repeatKey: `${tape}\0is-undo\0*`, title: [t.outline, "*"].filter(Boolean).join("  →  ") };
  }
  if (t.english != null) {
    const shortcut = parseShortcut(t.english) ?? comboOutputShortcut(out);
    const isCommand = shortcut !== null || out.some((o) => o.type === "command") || COMMAND_RE.test(t.english.trim());
    const kind = [shortcut ? "is-shortcut" : "", t.running ? "" : "is-off"].filter(Boolean).join(" ");
    const label = shortcut ? `${comboWords(shortcut.combo)}${shortcut.repeat > 1 ? ` ×${shortcut.repeat}` : ""}` : t.english;
    const detail = shortcut ? `${label}  (${t.english})` : t.english;
    return {
      text: t.english,
      kind,
      shortcut,
      repeatKey: isCommand ? `${tape}\0${kind}\0${t.english}` : null,
      title: [t.outline, detail].filter(Boolean).join("  →  "),
    };
  }
  const text = out.map((o) => o.type === "text" ? o.text : o.type === "combo" ? `{#${o.combo}}` : "").join("");
  if (text) {
    const shortcut = parseShortcut(text);
    if (shortcut) {
      const kind = t.running ? "is-shortcut" : "is-shortcut is-off";
      const label = `${comboWords(shortcut.combo)}${shortcut.repeat > 1 ? ` ×${shortcut.repeat}` : ""}`;
      return { text, kind, shortcut, repeatKey: `${tape}\0${kind}\0${text}`, title: [t.outline, label].filter(Boolean).join("  →  ") };
    }
    const trimmed = text.trim() || text;
    return { text: trimmed, kind: "is-untranslated", shortcut: null, repeatKey: null, title: [t.outline, trimmed].filter(Boolean).join("  →  ") };
  }
  const fallback = t.running ? "" : "(output off)";
  return { text: fallback, kind: "is-off", shortcut: null, repeatKey: null, title: [t.outline, fallback].filter(Boolean).join("  →  ") };
}
