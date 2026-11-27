// @ts-check
// A translation as Search and the Advanced editor show it: the meta syntax
// dimmed so the part that is typed stands out.

import { esc } from "./dom.js";
import { parseShortcut, shortcutHtml } from "./keycaps.js";

/** An entry's kind as Search and the Advanced editor mark it; a word has none. */
export const KIND_LABEL = /** @type {Record<string, string>} */ ({
  prefix: "prefix",
  suffix: "suffix",
  infix: "infix",
  fingerspelling: "letter",
  punctuation: "punctuation",
  shortcut: "shortcut",
  command: "command",
});

/** Metas that only change formatting: `{^}`, `{-|}`, `{>}`, `{*-|}`... */
export const CONTROL_META = /^(?:\^|\^\^|\^ \^|-\||>|<|\*-\||\*>|\*<|\*\+|\*\?|\*!|\*|~\||)$/;

/**
 * A translation as written, with the meta syntax dimmed so the part that is
 * typed stands out:
 * - braces are always dim: `{hyper^}`, with `hyper^` bright;
 * - punctuation keeps only the mark bright: `{^,}`, `{~|"^}`, `{^...}`;
 * - formatting-only metas are dim as a whole: `{^}`, `{-|}`;
 * - commands keep their name bright: `{#control(c)}`.
 * @param {string} translation
 */
export function formatTranslation(translation) {
  return translation.replace(/\{([^{}]*)\}|[^{]+|\{/g, (part, body) => body === undefined ? plain(part) : formatMeta(body));
}

/**
 * Typed text. Punctuation (no letters or digits) is drawn larger, so a
 * comma or quote is easy to spot.
 * @param {string} text
 */
function plain(text) {
  return text.trim() && !/[\p{L}\p{N}]/u.test(text) ? `<span class="search-punct">${esc(text)}</span>` : esc(text);
}

/** @param {string} s */
const dim = (s) => (s ? `<span class="search-brace">${esc(s)}</span>` : "");

/** @param {string} body The text between the braces. */
function formatMeta(body) {
  if (CONTROL_META.test(body)) return dim(`{${body}}`);
  if (/^(?:#|:|plover:)/i.test(body)) return `${dim("{")}${esc(body)}${dim("}")}`;
  const m = /^(\^~\||~\||\^|&)?([\s\S]*?)(\^)?$/.exec(body);
  const [, start = "", text = "", end = ""] = m ?? [];
  if (/[\p{L}\p{N}]/u.test(text)) {
    // A word part: carets stay bright (hyper^), case and letter marks dim.
    const caret = start.startsWith("^") ? "^" : "";
    return `${dim("{")}${esc(caret)}${dim(start.slice(caret.length))}${esc(text)}${esc(end)}${dim("}")}`;
  }
  // Punctuation: everything around the mark is dim.
  return `${dim(`{${start}`)}${plain(text)}${dim(`${end}}`)}`;
}

/**
 * An entry's text: a shortcut as keycaps, a command by what it does with its
 * text beside it, anything else as written (search-engine.md §5.3, §7.1).
 * `kind` and `text` are Rust's `describe`.
 * @param {{ translation: string, kind: string, text: string }} f
 */
export function entryText(f) {
  const shortcut = f.kind === "shortcut" ? parseShortcut(f.translation) : null;
  if (shortcut) return `${shortcutHtml(shortcut)} <code class="search-row__raw">${esc(f.translation)}</code>`;
  if (f.kind === "command" && f.text !== f.translation) return `${esc(f.text)} <code class="search-row__raw">${esc(f.translation)}</code>`;
  return formatTranslation(f.translation);
}
