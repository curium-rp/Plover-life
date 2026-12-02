// @ts-check
// Normal search (Rust `engine_search`), for Search and the Advanced editor: the
// translations that match a word or steno, each with its outlines. In a
// plain browser preview the placeholder dictionaries are searched here.

import * as store from "./state.js";
import { invoke, inTauri } from "./tauri.js";
import { previewStack } from "./dictionaries.js";
import { parseShortcut } from "./keycaps.js";
import { parseStroke } from "./steno-board.js";
import { CONTROL_META } from "./translation.js";

/** `status`: "changed" or "added" when you edited it, else "". @typedef {{ outline: string, strokes: number, dictionary: string, file?: string, status?: string }} FoundOutline */
/** @typedef {{ translation: string, text: string, kind: string, match: string, outlines: FoundOutline[] }} Found */
/** @typedef {{ query: string, total: number, fromOutline: { outline: string, translation: string } | null, found: Found[] }} Results */
/** @typedef {"auto" | "words" | "raw"} QueryMode */

const LIMIT = 100;

/**
 * Whether `text` is a complete steno outline for `theory` (auto-detect rule):
 * non-empty, no lowercase letters, at least one ASCII uppercase letter or
 * steno marker (`#`, `*`, `-`) so plain numbers stay in word mode, and every
 * `/`-separated stroke parses in `theory`'s keys.
 * @param {string} text
 * @param {{ keys: string[], numberKey?: string }} theory
 */
export function isStenoQuery(text, theory) {
  const q = text.trim();
  if (!q || /\p{Ll}/u.test(q) || !/[A-Z#*-]/.test(q)) return false;
  return q.split("/").every((p) => {
    if (!p) return false;
    const on = parseStroke(p, theory);
    return on !== null && on.size > 0;
  });
}

/**
 * Whether `text` is still compatible with Raw steno mode while typing:
 * empty, valid steno (including digits), or mid-stroke (`KAT/`, `KAT/-`, `-`).
 * Lowercase letters, spaces, or non-steno keys return false so Raw bounces back to Words.
 * @param {string} text
 * @param {{ keys: string[], numberKey?: string }} theory
 */
export function isPartialStenoQuery(text, theory) {
  const q = text.trim();
  if (!q) return true;
  if (/\p{Ll}/u.test(q) || /\s/.test(q)) return false;
  const parts = q.split("/");
  return parts.every((p, i) => {
    const last = i === parts.length - 1;
    if (!p) return last;
    const on = parseStroke(p, theory);
    if (on === null) return false;
    return on.size > 0 || (last && p === "-");
  });
}

/**
 * @param {string} query
 * @param {number} [limit] the best this many
 * @param {QueryMode} [mode]
 * @param {boolean} [exactCase] only exact, case-sensitive matches
 * @returns {Promise<Results>}
 */
export async function search(query, limit = LIMIT, mode = "auto", exactCase = false) {
  if (inTauri) {
    const json = /** @type {string} */ (await invoke("engine_search", { query, limit, mode, exactCase }));
    return JSON.parse(json);
  }
  return previewSearch(query, limit, mode, exactCase);
}

/**
 * Same idea as `describe` in backend/src/search.rs, for the preview only.
 * @param {string} t
 * @returns {[string, string]} kind and text
 */
export function describe(t) {
  if (parseShortcut(t)) return ["shortcut", t];
  const m = /^\{(?:~\|)?([^{}]+)\}$/.exec(t);
  if (!m) {
    const visible = t.replace(/\{[\^~|\->< *]*\}|[{}^]|~\|/g, "");
    return [visible.trim() && !/[\p{L}\p{N}#:&]/u.test(visible) ? "punctuation" : "word", t];
  }
  const body = m[1];
  if (body.startsWith("&") && body.length > 1) return ["fingerspelling", body.slice(1)];
  if (body.startsWith("#")) return ["shortcut", t];
  if (/^:|^plover:/i.test(body) || CONTROL_META.test(body)) return ["command", t];
  const start = body.startsWith("^");
  const end = body.length > 1 && body.endsWith("^");
  const text = body.slice(start ? 1 : 0, end ? -1 : undefined).replace(/^~\|/, "");
  if (!text.trim()) return ["word", t];
  if (!/[\p{L}\p{N}]/u.test(text)) return ["punctuation", text];
  if (!start && !end) return ["word", t];
  return [start && end ? "infix" : start ? "suffix" : "prefix", text];
}

/**
 * Browser preview only: a rough version of the Rust search over the
 * placeholder dictionaries, so the screen can be tried without the app.
 * @param {string} query
 * @param {number} limit
 * @param {QueryMode} [mode]
 * @param {boolean} [exactCase]
 * @returns {Results}
 */
function previewSearch(query, limit, mode = "auto", exactCase = false) {
  // An outline that is an entry searches for what it writes.
  const theory = store.activeTheory();
  const isSteno = mode === "words"
    ? false
    : mode === "raw"
      ? Boolean(query.trim()) && !/\p{Ll}/u.test(query) && query.trim().split("/").every((p) => {
          const on = p ? parseStroke(p, theory) : null;
          return on !== null && on.size > 0;
        })
      : isStenoQuery(query, theory);
  const stack = previewStack(store.get().theory)
    .filter((d) => d.enabled)
    .map((d) => ({ name: d.file, entries: d.entries.map(([stroke, translation]) => ({ stroke, translation })) }));
  const entry = isSteno ? stack.flatMap((d) => d.entries).find((e) => e.stroke === query) : undefined;
  const fromOutline = entry ? { outline: entry.stroke, translation: entry.translation } : null;
  const typed = query;
  if (entry) query = describe(entry.translation)[1];
  const q = query.toLowerCase();
  const rawQuery = query.includes("{") || query.includes("}");
  const kinds = ["word", "prefix", "suffix", "infix", "fingerspelling", "punctuation", "shortcut", "command"];
  /** @type {Map<string, Found & { rank: number }>} */
  const rows = new Map();
  for (const d of stack) {
    for (const e of d.entries) {
      const [kind, text] = describe(e.translation);
      const t = text.toLowerCase();
      const rank = e.stroke === typed && isSteno
        ? -1
        : exactCase
          ? ((rawQuery ? e.translation === query : text === query || ((kind === "command" || kind === "shortcut") && e.translation === query)) ? 0 : 9)
          : text === query ? 0 : t === q ? 1 : t.startsWith(q) ? 2 : t.includes(q) ? 4 : !entry && e.stroke.startsWith(`${typed}/`) ? 5 : 9;
      if (rank === 9) continue;
      const row = rows.get(e.translation) ?? { translation: e.translation, text, kind, match: "", outlines: [], rank };
      row.rank = Math.min(row.rank, rank);
      row.match = ["outline", "exact", "case", "prefix", "word", "contains", "outlinePrefix"][row.rank + 1];
      row.outlines.push({ outline: e.stroke, strokes: e.stroke.split("/").length, dictionary: d.name });
      rows.set(e.translation, row);
    }
  }
  const found = [...rows.values()].sort((a, b) =>
    a.rank - b.rank || a.text.length - b.text.length || kinds.indexOf(a.kind) - kinds.indexOf(b.kind) || a.text.localeCompare(b.text));
  for (const f of found) f.outlines.sort((a, b) => a.strokes - b.strokes || a.outline.length - b.outline.length);
  return { query: typed, total: found.length, fromOutline, found: found.slice(0, limit) };
}
