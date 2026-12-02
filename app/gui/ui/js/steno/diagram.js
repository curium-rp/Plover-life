import { generateQwertyKeyboardSvg } from "./qwerty.js";
import { DEFAULT_KEYBOARD_LAYOUT } from "./layout.js";
import { compareKeys } from "./feedback.js";
import { normalizeOutline } from "./keys.js";

const STENO_ORDER = ["#","1","S","T","2","K","3","P","W","4","H","R","5","A","0","O","*","-","E","U","6","F","R","7","P","B","8","L","G","9","T","S","D","Z"];
const STENO_KEYS = [
  "numberBar","leftSUpper","leftSLower","leftT","leftT","leftK","leftP","leftP","leftW","leftH","leftH","leftR",
  "leftA","leftA","leftO","leftO","star","dash","rightE","rightU","rightF","rightF","rightR","rightP","rightP",
  "rightB","rightL","rightL","rightG","rightT","rightT","rightS","rightD","rightZ",
];

const NUMBER_BAR = { id: "numberBar", x: 0, y: 0, w: 213, h: 12, label: "#" };

// Exported for pictures drawn around the board (the book's finger zones).
export const KEY_LAYOUT = [
  NUMBER_BAR,
  // Both star keys fit at full size under the existing number bar.
  { id: "leftSUpper", x: 0, y: 20, w: 16, h: 24, label: "S" },
  { id: "leftSLower", x: 0, y: 46, w: 16, h: 25, label: "S", shape: "round-bottom" },
  { id: "leftT", x: 19, y: 20, w: 16, h: 24, label: "T" },
  { id: "leftK", x: 19, y: 46, w: 16, h: 25, label: "K", shape: "round-bottom" },
  { id: "leftP", x: 38, y: 20, w: 16, h: 24, label: "P" },
  { id: "leftW", x: 38, y: 46, w: 16, h: 25, label: "W", shape: "round-bottom" },
  { id: "leftH", x: 57, y: 20, w: 16, h: 24, label: "H" },
  { id: "leftR", x: 57, y: 46, w: 16, h: 25, label: "R", shape: "round-bottom" },
  { id: "leftA", x: 42, y: 86, w: 16, h: 25, label: "A", shape: "round-bottom" },
  { id: "leftO", x: 61, y: 86, w: 16, h: 25, label: "O", shape: "round-bottom" },
  { id: "leftStar", x: 76, y: 20, w: 16, h: 51, label: "*", shape: "round-bottom" },
  { id: "rightStar", x: 95, y: 20, w: 20, h: 51, label: "*", shape: "step-right" },
  { id: "rightE", x: 113, y: 86, w: 16, h: 25, label: "E", shape: "round-bottom" },
  { id: "rightU", x: 132, y: 86, w: 16, h: 25, label: "U", shape: "round-bottom" },
  { id: "rightF", x: 118, y: 20, w: 16, h: 24, label: "F" },
  { id: "rightR", x: 118, y: 46, w: 16, h: 25, label: "R", shape: "round-bottom" },
  { id: "rightP", x: 137, y: 20, w: 16, h: 24, label: "P" },
  { id: "rightB", x: 137, y: 46, w: 16, h: 25, label: "B", shape: "round-bottom" },
  { id: "rightL", x: 156, y: 20, w: 16, h: 24, label: "L" },
  { id: "rightG", x: 156, y: 46, w: 16, h: 25, label: "G", shape: "round-bottom" },
  { id: "rightT", x: 175, y: 20, w: 16, h: 24, label: "T" },
  { id: "rightS", x: 175, y: 46, w: 16, h: 25, label: "S", shape: "round-bottom" },
  { id: "rightD", x: 194, y: 20, w: 19, h: 24, label: "D" },
  { id: "rightZ", x: 194, y: 46, w: 19, h: 25, label: "Z", shape: "step-left" },
];

export const KEY_QWERTY_MAP = {
  numberBar: "1/2",
  leftSUpper: "Q",
  leftSLower: "A",
  leftT: "W",
  leftK: "S",
  leftP: "E",
  leftW: "D",
  leftH: "R",
  leftR: "F",
  leftA: "C",
  leftO: "V",
  leftStar: "T",
  rightStar: "Y",
  rightE: "N",
  rightU: "M",
  rightF: "U",
  rightR: "J",
  rightP: "I",
  rightB: "K",
  rightL: "O",
  rightG: "L",
  rightT: "P",
  rightS: ";",
  rightD: "[",
  rightZ: "'",
};

export function mapBriefToAmericanKeys(brief) {
  const keys = {
    numberBar: false, leftSUpper: false, leftSLower: false, leftT: false, leftK: false,
    leftP: false, leftW: false, leftH: false, leftR: false, leftA: false, leftO: false,
    star: false, leftStar: false, rightStar: false, dash: false, rightE: false, rightU: false,
    rightF: false, rightR: false, rightP: false, rightB: false, rightL: false, rightG: false,
    rightT: false, rightS: false, rightD: false, rightZ: false,
  };
  const letters = normalizeOutline(brief).toUpperCase().split("");
  for (let i = 0; i < STENO_ORDER.length; i++) {
    if (letters.length && letters[0] === STENO_ORDER[i]) {
      keys[STENO_KEYS[i]] = true;
      letters.shift();
    }
  }
  if (/[0-9]/.test(brief || "")) keys.numberBar = true;
  if (keys.leftSLower || keys.leftSUpper) {
    keys.leftSLower = true;
    keys.leftSUpper = true;
  }
  if (keys.star) {
    keys.leftStar = true;
    keys.rightStar = true;
  }
  return keys;
}

const LEFT_KEYS = new Set(["leftSUpper", "leftSLower", "leftT", "leftK", "leftP", "leftW", "leftH", "leftR", "leftA", "leftO", "leftStar"]);

function toneClass(tone) {
  if (tone === "theme") return " is-on";
  if (tone === "correct") return " is-correct";
  if (tone === "expected") return " is-expected";
  if (tone === "wrong") return " is-wrong";
  if (tone === "half-wrong") return " is-half-wrong";
  if (String(tone).startsWith("group-")) return ` is-${tone}`;
  return "";
}

function roundedBottomPath(x, y, w, h, shape) {
  const right = x + w;
  const bottom = y + h;
  const topRadius = 1;
  const radius = Math.min(w, 16) / 2;
  const shoulder = bottom - radius;
  const leftFoot = shape === "step-left" ? right - radius * 2 : x;
  const rightFoot = shape === "step-right" ? x + radius * 2 : right;

  // The shoulder and semicircle are inside the key's bounds, including the star.
  return `M ${x + topRadius} ${y} `
    + `H ${right - topRadius} Q ${right} ${y} ${right} ${y + topRadius} `
    + `V ${shoulder} H ${rightFoot} `
    + `A ${radius} ${radius} 0 0 1 ${rightFoot - radius} ${bottom} `
    + `A ${radius} ${radius} 0 0 1 ${leftFoot} ${shoulder} `
    + `H ${x} V ${y + topRadius} Q ${x} ${y} ${x + topRadius} ${y} Z`;
}

// extra: { className, title } for a board that is edited rather than only shown.
function keyMarkup(key, tone, dx, viewMode, extra = null) {
  const state = toneClass(tone);
  const qwertySub = viewMode === "both" ? key.qwerty || KEY_QWERTY_MAP[key.id] || "" : "";
  const isNumberBar = key.id === "numberBar";
  const labelX = key.x + key.w / 2 + dx;
  const labelY = key.y + key.h / 2;
  // The thin number bar uses one line for both labels, rather than stacking them.
  const primaryX = isNumberBar && qwertySub ? labelX - 7 : labelX;
  const primaryY = qwertySub && !isNumberBar ? labelY - 4.5 : labelY;
  const subX = isNumberBar ? labelX + 5 : labelX;
  const subY = isNumberBar ? labelY : labelY + 6;
  const baseline = ' dominant-baseline="central"';
  const shape = key.shape
    ? `<path class="steno-key${state}" d="${roundedBottomPath(key.x + dx, key.y, key.w, key.h, key.shape)}"></path>`
    : `<rect class="steno-key${state}" x="${key.x + dx}" y="${key.y}" width="${key.w}" height="${key.h}" rx="${isNumberBar ? 3 : 1}"></rect>`;

  // An unlit key is idle: the theory's profile may dim or hide its label.
  return `<g class="steno-key-group${state ? "" : " is-idle"}${extra?.className ? ` ${extra.className}` : ""}" data-key-id="${key.id}">`
    + (extra?.title ? `<title>${extra.title}</title>` : "") + shape
    + `<text class="steno-key-label${state}" x="${primaryX}" y="${primaryY}" text-anchor="middle"${baseline}>${key.label}</text>`
    + (qwertySub ? `<text class="steno-key-sub" x="${subX}" y="${subY}" text-anchor="middle"${baseline}>${qwertySub}</text>` : "")
    + `</g>`;
}

// The main board with each tall star key cut into its two physical positions,
// so the key editor draws the same board the main screen shows.
// The editor packs the vowels as one cluster on the board's spine, the split
// between the two star keys: A O on its left, E U on its right, with a gap
// between O and E that marks the two hands. Keys inside a pair keep the
// board's normal spacing.
const KEY_SPACING = 3;
const VOWEL_SPLIT_GAP = KEY_SPACING * 3;
const EDITOR_VOWEL_X = (() => {
  const find = id => KEY_LAYOUT.find(key => key.id === id);
  const leftStar = find("leftStar"), rightStar = find("rightStar");
  const spine = (leftStar.x + leftStar.w + rightStar.x) / 2;
  const [a, o, e] = ["leftA", "leftO", "rightE"].map(find);
  const oX = spine - VOWEL_SPLIT_GAP / 2 - o.w;
  const eX = spine + VOWEL_SPLIT_GAP / 2;
  return { leftA: oX - KEY_SPACING - a.w, leftO: oX, rightE: eX, rightU: eX + e.w + KEY_SPACING };
})();
const EDITOR_LAYOUT = KEY_LAYOUT.flatMap(key => key.id === "leftStar" ? [
  { id: "leftStarUpper", x: key.x, y: 20, w: key.w, h: 24, label: "*", qwerty: "T" },
  { id: "leftStarLower", x: key.x, y: 46, w: key.w, h: 25, label: "*", qwerty: "G", shape: "round-bottom" },
] : key.id === "rightStar" ? [
  { id: "rightStarUpper", x: key.x, y: 20, w: key.w, h: 24, label: "*", qwerty: "Y" },
  { id: "rightStarLower", x: key.x, y: 46, w: key.w, h: 25, label: "*", qwerty: "H", shape: "step-right" },
] : EDITOR_VOWEL_X[key.id] !== undefined ? [{ ...key, x: EDITOR_VOWEL_X[key.id] }] : [key]);

/** describe(id) -> { label, className, title, hidden } for each board position. */
export function renderEditorBoard(describe, viewMode = "steno") {
  const parts = EDITOR_LAYOUT.map(key => {
    const look = describe(key.id) || {};
    if (look.hidden) return "";
    return keyMarkup({ ...key, label: look.label ?? key.label }, "", 0, viewMode, look);
  });
  return `<svg class="steno-diagram-svg steno-board-editor" viewBox="0 0 215 113" width="100%" aria-label="Steno board"><g transform="translate(1 1)" fill="none">${parts.join("")}</g></svg>`;
}

function numberBars(tone, gap, viewMode) {
  const left = { ...NUMBER_BAR, w: 84 };
  const firstRight = KEY_LAYOUT.find(key => key.id === "rightF");
  const lastRight = KEY_LAYOUT.find(key => key.id === "rightD");
  const right = { ...NUMBER_BAR, x: firstRight.x + gap, w: lastRight.x + lastRight.w - firstRight.x };
  return keyMarkup(left, tone, 0, viewMode) + keyMarkup(right, tone, 0, viewMode);
}

function oneDiagram(brief, diagramSize, options) {
  const keys = mapBriefToAmericanKeys(brief);
  const tones = options.tones || null;
  const onTone = options.tone || "theme";
  const custom = options.customLayout || DEFAULT_KEYBOARD_LAYOUT;
  const viewMode = custom.viewMode || "steno";
  const hasNumBar = custom.hasNumberBar !== false;
  const s1IsNum = custom.numberKeyAlt === "s1";

  const safeBrief = String(brief || "").replace(/&/g, "&amp;").replace(/"/g, "&quot;").replace(/</g, "&lt;");

  // QWERTY physical keyboard view mode
  if (viewMode === "qwerty") {
    const activeKeyIds = new Set();
    Object.entries(keys).forEach(([id, pressed]) => {
      if (pressed) {
        if (id === "leftSUpper" && s1IsNum) {
          return; // S1 acts as #, only leftSLower should light for S
        }
        activeKeyIds.add(id);
      }
    });
    const width = Math.max(90, Math.round((Number(diagramSize) || 1) * 320));
    return generateQwertyKeyboardSvg(custom, {
      activeKeys: activeKeyIds,
      tones,
      tone: onTone,
      width,
      safeBrief,
    });
  }

  const toneFor = (id) => {
    if (tones) {
      if (id === "leftSUpper" && s1IsNum) {
        return tones["numberBar"] || "";
      }
      if (tones[id]) return tones[id];
      if ((id === "leftStar" || id === "rightStar") && tones["star"]) return tones["star"];
      return "";
    }
    if (id === "leftSUpper") {
      if (s1IsNum) {
        return keys.numberBar ? onTone : "";
      }
      return keys.leftSUpper ? onTone : "";
    }
    if (id === "leftStar" || id === "rightStar") return keys.star ? onTone : "";
    return keys[id] ? onTone : "";
  };
  const split = !!options.split;
  const gap = split ? Math.max(0, Math.min(280, Number(options.distance) || 0)) : 0;
  const parts = [];
  if (split && hasNumBar) parts.push(numberBars(toneFor("numberBar"), gap, viewMode));
  KEY_LAYOUT.forEach((key) => {
    if (key.id === "numberBar") {
      if (hasNumBar && !split) parts.push(keyMarkup(key, toneFor(key.id), 0, viewMode));
      return;
    }
    if (key.id === "leftStar" && custom.hideLeftStar) {
      return;
    }
    if (key.id === "rightStar" && custom.hideRightStar) {
      return;
    }
    const dx = split && !LEFT_KEYS.has(key.id) ? gap : 0;
    let effectiveKey = key;
    if (key.id === "leftSUpper" && s1IsNum) {
      effectiveKey = { ...key, label: "#" };
    }
    parts.push(keyMarkup(effectiveKey, toneFor(key.id), dx, viewMode));
  });
  const viewWidth = 215 + gap;
  const width = Math.max(90, Math.round((Number(diagramSize) || 1) * 140 * (viewWidth / 215)));
  return `<svg class="steno-diagram-svg" viewBox="0 0 ${viewWidth} 113" width="${width}" aria-hidden="true" data-brief="${safeBrief}" data-number-bar-row="${NUMBER_BAR.y} ${NUMBER_BAR.h}"><g transform="translate(1 1)" fill="none">${parts.join("")}</g></svg>`;
}

export function strokeParts(outline) {
  return String(outline || "").split("/").map((part) => part.trim()).filter(Boolean);
}

function isStenoBrief(text) {
  return /^[STKPWHRAO*\-EUFRPBLGTSDZ#0-9]+$/i.test(String(text || "").trim());
}

export function diffKeyTones(expectedBrief, actualBrief, isHalf = false) {
  const expected = mapBriefToAmericanKeys(expectedBrief);
  const actual = isStenoBrief(actualBrief) ? mapBriefToAmericanKeys(actualBrief) : null;
  const tones = {};
  const difference = compareKeys(Object.keys(expected).filter(id => expected[id]), Object.keys(actual || {}).filter(id => actual[id]));
  difference.extra.forEach(id => { tones[id] = isHalf ? "half-wrong" : "wrong"; });
  difference.correct.forEach(id => { tones[id] = "correct"; });
  difference.missing.forEach(id => { tones[id] = "expected"; });
  return tones;
}

export function renderStrokeDiagrams(outline, diagramSize = 1, options = {}) {
  const parts = strokeParts(outline);
  if (!parts.length) return "";
  const index = Math.max(0, Math.min(parts.length - 1, Number(options.strokeIndex) || 0));
  const brief = parts[index];
  const tone = options.tone || "theme";
  if (tone === "diff" || tone === "half-diff") {
    const compareParts = strokeParts(options.compare || "");
    const actualBrief = compareParts[index] || compareParts[0] || "";
    const isHalf = tone === "half-diff" || options.severity === "partial";
    return oneDiagram(brief, diagramSize, {
      customLayout: options.customLayout,
      split: options.split,
      distance: options.distance,
      tones: diffKeyTones(brief, actualBrief, isHalf),
    });
  }
  // Chapter 25's colors: keyTones gives keys their group outright (id →
  // "group-…", "star" for every star key); keyGroups colors a SKWH stroke's
  // pressed keys. QWERTY view has its own key colors.
  const plain = tone === "theme" && options.customLayout?.viewMode !== "qwerty";
  const groups = !plain ? null : options.keyTones || (options.keyGroups ? emilyKeyTones(brief) : null);
  return oneDiagram(brief, diagramSize, {
      customLayout: options.customLayout,
    split: options.split,
    distance: options.distance,
    tone,
    ...(groups ? { tones: groups } : {}),
  });
}

const EMILY_KEY_GROUPS = { "group-starter": ["leftSUpper", "leftSLower", "leftK", "leftW", "leftH"], "group-spacing": ["leftA", "leftO"], "group-capital": ["star"],
  "group-variant": ["rightE", "rightU"], "group-symbol": ["rightF", "rightR", "rightP", "rightB", "rightL", "rightG"], "group-repeat": ["rightT", "rightS"] };

function emilyKeyTones(brief) {
  const keys = mapBriefToAmericanKeys(brief), tones = {};
  for (const [tone, ids] of Object.entries(EMILY_KEY_GROUPS)) for (const id of ids) if (keys[id]) tones[id] = tone;
  return tones;
}
