// @ts-check
// A clickable steno board for building one stroke by hand (the Advanced
// editor's outline tool). The board is FalcoType's (steno/diagram.js, copied
// as is); this adapter makes it follow the theory's keymap (Theories > Keys,
// keymap/profiles.js) and makes its keys toggles:
//  - the number row shows or hides as the keymap says (with none, the board
//    loses its empty top); of the stars, one: the right one, as on a
//    machine with one star (undo) key, unless the keymap hides it or the
//    left star sends something else;
//  - each key shows what it sends there (Lapwing's upper S is #, a lower S
//    or star sent to # says #), and a key that sends nothing is faint;
//  - a key is lit when what it sends is in the stroke, so both S keys light
//    for S, as on FalcoType's board.
// `parseStroke` and `formatStroke` go between "KPWH-D" and the keys it
// presses, in the theory's key order, with its implicit hyphen keys and
// number key (1-9 and 0 stand for # with S T P H A O F P L T, as in Plover).

import { renderStrokeDiagrams } from "../steno/diagram.js";
import { KEYMAP_DEFAULTS, get } from "./state.js";
import { positionName, sentKey } from "../keymap/profiles.js";
import { esc } from "./dom.js";

/** Plover's number keys: each digit is # with this key. */
const DIGITS = /** @type {Record<string, string>} */ ({
  1: "S-", 2: "T-", 3: "P-", 4: "H-", 5: "A-", 0: "O-", 6: "-F", 7: "-P", 8: "-L", 9: "-T",
});
const DIGIT_OF = Object.fromEntries(Object.entries(DIGITS).map(([d, k]) => [k, d]));

/** @param {string} key */
const letter = (key) => key.replace(/-/g, "");

/**
 * The keys one stroke presses, or null when it is not a stroke of these keys.
 * @param {string} stroke like "KPWH-D", "#S", "12K"
 * @param {{ keys: string[], numberKey?: string }} theory
 * @returns {Set<string> | null}
 */
export function parseStroke(stroke, { keys, numberKey = "#" }) {
  /** @type {Set<string>} */
  const on = new Set();
  const right = keys.findIndex((k) => k.startsWith("-"));
  let pos = 0;
  for (const ch of stroke.toUpperCase()) {
    if (ch === "-") {
      pos = Math.max(pos, right);
      continue;
    }
    const digit = DIGITS[ch];
    if (digit) {
      const at = keys.indexOf(digit);
      if (at < pos) return null;
      on.add(numberKey).add(digit);
      pos = at + 1;
      continue;
    }
    let at = -1;
    for (let i = pos; i < keys.length; i++) if (letter(keys[i]) === ch) { at = i; break; }
    if (at < 0) return null;
    on.add(keys[at]);
    pos = at + 1;
  }
  return on;
}

/**
 * One stroke as written: keys in order, a hyphen where the side would be
 * unclear, digits for the number key.
 * @param {Set<string>} on
 * @param {{ keys: string[], implicitHyphen?: string[], numberKey?: string }} theory
 */
export function formatStroke(on, { keys, implicitHyphen = ["A-", "O-", "*", "-E", "-U"], numberKey = "#" }) {
  const numbers = on.has(numberKey) && keys.some((k) => on.has(k) && DIGIT_OF[k]);
  const middle = keys.some((k) => on.has(k) && implicitHyphen.includes(k));
  let out = "";
  let dashed = middle;
  for (const k of keys) {
    if (!on.has(k) || (numbers && k === numberKey)) continue;
    if (k.startsWith("-") && !dashed) {
      out += "-";
      dashed = true;
    }
    out += numbers && DIGIT_OF[k] ? DIGIT_OF[k] : letter(k);
  }
  return out;
}

/** FalcoType draws each star as one tall key: it sends what its top half sends. */
const POSITION_OF = /** @type {Record<string, string>} */ ({ leftStar: "leftStarUpper", rightStar: "rightStarUpper" });
const NAME_OF = /** @type {Record<string, string>} */ ({ leftStar: "Left star", rightStar: "Right star" });
/** Every key FalcoType's board draws. */
const BOARD_IDS = ["numberBar", "leftSUpper", "leftSLower", "leftT", "leftK", "leftP", "leftW", "leftH", "leftR", "leftA", "leftO",
  "leftStar", "rightStar", "rightE", "rightU", "rightF", "rightR", "rightP", "rightB", "rightL", "rightG", "rightT", "rightS", "rightD", "rightZ"];

/**
 * The keymap of a theory: its own, else its defaults (Plover's for a theory with none).
 * @param {string} theoryId
 * @returns {import("../keymap/profiles.js").KeymapProfile}
 */
function profileOf(theoryId) {
  /** @type {Record<string, any>} */
  const maps = get().keymaps ?? {};
  /** @type {Record<string, any>} */
  const defaults = KEYMAP_DEFAULTS;
  return maps[theoryId] ?? defaults[theoryId] ?? defaults.plover;
}

/**
 * The board for one stroke, with the keys of `on` lit. Each key that sends
 * something is a toggle: `data-key` is what it sends, `data-key-id` where
 * it is (role button, focusable, Enter or Space).
 * @param {Set<string>} on
 * @param {string} theoryId whose keymap to follow
 * @param {{ disabled?: boolean, label?: string }} [options]
 */
export function boardHtml(on, theoryId, { disabled = false, label = "Steno keys" } = {}) {
  const profile = profileOf(theoryId);
  /** @type {Record<string, string>} */
  const tones = {};
  for (const id of BOARD_IDS) {
    const sent = sentKey(profile, POSITION_OF[id] ?? id);
    if (sent && on.has(sent)) tones[id] = "theme";
  }
  // One star key, the right one (the undo key a machine has): the left star
  // only shows when it sends something else, or when the right one is hidden
  // and the left is not. With both hidden the right one still shows here, so
  // * can be pressed. The engine takes the left star's keys either way.
  const sameStar = sentKey(profile, "leftStarUpper") === sentKey(profile, "rightStarUpper");
  const showRight = !profile.hideRightStar || profile.hideLeftStar;
  const showLeft = !profile.hideLeftStar && !(showRight && sameStar);
  const layout = { viewMode: "steno", hasNumberBar: profile.hasNumberBar, hideLeftStar: !showLeft, hideRightStar: !showRight };
  // The outline only names the drawing: `keyTones` says what is lit.
  const template = document.createElement("template");
  template.innerHTML = renderStrokeDiagrams("-", 1, { customLayout: layout, keyTones: tones });
  const svg = template.content.querySelector("svg");
  if (!svg) return "";
  for (const name of ["width", "aria-hidden", "data-brief"]) svg.removeAttribute(name);
  svg.setAttribute("role", "group");
  svg.setAttribute("aria-label", label);
  svg.classList.add("steno-pad", `is-idle-${profile.idleLabels ?? "dim"}`);
  if (disabled) svg.classList.add("is-disabled");
  // No number row: the empty band above the keys goes.
  if (!profile.hasNumberBar) svg.setAttribute("viewBox", "0 18 215 95");
  for (const g of /** @type {NodeListOf<SVGGElement>} */ (svg.querySelectorAll("g[data-key-id]"))) {
    const id = g.dataset.keyId ?? "";
    const position = POSITION_OF[id] ?? id;
    const sent = sentKey(profile, position);
    const name = NAME_OF[id] ?? positionName(position);
    const text = g.querySelector(".steno-key-label");
    if (!sent) {
      g.classList.add("is-off");
      g.insertAdjacentHTML("afterbegin", `<title>${esc(name)} sends nothing</title>`);
      continue;
    }
    if (text) text.textContent = letter(sent) || sent;
    g.dataset.key = sent;
    g.setAttribute("role", "button");
    g.setAttribute("tabindex", disabled ? "-1" : "0");
    g.setAttribute("aria-pressed", String(on.has(sent)));
    g.setAttribute("aria-label", `${name}: ${sent}`);
    if (disabled) g.setAttribute("aria-disabled", "true");
    g.insertAdjacentHTML("afterbegin", `<title>${esc(name)} · ${esc(sent)}</title>`);
  }
  return template.innerHTML;
}
