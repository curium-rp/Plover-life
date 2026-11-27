// @ts-check
// OS shortcuts as keycaps (search-engine.md §7.1): `{#Control_L(Shift_L(t))}`
// shows as [Ctrl] + [Shift] + [T], a repeated move `{#Left}{^}{#Left}{^}` as
// [←] ×2, keys in sequence `{#Alt_L(Tab Tab)}` as [Alt] + [Tab] [Tab]. The keys
// are named the way the running OS names them. Pure: no DOM, no Tauri.

import { esc, isMac } from "./dom.js";

const isWindows = /Win/.test(navigator.platform);

/**
 * A shortcut entry: one key combo, maybe repeated, with its `{^}` glue.
 * `glueEach`: `{^}` after every combo (`{#Left}{^}{#Left}{^}`); `before` /
 * `after`: `{^}` before the first / after the last when not glued each.
 * @typedef {{ combo: string, repeat: number, before: boolean, after: boolean, glueEach: boolean }} Shortcut
 */

/**
 * The shortcut a translation is, or null when it is anything else (text,
 * a command, or different combos in a row).
 * @param {string} translation
 * @returns {Shortcut | null}
 */
export function parseShortcut(translation) {
  // Spaces between the parts are dropped when typed (Emily's `{^} {#Up} {^}`).
  const tokens = translation.match(/\{[^{}]*\}/g);
  if (!tokens || tokens.join("") !== translation.trim().replace(/\}\s+\{/g, "}{")) return null;
  const combos = tokens.filter((t) => t.startsWith("{#")).map((t) => t.slice(2, -1));
  if (!combos.length || tokens.some((t) => t !== "{^}" && t !== "{}" && !t.startsWith("{#"))) return null;
  if (combos.some((c) => c !== combos[0])) return null;
  const before = tokens[0] === "{^}";
  const glueEach = tokens.every((t, i) => !t.startsWith("{#") || tokens[i + 1] === "{^}");
  return { combo: combos[0], repeat: combos.length, before, after: !glueEach && tokens.at(-1) === "{^}", glueEach };
}

/** The translation for a shortcut. @param {Shortcut} s */
export function shortcutText(s) {
  const one = `{#${s.combo}}${s.glueEach ? "{^}" : ""}`;
  return `${s.before ? "{^}" : ""}${one.repeat(Math.max(1, s.repeat))}${s.after && !s.glueEach ? "{^}" : ""}`;
}

/** No space on either side: `{^}` before and after. @param {Shortcut} s */
export const isAttached = (s) => s.before && (s.glueEach || s.after);

/** @param {Shortcut} s @param {boolean} on @returns {Shortcut} */
export function setAttached(s, on) {
  return on ? { ...s, before: true, after: !s.glueEach } : { ...s, before: false, after: false, glueEach: false };
}

// ---------- keys ----------

/**
 * Each key pressed, with the modifiers held for it: `Alt_L(Tab Tab)` is
 * Alt+Tab twice.
 * @param {string} combo
 * @param {string[]} [held]
 * @returns {{ mods: string[], key: string }[]}
 */
export function presses(combo, held = []) {
  /** @type {{ mods: string[], key: string }[]} */
  const out = [];
  for (const part of splitKeys(combo.trim())) {
    const open = part.indexOf("(");
    if (open < 0) {
      if (modifierOf(part)) out.push({ mods: [...held, part], key: "" });
      else out.push({ mods: held, key: part });
      continue;
    }
    const name = part.slice(0, open);
    const inner = part.slice(open + 1, part.endsWith(")") ? -1 : undefined);
    const mods = modifierOf(name) ? [...held, name] : held;
    const within = presses(inner, mods);
    out.push(...(within.length ? within : [{ mods, key: "" }]));
  }
  return out;
}

/** @param {string} combo */
function splitKeys(combo) {
  /** @type {string[]} */
  const keys = [];
  let depth = 0;
  let start = 0;
  [...combo].forEach((c, i) => {
    if (c === "(") depth++;
    else if (c === ")") depth--;
    else if (/\s/.test(c) && depth === 0) {
      if (start < i) keys.push(combo.slice(start, i));
      start = i + 1;
    }
  });
  if (start < combo.length) keys.push(combo.slice(start));
  return keys;
}

/** @param {string} name @returns {"ctrl" | "alt" | "shift" | "super" | null} */
function modifierOf(name) {
  const base = name.toLowerCase().replace(/_[lr]$/, "");
  if (base === "control" || base === "ctrl") return "ctrl";
  if (base === "alt" || base === "option") return "alt";
  if (base === "shift") return "shift";
  if (base === "super" || base === "windows" || base === "command" || base === "meta") return "super";
  return null;
}

const MODIFIER_NAMES = isMac
  ? { ctrl: "⌃ Ctrl", alt: "⌥ Option", shift: "⇧ Shift", super: "⌘ Cmd" }
  : { ctrl: "Ctrl", alt: "Alt", shift: "Shift", super: isWindows ? "Win" : "Super" };

const KEY_NAMES = /** @type {Record<string, string>} */ ({
  return: isMac ? "↩ Return" : "Enter", enter: isMac ? "↩ Return" : "Enter", kp_enter: "Enter",
  backspace: isMac ? "⌫ Delete" : "Backspace", delete: isMac ? "⌦ Del" : "Delete", tab: "Tab", escape: "Esc", space: "Space",
  left: "←", right: "→", up: "↑", down: "↓", page_up: "Page Up", prior: "Page Up", page_down: "Page Down", next: "Page Down",
  home: "Home", end: "End", insert: "Insert", print: "Print Screen", menu: "Menu", caps_lock: "Caps Lock", num_lock: "Num Lock",
  scroll_lock: "Scroll Lock", audioplay: "⏯ Play", audiopause: "Pause", audiostop: "⏹ Stop", audioprev: "⏮ Previous", audionext: "⏭ Next",
  audiomute: "Mute", audiolowervolume: "Volume −", audioraisevolume: "Volume +", eject: "Eject",
  comma: ",", period: ".", slash: "/", backslash: "\\", semicolon: ";", apostrophe: "'", minus: "-", equal: "=", grave: "`",
  bracketleft: "[", bracketright: "]", exclam: "!", quotedbl: "\"", numbersign: "#", dollar: "$", percent: "%", ampersand: "&",
  parenleft: "(", parenright: ")", asterisk: "*", plus: "+", colon: ":", less: "<", greater: ">", question: "?", at: "@",
  asciicircum: "^", underscore: "_", braceleft: "{", braceright: "}", bar: "|", asciitilde: "~",
});

/** A modifier or key as the OS names it. @param {string} name */
export function keyName(name) {
  const mod = modifierOf(name);
  if (mod) return MODIFIER_NAMES[mod];
  const lower = name.toLowerCase();
  if (KEY_NAMES[lower]) return KEY_NAMES[lower];
  const kp = /^kp_(.+)$/.exec(lower);
  if (kp) return `Num ${{ add: "+", subtract: "−", multiply: "×", divide: "÷", decimal: "." }[kp[1]] ?? kp[1]}`;
  if (/^f\d+$/.test(lower)) return lower.toUpperCase();
  if ([...name].length === 1) return name.toUpperCase();
  return name.replace(/_/g, " ");
}

/** Keycaps as HTML: chords joined by `+`, keys in sequence side by side. @param {string} combo */
export function comboHtml(combo) {
  const all = presses(combo);
  if (!all.length) return `<span class="keycaps__none">No key</span>`;
  /** @type {string[]} */
  const groups = [];
  for (let i = 0; i < all.length;) {
    // Presses with the same modifiers held show once: [Alt] + [Tab] [Tab].
    let j = i + 1;
    while (j < all.length && all[j].mods.join() === all[i].mods.join() && all[i].mods.length) j++;
    const mods = all[i].mods.map((m) => `<kbd>${esc(keyName(m))}</kbd>`);
    const keys = all.slice(i, j).filter((p) => p.key).map((p) => `<kbd>${esc(keyName(p.key))}</kbd>`).join(" ");
    groups.push([...mods, keys].filter(Boolean).join(`<span class="keycaps__plus">+</span>`));
    i = j;
  }
  return groups.join(`<span class="keycaps__then">,</span>`);
}

/** A shortcut entry as keycaps, with its repeat count. @param {Shortcut} s */
export function shortcutHtml(s) {
  return `<span class="keycaps">${comboHtml(s.combo)}${s.repeat > 1 ? `<span class="keycaps__times">×${s.repeat}</span>` : ""}</span>`;
}

/** Plain words for a combo (aria labels, toasts): "Ctrl + Shift + T". @param {string} combo */
export function comboWords(combo) {
  return presses(combo).map((p) => [...p.mods, p.key].filter(Boolean).map(keyName).join(" + ")).join(", ") || "No key";
}

// ---------- recording ----------

const CODE_NAMES = /** @type {Record<string, string>} */ ({
  Enter: "Return", NumpadEnter: "KP_Enter", Backspace: "BackSpace", Delete: "Delete", Tab: "Tab", Escape: "Escape", Space: "space",
  ArrowLeft: "Left", ArrowRight: "Right", ArrowUp: "Up", ArrowDown: "Down", Home: "Home", End: "End", PageUp: "Page_Up",
  PageDown: "Page_Down", Insert: "Insert", PrintScreen: "Print", ContextMenu: "Menu", CapsLock: "Caps_Lock",
  Comma: "comma", Period: "period", Slash: "slash", Backslash: "backslash", Semicolon: "semicolon", Quote: "apostrophe",
  Minus: "minus", Equal: "equal", Backquote: "grave", BracketLeft: "bracketleft", BracketRight: "bracketright",
  NumpadAdd: "KP_Add", NumpadSubtract: "KP_Subtract", NumpadMultiply: "KP_Multiply", NumpadDivide: "KP_Divide", NumpadDecimal: "KP_Decimal",
  MediaPlayPause: "AudioPlay", MediaStop: "AudioStop", MediaTrackNext: "AudioNext", MediaTrackPrevious: "AudioPrev",
  AudioVolumeMute: "AudioMute", AudioVolumeDown: "AudioLowerVolume", AudioVolumeUp: "AudioRaiseVolume",
});

/**
 * The key combo for a key press, as Plover writes it: Ctrl+Shift+T is
 * `Control_L(Shift_L(t))`. Null for a modifier pressed on its own.
 * @param {KeyboardEvent} event
 */
export function comboOf(event) {
  const code = event.code;
  let key = CODE_NAMES[code] ?? null;
  if (!key) {
    const letter = /^Key([A-Z])$/.exec(code);
    const digit = /^(?:Digit|Numpad)(\d)$/.exec(code);
    const fn = /^F(\d{1,2})$/.exec(code);
    if (letter) key = letter[1].toLowerCase();
    else if (digit) key = code.startsWith("Numpad") ? `KP_${digit[1]}` : digit[1];
    else if (fn) key = `F${fn[1]}`;
  }
  if (!key) return null; // a modifier on its own, or a key with no name
  /** @type {[boolean, string][]} */
  const held = [[event.ctrlKey, "Control_L"], [event.shiftKey, "Shift_L"], [event.altKey, "Alt_L"], [event.metaKey, "Super_L"]];
  return held.filter(([on]) => on).reverse().reduce((inner, [, name]) => `${name}(${inner})`, key);
}

/** Keys the OS or the browser takes before the window sees them. */
export const QUICK_KEYS = [
  ["Tab", "Tab"], ["Alt+Tab", "Alt_L(Tab)"], ["Esc", "Escape"], [isMac ? "Cmd" : isWindows ? "Win" : "Super", "Super_L"],
  ["Print Screen", "Print"], ["Play", "AudioPlay"], ["Next", "AudioNext"], ["Previous", "AudioPrev"],
  ["Mute", "AudioMute"], ["Volume −", "AudioLowerVolume"], ["Volume +", "AudioRaiseVolume"],
];
