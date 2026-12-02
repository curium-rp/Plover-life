// @ts-check
// Keymap profiles, one per theory: what each position sends, and how the
// boards (board.js) show it. Ported from FalcoType's settings/customize.js.
//
// A profile says what every board position sends, and which keys the board
// shows. Plover and Lapwing differ by default in one place: Lapwing's upper S
// key sends the number key (#) and the number row is off; Plover keeps the
// number row and both S keys send S.

import * as store from "../core/state.js";
import { MASTER_KEYS } from "../steno/keyboard-layout.js";
import { QWERTY_STENO_MAP } from "../steno/qwerty.js";
import { stenoBoard, keyboardBoard } from "./board.js";

/**
 * @typedef {{ hasNumberBar: boolean, hideLeftStar: boolean, hideRightStar: boolean,
 *   idleLabels: "show" | "dim" | "hide", keyMap: Record<string, string> }} KeymapProfile
 * @typedef {"plover" | "lapwing"} ProfileId
 */

/** Every key a position can send, in steno order. "" means the position sends nothing. */
export const STENO_KEYS = ["#", "S-", "T-", "K-", "P-", "W-", "H-", "R-", "A-", "O-", "*", "-E", "-U",
  "-F", "-R", "-P", "-B", "-L", "-G", "-T", "-S", "-D", "-Z"];

/** @type {Readonly<Record<ProfileId, KeymapProfile>>} */
export const PROFILE_DEFAULTS = /** @type {any} */ (store.KEYMAP_DEFAULTS);

export const PROFILE_NAMES = { plover: "Plover", lapwing: "Lapwing" };

/** @typedef {typeof MASTER_KEYS[number]} Position */
/** @type {Map<string, Position>} */
export const POSITIONS = new Map(MASTER_KEYS.map((key) => [key.id, key]));

const SPECIAL_NAMES = /** @type {Record<string, string>} */ ({
  numberBar: "Number row",
  leftSUpper: "Upper S",
  leftSLower: "Lower S",
  leftStarUpper: "Left star, top",
  leftStarLower: "Left star, bottom",
  rightStarUpper: "Right star, top",
  rightStarLower: "Right star, bottom",
});

/** Human name for a board position, e.g. "Upper S" or "Right T". */
export function positionName(/** @type {string} */ id) {
  if (SPECIAL_NAMES[id]) return SPECIAL_NAMES[id];
  const key = POSITIONS.get(id);
  if (!key) return id;
  return `${id.startsWith("left") ? "Left" : "Right"} ${key.label}`;
}

/** The key a position sends when it is not remapped. */
export function ownKey(/** @type {Position} */ key) {
  return key.id === "numberBar" ? "#" : key.steno ?? "";
}

const clone = (/** @type {any} */ v) => JSON.parse(JSON.stringify(v));

/** @param {ProfileId} id @returns {KeymapProfile} */
export function getProfile(id) {
  return store.get().keymaps?.[id] ?? clone(PROFILE_DEFAULTS[id]);
}

/** @param {ProfileId} id @param {(p: KeymapProfile) => void} fn */
export function updateProfile(id, fn) {
  store.update((s) => {
    s.keymaps ??= clone(PROFILE_DEFAULTS);
    s.keymaps[id] ??= clone(PROFILE_DEFAULTS[id]);
    fn(s.keymaps[id]);
  });
}

/** @param {ProfileId} id @param {KeymapProfile} profile */
export function replaceProfile(id, profile) {
  updateProfile(id, (p) => Object.assign(p, clone(profile)));
}

/** @param {KeymapProfile} profile @param {string} positionId */
export function sentKey(profile, positionId) {
  const key = POSITIONS.get(positionId);
  if (!key) return "";
  return Object.hasOwn(profile.keyMap, positionId) ? profile.keyMap[positionId] : ownKey(key);
}

/**
 * What a position really sends when pressed, as the engine reads it: hidden
 * stars still send *, but with no number bar the number bar sends nothing.
 * @param {KeymapProfile} profile @param {string} positionId
 */
export function pressedKey(profile, positionId) {
  if (positionId === "numberBar" && !profile.hasNumberBar) return "";
  return sentKey(profile, positionId);
}

/** Hidden positions are drawn faint. @param {KeymapProfile} profile @param {string} positionId */
export function isHidden(profile, positionId) {
  const key = POSITIONS.get(positionId);
  if (!key) return true;
  if (key.id === "numberBar") return !profile.hasNumberBar;
  if (key.bundle === "leftStar") return profile.hideLeftStar;
  if (key.bundle === "rightStar") return profile.hideRightStar;
  return false;
}

/**
 * Where # comes from: the number row ("bar"), the upper S key ("s1"), both or neither.
 * @param {KeymapProfile} profile
 */
export function numberKeyMode(profile) {
  const row = pressedKey(profile, "numberBar") === "#";
  const upper = pressedKey(profile, "leftSUpper") === "#";
  return row ? (upper ? "both" : "bar") : (upper ? "s1" : "none");
}

/** @param {KeymapProfile} profile */
export function numberKeyText(profile) {
  return {
    bar: "The number row sends #.",
    s1: "The upper S key sends #. The number row is off.",
    both: "The number row and the upper S key both send #.",
    none: "Neither the number row nor the upper S key sends #.",
  }[numberKeyMode(profile)];
}

/** @param {ProfileId} id @param {"bar" | "s1"} mode */
export function setNumberKey(id, mode) {
  updateProfile(id, (p) => {
    p.hasNumberBar = mode === "bar";
    delete p.keyMap.numberBar;
    if (mode === "s1") p.keyMap.leftSUpper = "#";
    else delete p.keyMap.leftSUpper;
  });
}

/**
 * What a position may send. The number row is one position and only ever sends #.
 * @param {string} id
 */
export const choicesFor = (id) => (id === "numberBar" ? ["#", ""] : [...STENO_KEYS, ""]);

/**
 * Give a position a steno key. Its own key clears the remap; "" turns it off.
 * @param {ProfileId} id @param {string} positionId @param {string} key
 */
export function assignKey(id, positionId, key) {
  const position = POSITIONS.get(positionId);
  if (!position || !choicesFor(positionId).includes(key)) return;
  updateProfile(id, (p) => {
    if (positionId === "numberBar") {
      p.hasNumberBar = key === "#";
      delete p.keyMap.numberBar;
      return;
    }
    if (key === ownKey(position)) delete p.keyMap[positionId];
    else p.keyMap[positionId] = key;
    // Taking # off the upper S hands it back to the number row, so # isn't lost.
    if (positionId === "leftSUpper" && key !== "#" && !p.hasNumberBar && !Object.values(p.keyMap).includes("#")) p.hasNumberBar = true;
  });
}

/** Positions changed from their own key, apart from the number key setting. @param {KeymapProfile} profile */
export function remapCount(profile) {
  return [...POSITIONS.values()].filter((key) => {
    const sent = sentKey(profile, key.id);
    return key.id !== "numberBar" && sent !== ownKey(key) && !(key.id === "leftSUpper" && sent === "#");
  }).length;
}

/**
 * How a position looks, the same on both boards.
 * @param {KeymapProfile} profile @param {string} id @param {string} selected
 * @returns {import("./board.js").Look}
 */
function look(profile, id, selected) {
  const key = /** @type {Position} */ (POSITIONS.get(id));
  const sends = pressedKey(profile, id);
  // A number row that is off keeps its #, faint: it is a setting, not a changed key.
  const changed = sends !== ownKey(key) && (id !== "numberBar" || sends !== "");
  const classes = [];
  if (sends === "") classes.push(id === "numberBar" ? "is-dim" : "is-off");
  else if (sends === "#" && id === "leftSUpper") classes.push("is-number");
  else if (changed) classes.push("is-remapped");
  if (id === selected) classes.push("is-selected");
  return {
    classes,
    changed,
    // The board shows which hand a key is for, until it is changed.
    label: changed ? sends : sends.replace("-", ""),
    title: `${positionName(id)} sends ${sends || "nothing"}`,
  };
}

/**
 * The classic steno board.
 * @param {KeymapProfile} profile
 * @param {{ interactive?: boolean, selected?: string }} [options]
 */
export function boardSvg(profile, options = {}) {
  return stenoBoard((id) => look(profile, id, options.selected ?? ""), Boolean(options.interactive));
}

/**
 * The physical keyboard with each key's steno key printed on it. The keyboard
 * has every key, so star visibility is ignored; the key map still applies.
 * @param {KeymapProfile} profile @param {string} layout @param {string} selected
 */
export function keyboardSvg(profile, layout, selected) {
  return keyboardBoard((id) => look(profile, id, selected), layout);
}

/** Physical key code → board position, for the keyboard machine. */
export function positionForCode(/** @type {string} */ code) {
  return Object.hasOwn(QWERTY_STENO_MAP, code) ? /** @type {Record<string, string>} */ (QWERTY_STENO_MAP)[code] : "";
}
