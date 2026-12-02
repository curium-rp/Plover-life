// @ts-check
// The keymap editor's two boards:
//   stenoBoard     FalcoType's classic steno board (steno/diagram.js)
//   keyboardBoard  the QWERTY keyboard, for the Keyboard machine
// Only drawing lives here. What a key sends comes in as a `Look` (profiles.js).

import { esc } from "../core/dom.js";
import { renderEditorBoard } from "../steno/diagram.js";
import { resolveQwertyLayout } from "../steno/qwerty-layout.js";
import { QWERTY_STENO_MAP } from "../steno/qwerty.js";

/** @typedef {{ classes: string[], label: string, changed: boolean, title: string }} Look */
/** @typedef {(id: string) => Look} LookAt */

const UNIT = 40;

/**
 * One key on the QWERTY keyboard.
 * @param {{ name: string, id: string, x: number, y: number, w: number, h: number }} key
 * @param {Look | null} look null: a key outside the steno area
 * @param {string} text
 * @param {boolean} interactive
 */
function keyMarkup(key, look, text, interactive) {
  const classes = ["board-key", ...(look ? look.classes : ["is-unused"])].join(" ");
  const button = look && interactive
    ? ` role="button" tabindex="-1" aria-label="${esc(look.title)}" aria-pressed="${look.classes.includes("is-selected")}"`
    : "";
  return `<g class="${classes}" data-switch="${esc(key.name)}"${key.id ? ` data-key-id="${key.id}"` : ""}${button}>`
    + (look ? `<title>${esc(look.title)}</title>` : "")
    + `<rect class="board-key__cap" x="${key.x}" y="${key.y}" width="${key.w}" height="${key.h}" rx="5"/>${text}</g>`;
}

/**
 * @param {LookAt} lookAt
 * @param {boolean} interactive
 */
export function stenoBoard(lookAt, interactive) {
  /** @type {Map<string, Look>} */
  const looks = new Map();
  const svg = renderEditorBoard((id) => {
    const look = lookAt(id);
    looks.set(id, look);
    return {
      className: look.classes.join(" "),
      label: look.changed ? esc(look.label || "–") : undefined,
      title: esc(look.title),
    };
  });
  return svg
    .replace(
      /^<svg\b[^>]*>/,
      `<svg class="steno-pad steno-pad--editor" viewBox="0 0 215 113" role="${interactive ? "group" : "img"}" aria-label="Steno board">`,
    )
    .replace(/<g class="([^"]*)" data-key-id="([^"]+)">/g, (_, cls, id) => {
      const look = looks.get(id);
      const button = interactive && look
        ? ` role="button" tabindex="-1" aria-label="${esc(look.title)}" aria-pressed="${look.classes.includes("is-selected")}"`
        : "";
      return `<g class="${cls}" data-switch="${esc(id)}" data-key-id="${esc(id)}"${button}>`;
    });
}

const GEOMETRY = resolveQwertyLayout();

/** The character keys by row. Steno reads positions, so what is printed on them is only a label. */
const ROW_CODES = [
  ["Backquote", ...Array.from("1234567890", (n) => `Digit${n}`), "Minus", "Equal"],
  [...Array.from("QWERTYUIOP", (c) => `Key${c}`), "BracketLeft", "BracketRight", "Backslash"],
  [...Array.from("ASDFGHJKL", (c) => `Key${c}`), "Semicolon", "Quote"],
  [...Array.from("ZXCVBNM", (c) => `Key${c}`), "Comma", "Period", "Slash"],
];

/** What each layout prints on those keys. */
export const LAYOUTS = /** @type {Record<string, { name: string, rows: string[] }>} */ ({
  "qwerty-us": { name: "QWERTY (US)", rows: ["`1234567890-=", "QWERTYUIOP[]\\", "ASDFGHJKL;'", "ZXCVBNM,./"] },
  "qwerty-uk": { name: "QWERTY (UK)", rows: ["`1234567890-=", "QWERTYUIOP[]#", "ASDFGHJKL;'", "ZXCVBNM,./"] },
  azerty: { name: "AZERTY", rows: ["²&é\"'(-è_çà)=", "AZERTYUIOP^$*", "QSDFGHJKLMù", "WXCVBN,;:!"] },
  qwertz: { name: "QWERTZ", rows: ["^1234567890ß´", "QWERTZUIOPÜ+#", "ASDFGHJKLÖÄ", "YXCVBNM,.-"] },
  dvorak: { name: "Dvorak", rows: ["`1234567890[]", "',.PYFGCRL/=\\", "AOEUIDHTNS-", ";QJKXBMWVZ"] },
  colemak: { name: "Colemak", rows: ["`1234567890-=", "QWFPGJLUY;[]\\", "ARSTDHNEIO'", "ZXCVBKM,./"] },
});

/** What is printed on a key. @param {string} layout @param {string} code */
export function legend(layout, code) {
  const rows = (LAYOUTS[layout] ?? LAYOUTS["qwerty-us"]).rows;
  const row = ROW_CODES.findIndex((codes) => codes.includes(code));
  return row < 0 ? "" : [...rows[row]][ROW_CODES[row].indexOf(code)];
}

/** The printed key at a position. The number row is twelve keys, so it has none. @param {string} layout @param {string} id */
export function legendAt(layout, id) {
  if (id === "numberBar") return "";
  const code = Object.entries(QWERTY_STENO_MAP).find(([, position]) => position === id)?.[0];
  return code ? legend(layout, code) : "";
}

/** The line between the hands: before 6, Y, H and N. */
const DIVIDER = ["Digit6", "KeyY", "KeyH", "KeyN"].map((code, i) => {
  const key = /** @type {{ x: number, y: number }} */ (GEOMETRY.keys.find((k) => k.code === code));
  const x = key.x - 1.5;
  return `${i ? `V ${key.y - 1.5} H ${x}` : `M ${x} ${key.y}`} V ${key.y + UNIT - 3}`;
}).join(" ");

/**
 * @param {LookAt} lookAt
 * @param {string} layout
 */
export function keyboardBoard(lookAt, layout) {
  const map = /** @type {Record<string, string>} */ (QWERTY_STENO_MAP);
  const keys = GEOMETRY.keys.map((key) => {
    const id = Object.hasOwn(map, key.code) ? map[key.code] : "";
    const look = id ? lookAt(id) : null;
    const printed = esc(legend(layout, key.code) || (key.code.startsWith("Meta") ? "Win" : key.label));
    const named = key.w >= UNIT || key.code === "Space" ? " board-key__printed--name" : "";
    const text = look?.label
      ? `<text class="board-key__corner" x="${key.x + 4}" y="${key.y + 11}">${printed}</text>`
        + `<text class="board-key__label" x="${key.x + key.w - 4}" y="${key.y + key.h - 5}" text-anchor="end">${esc(look.label)}</text>`
      : `<text class="board-key__printed${named}" x="${key.x + key.w / 2}" y="${key.y + key.h / 2 + 4}" text-anchor="middle">${printed}</text>`;
    return keyMarkup({ name: key.code, id, x: key.x, y: key.y, w: key.w, h: key.h }, look, text, true);
  });
  return `<svg class="key-board key-board--keyboard" viewBox="${GEOMETRY.viewBox.join(" ")}" role="group" aria-label="Keyboard">`
    + `${keys.join("")}<path class="board-divider" d="${DIVIDER}"/></svg>`;
}
