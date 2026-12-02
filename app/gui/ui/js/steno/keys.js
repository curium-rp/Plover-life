// @ts-check
// Pure English-stenotype stroke normalization; no dictionaries or app state.
const STENO_ORDER = [
  "#", "S-", "T-", "K-", "P-", "W-", "H-", "R-", "A-", "O-", "*",
  "-E", "-U", "-F", "-R", "-P", "-B", "-L", "-G", "-T", "-S", "-D", "-Z",
];
const ORDER_INDEX = new Map(STENO_ORDER.map((key, index) => [key, index]));
const RIGHT_START = /** @type {number} */ (ORDER_INDEX.get("-E"));
const LEFT_BANK = ["S-", "T-", "K-", "P-", "W-", "H-", "R-"];
const MIDDLE_BANK = ["A-", "O-", "*", "-E", "-U"];
const RIGHT_BANK = ["-F", "-R", "-P", "-B", "-L", "-G", "-T", "-S", "-D", "-Z"];
/** @type {Readonly<Partial<Record<string, string>>>} */
const NUMBER_KEYS = {
  "1": "S-", "2": "T-", "3": "P-", "4": "H-", "5": "A-",
  "0": "O-", "6": "-F", "7": "-P", "8": "-L", "9": "-T",
};
/** @type {Map<string, string>} */
const strokeCache = new Map();
const NUMBER_VALUES = new Map(Object.entries(NUMBER_KEYS).map(([digit, key]) => [key, digit]));
/** @type {Readonly<Record<string, string>> | null} */
let numberBarEntries = null;
/** @returns {Readonly<Record<string, string>>} */
export function getNumberBarEntries() {
  if (numberBarEntries) return numberBarEntries;
  const keys = STENO_ORDER.filter(key => NUMBER_VALUES.has(key));
  /** @type {Record<string, string>} */
  const entries = {};
  for (let bits = 1; bits < (1 << keys.length); bits++) {
    const chord = keys.filter((_key, index) => bits & (1 << index));
    entries[formatKeys(new Set(["#", ...chord]))] = `{&${chord.map(key => NUMBER_VALUES.get(key)).join("")}}`;
  }
  return numberBarEntries = Object.freeze(entries);
}

/** @param {unknown} text @returns {Set<string> | null} */
export function parseStrokeKeys(text) {
  /** @type {Set<string>} */
  const keys = new Set();
  let pos = 1;
  for (const ch of String(text || "").toUpperCase()) {
    if (ch === "#") {
      keys.add("#");
      continue;
    }
    if (ch === "-") {
      pos = Math.max(pos, RIGHT_START);
      continue;
    }
    let key = NUMBER_KEYS[ch];
    if (key) {
      keys.add("#");
    } else {
      key = [`${ch}-`, ch, `-${ch}`].find((item) => ORDER_INDEX.has(item) && /** @type {number} */ (ORDER_INDEX.get(item)) >= pos);
    }
    if (!key || /** @type {number} */ (ORDER_INDEX.get(key)) < pos) return null;
    keys.add(key);
    pos = /** @type {number} */ (ORDER_INDEX.get(key)) + 1;
  }
  return keys.size ? keys : null;
}

/** @param {ReadonlySet<string>} keys @returns {string} */
export function formatKeys(keys) {
  let out = keys.has("#") ? "#" : "";
  const hasMiddle = MIDDLE_BANK.some((key) => keys.has(key));
  const hasRight = RIGHT_BANK.some((key) => keys.has(key));
  for (const key of LEFT_BANK) if (keys.has(key)) out += key[0];
  for (const key of MIDDLE_BANK) if (keys.has(key)) out += key.replace("-", "");
  if (hasRight && !hasMiddle) out += "-";
  for (const key of RIGHT_BANK) if (keys.has(key)) out += key[1];
  return out;
}

/** Plover's text for an untranslated stroke with the number key: number keys
 * become digits and # is dropped (#STKR-LGS -> 12KR-8GS, #*T -> *9). A stroke
 * without number keys keeps its steno spelling.
 * @param {string} stroke @returns {string} */
export function numberStrokeText(stroke) {
  const keys = parseStrokeKeys(stroke);
  if (!keys?.has("#") || ![...keys].some((key) => NUMBER_VALUES.has(key))) return stroke;
  const text = (/** @type {string} */ key) => NUMBER_VALUES.get(key) ?? key.replace("-", "");
  const hasMiddle = MIDDLE_BANK.some((key) => keys.has(key));
  let out = "";
  for (const key of LEFT_BANK) if (keys.has(key)) out += text(key);
  for (const key of MIDDLE_BANK) if (keys.has(key)) out += text(key);
  if (RIGHT_BANK.some((key) => keys.has(key)) && !hasMiddle) out += "-";
  for (const key of RIGHT_BANK) if (keys.has(key)) out += text(key);
  return out;
}

/** @param {unknown} stroke @returns {string} */
function normalizeStroke(stroke) {
  const raw = String(stroke || "").trim();
  if (!raw) return "";
  const cached = strokeCache.get(raw);
  if (cached !== undefined) return cached;
  const keys = parseStrokeKeys(raw);
  const out = keys ? formatKeys(keys) : raw;
  if (strokeCache.size < 200000) strokeCache.set(raw, out);
  return out;
}

/**
 * Canonical letter form: "1-9", "#S-T" and "#ST" style numbers compare equal.
 * @param {unknown} outline
 * @returns {string}
 */
export function normalizeOutline(outline) {
  const raw = String(outline || "");
  const normalized = raw
    .split("/")
    .map((stroke) => normalizeStroke(stroke))
    .filter(Boolean)
    .join("/");
  // Plover's empty leading stroke is a word-start constraint, not a chord.
  // Removing it aliases /KAT to KAT and corrupts dictionary ownership.
  return normalized && raw.trimStart().startsWith("/") ? `/${normalized}` : normalized;
}


/** @param {unknown} text @returns {boolean} */
export function looksLikeOutline(text) {
    const value = String(text || "").trim();
    if (!value || value === "skipped") return false;
    return /^[STKPWHRAO*\-EUFRPBLGTSDZ#0-9/ ]+$/i.test(value);
}

