// @ts-check
// Search (simple mode): type a word and see the outlines that write it, like
// Plover's Lookup window but as a screen in the app. Typing an outline in
// capitals (KAT) searches for what it writes, as if "cat" had been typed;
// steno that is not an entry lists the outlines that start with it. The Rust
// translator searches the loaded dictionaries (`engine_search`); in a plain
// browser preview the placeholder dictionaries are searched here instead.
//
// Prefixes and suffixes match as their text ({hyper^} matches "hyper"), so a
// word and its prefix sit side by side; they show as written with the braces
// dimmed and a dim "prefix" mark. A row is one word in one dictionary: a
// word written in two dictionaries is two rows, top dictionary first (Advanced
// is where everything of a word comes together). The row is its outlines on
// the left, then its file (Edit there, in Dictionaries), and the word in a
// column at the right that every row shares: it grows to the longest word up
// to a cap, and a longer one wraps to two lines and is cut there (the whole
// of it in the tooltip). Each row shows its first few outlines with "+N" in a
// slot of its own before them so chips line up row to row, and the toolbar's
// `Aa` button restricts Normal search to exact case-sensitive matches. Copying
// gives "translation<Tab>OUTLINE" lines, ready for a practice list; a row's
// Copy gives all its outlines on one line.
//
// Normal | Advanced (search-engine.md §8.5, §10a): Advanced asks the Rust engine
// (`engine_search_advanced`, §8) for every way to write the text, outlines
// built from pieces (stem + ending, prefix + word, phrase briefs,
// fingerspelling) included. Each result is a recipe (§8.4): an entry is one
// compact row (its text, every outline, its files; Copy gives them all);
// a built route is a header with one sub-row per piece, each piece with its
// kind, selectable outline chips, its dictionary, Edit and Copy. Advanced
// keeps this layout: the grouped Normal row and Compact are Normal's only.
//
// An outline you edited or added is marked as in Dictionaries (§7.5), and
// its row has a Reset that puts the file's entries back. Each row's Edit
// opens the word in the Advanced editor (views/words.js): all its outlines, from
// every dictionary, in one place. A built route's + opens it there too, to
// add a brief.

import * as store from "../core/state.js";
import { invoke, inTauri } from "../core/tauri.js";
import { isModule, resetEntries, takeBackAll } from "../core/dictionaries.js";
import { esc } from "../core/dom.js";
import { parseShortcut, shortcutHtml } from "../core/keycaps.js";
import { icon } from "../core/icons.js";
import { copyText, toast } from "../core/toast.js";
import { navigate } from "../core/actions.js";
import { entryText, formatTranslation, KIND_LABEL } from "../core/translation.js";
import { isPartialStenoQuery, isStenoQuery, search } from "../core/lookup.js";
import { dictionariesLoading, LOADING_MESSAGE, onDictionariesChange } from "../core/engine.js";
import { latest } from "../core/latest.js";

/**
 * One piece of an Advanced row (backend/src/search/recipe.rs).
 * @typedef {{ outline: string, strokes: string[], kind: "prefix" | "root" | "suffix" | "folded" | "command" | "shortcut" | "spelled",
 *   text: string, note: string, translation: string, source: string, choices: string[], sources?: string[], group?: string | null, active?: boolean }} RecipePart
 */
/** @typedef {{ active: boolean, choice: number }} PartPick */
/**
 * @typedef {{ outline: string, kind: "entry" | "built" | "phrase" | "spelled" | "words", strokes: number,
 *   caseCommand: boolean, parts: RecipePart[] }} AdvancedRow
 */
/** @typedef {{ text: string, status: "ok" | "none" | "limit" | "long", fromOutline?: { outline: string, translation: string } | null, rows: AdvancedRow[] }} AdvancedResult */

/** @typedef {import("../core/lookup.js").FoundOutline} FoundOutline @typedef {import("../core/lookup.js").Found} Found @typedef {import("../core/lookup.js").Results} Results */

const DEBOUNCE_MS = 120;
/** Outlines shown before "+N" in Compact. */
const VISIBLE_OUTLINES = 4;
/** Kept between visits, so coming back shows the last search. */
let lastQuery = "";

const ROW_KIND_LABEL = /** @type {Record<AdvancedRow["kind"], string>} */ ({
  entry: "",
  built: "built",
  phrase: "phrase brief",
  spelled: "fingerspelled",
  words: "word by word",
});

/** An Advanced search that found nothing, by its status. */
const ADVANCED_EMPTY = /** @type {Record<string, string>} */ ({
  none: "No verified way to write {text} was found in your dictionaries.",
  limit: "The search for {text} ran out of time before it found a way. Try fewer words.",
  long: "{text} is too long for Advanced search. Try a shorter part.",
});

const PART_LABEL = /** @type {Record<string, string>} */ ({
  prefix: "Prefix",
  root: "Word",
  suffix: "Ending",
  command: "Command",
  shortcut: "Shortcut",
  spelled: "Fingerspelled",
  folded: "Word with its ending folded in",
});

/**
 * @param {HTMLElement} root
 * @returns {() => void}
 */
export function mount(root) {
  root.innerHTML = `
    <header class="view-head">
      <h1 tabindex="-1">Search <span class="view-head__sub"></span></h1>
    </header>
    <div class="view-body view-body--flush search-view">
      <div class="toolbar">
        <div class="segmented search-mode" role="group" aria-label="Search mode">
          <button type="button" class="segmented__opt" data-mode="normal" aria-pressed="false" title="Normal: entries in your dictionaries">${icon("search", { size: 14 })}<span>Normal</span></button>
          <button type="button" class="segmented__opt" data-mode="advanced" aria-pressed="false" title="Advanced: every way to write it, built outlines included">${icon("route", { size: 14 })}<span>Advanced</span></button>
        </div>
        <button type="button" class="btn search-case" data-exact-case aria-pressed="false" aria-label="Match case (exact)" title="Match case & exact (Aa): show only exact case-sensitive matches in Normal search"><span class="search-case__glyph" aria-hidden="true">Aa</span></button>
        <div class="search-field search-field--with-mode">
          ${icon("search", { size: 15 })}
          <input type="search" class="input" data-query placeholder="Type a word, or steno like KAT" aria-label="Search words or steno"
            spellcheck="false" autocomplete="off" value="${esc(lastQuery)}" />
          <div class="segmented search-input-mode" role="group" aria-label="Input mode">
            <button type="button" class="segmented__opt" data-input-mode="raw" aria-pressed="false" title="Raw steno: stroke on your machine or type outlines like KAT">Raw</button>
            <button type="button" class="segmented__opt" data-input-mode="words" aria-pressed="true" title="Words: search by words or phrases">Words</button>
          </div>
        </div>
        <button type="button" class="btn" data-copy-all disabled title="Copy every result as translation, Tab, outline: one line each">${icon("copy", { size: 15 })}<span>Copy all</span></button>
      </div>
      <div class="search-summary" aria-live="polite"></div>
      <div class="search-scroll"><ol class="search-results" aria-label="Results"></ol><div class="entries-empty" hidden></div></div>
    </div>`;

  const searchField = /** @type {HTMLElement} */ (root.querySelector(".search-field--with-mode"));
  const input = /** @type {HTMLInputElement} */ (root.querySelector("[data-query]"));
  const copyAll = /** @type {HTMLButtonElement} */ (root.querySelector("[data-copy-all]"));
  const exactCaseBtn = /** @type {HTMLButtonElement} */ (root.querySelector("[data-exact-case]"));
  const summary = /** @type {HTMLElement} */ (root.querySelector(".search-summary"));
  const list = /** @type {HTMLOListElement} */ (root.querySelector(".search-results"));
  const empty = /** @type {HTMLElement} */ (root.querySelector(".entries-empty"));
  const sub = /** @type {HTMLElement} */ (root.querySelector(".view-head__sub"));

  let timer = 0;
  /** Only the newest request may draw. */
  const runs = latest();
  /** @type {Found[]} */
  let shown = [];
  /** The outline typed, when it is an entry; its chip is marked. */
  let fromStroke = "";
  /** Outline lists opened with "+N" (`outlineList` keys). Reset per search. */
  let expanded = new Set();
  /** Advanced results on screen. @type {AdvancedResult | null} */
  let found = null;
  /** Selected outline index and active toggle per piece of `found.rows`. @type {PartPick[][]} */
  let picks = [];
  /** @type {"words" | "raw"} */
  let inputMode = isStenoQuery(lastQuery, store.activeTheory()) ? "raw" : "words";
  /** True only when the user explicitly clicked Raw (enables `input_hold("strokes")`). */
  let rawCapture = false;
  /** True when the user explicitly clicked Words on a steno-looking query like WHO. */
  let manualWords = false;
  /** Whether `input_hold("strokes")` is currently active for the search bar. */
  let holding = false;

  const modeButtons = /** @type {HTMLButtonElement[]} */ ([...root.querySelectorAll("[data-mode]")]);
  const inputModeButtons = /** @type {HTMLButtonElement[]} */ ([...root.querySelectorAll("[data-input-mode]")]);
  const mode = () => store.get().searchMode;
  /** @returns {import("../core/lookup.js").QueryMode} */
  const queryMode = () => (inputMode === "words" ? "words" : rawCapture ? "raw" : "auto");
  const drawInputMode = () => {
    for (const b of inputModeButtons) b.setAttribute("aria-pressed", String(b.dataset.inputMode === inputMode));
    input.placeholder = inputMode === "raw"
      ? (rawCapture ? "Stroke on your machine, or type steno like KAT" : "Type steno like KAT")
      : mode() === "advanced"
        ? "Type a word, phrase, or steno like KAT"
        : "Type a word, or steno like KAT";
  };
  const drawMode = () => {
    for (const b of modeButtons) b.setAttribute("aria-pressed", String(b.dataset.mode === mode()));
    exactCaseBtn.hidden = mode() === "advanced";
    list.classList.toggle("search-results--advanced", mode() === "advanced");
    drawInputMode();
  };
  drawMode();
  const exactCase = () => Boolean(store.get().searchExactCase);
  exactCaseBtn.setAttribute("aria-pressed", String(exactCase()));

  /** @param {Event} event */
  const onStroke = (event) => {
    const outline = /** @type {CustomEvent} */ (event).detail?.outline;
    if (!input.isConnected) return releaseHold();
    if (!outline) return;
    const value = input.value.trim();
    const all = Boolean(value) && input.selectionStart === 0 && input.selectionEnd === input.value.length;
    const next = outline === "*" && value && !all ? value.split("/").slice(0, -1).join("/") : !value || all ? outline : `${value}/${outline}`;
    input.value = next;
    input.setSelectionRange(next.length, next.length);
    handleInput(true);
  };

  const releaseHold = () => {
    searchField.classList.remove("is-capturing");
    if (!holding) return;
    holding = false;
    window.removeEventListener("steno-input-stroke", onStroke);
    invoke("input_hold", { mode: "normal" }).catch(() => null);
  };

  const syncHold = () => {
    const want = inTauri && rawCapture && store.get().engineOn && document.activeElement === input && document.hasFocus();
    searchField.classList.toggle("is-capturing", want);
    if (want && !holding) {
      holding = true;
      window.addEventListener("steno-input-stroke", onStroke);
      invoke("input_hold", { mode: "strokes" }).catch(() => null);
    } else if (!want && holding) {
      releaseHold();
    }
  };

  /**
   * A row of outline chips. All outlines: every chip. Compact: the first
   * few, with "+N" first in a slot of its own (empty when nothing is
   * hidden), so the chips line up from row to row; hiding one chip behind
   * "+1" saves nothing, so it shows. Chips at `keep` (the shortest, a
   * selected one) always show. `tail` (the row's file) ends the list.
   * @param {string} key what "+N" opens, kept for this search
   * @param {string[]} chips each chip's `<li>`
   * @param {string} label
   * @param {{ keep?: number[], tail?: string }} [options]
   */
  function outlineList(key, chips, label, { keep = [], tail = "" } = {}) {
    let visible = chips.map((_, n) => n);
    const open = expanded.has(key);
    const fits = chips.length <= VISIBLE_OUTLINES + 1;
    if (!open && !fits) visible = visible.filter((n) => n < VISIBLE_OUTLINES || keep.includes(n));
    const hidden = chips.length - visible.length;
    const slot = hidden
      ? `<li class="search-more-slot"><button type="button" class="btn btn--ghost btn--sm search-more-btn" data-more="${key}" aria-expanded="false"
          aria-label="Show ${hidden} more ${hidden === 1 ? "outline" : "outlines"}" title="${hidden} more">+${hidden}</button></li>`
      : open && !fits
        ? `<li class="search-more-slot"><button type="button" class="btn btn--ghost btn--sm search-more-btn" data-more="${key}" aria-expanded="true"
            aria-label="Show fewer outlines" title="Show fewer">${icon("chevronUp", { size: 14 })}</button></li>`
        : `<li class="search-more-slot" aria-hidden="true"></li>`;
    return `<ul class="search-row__outlines" aria-label="${esc(label)}">${slot}${visible.map((n) => chips[n]).join("")}${tail ? `<li class="search-row__file">${tail}</li>` : ""}</ul>`;
  }

  /**
   * Normal's rows: each word split by dictionary, in the order the outlines
   * come (Rust sends the top dictionary first). A word in one dictionary
   * stays one row. @param {Found[]} words @returns {Found[]}
   */
  function byDictionary(words) {
    return words.flatMap((f) => {
      /** @type {Map<string, FoundOutline[]>} */
      const by = new Map();
      for (const o of f.outlines) by.set(o.file ?? o.dictionary, [...(by.get(o.file ?? o.dictionary) ?? []), o]);
      return by.size > 1 ? [...by.values()].map((outlines) => ({ ...f, outlines })) : [f];
    });
  }

  /** The shortest of a word's outlines: fewest strokes, then fewest keys. @param {FoundOutline[]} outlines */
  function shortest(outlines) {
    let best = 0;
    outlines.forEach((o, n) => {
      const b = outlines[best];
      if (o.strokes < b.strokes || (o.strokes === b.strokes && o.outline.length < b.outline.length)) best = n;
    });
    return best;
  }

  /** The results again, as they are (a list opened or closed, the outline setting). */
  function redraw() {
    if (found) list.innerHTML = found.rows.map((r, i) => advancedRow(r, i)).join("");
    else list.innerHTML = shown.map((f, i) => row(f, i)).join("");
  }

  function run() {
    const query = input.value.trim();
    lastQuery = input.value;
    const current = runs.next();
    sub.textContent = `· ${store.activeTheory().name}`;
    if (!query) {
      show(null, "");
      return;
    }
    if (dictionariesLoading()) {
      show(null, LOADING_MESSAGE);
      return;
    }
    if (mode() === "advanced") {
      runAdvanced(query, current);
      return;
    }
    found = null;
    picks = [];
    search(query, undefined, queryMode(), exactCase()).then(
      (results) => { if (current()) { expanded = new Set(); show(results, ""); } },
      (error) => { if (current()) show(null, String(error), true); },
    );
  }

  /** @param {string} query @param {() => boolean} current */
  function runAdvanced(query, current) {
    if (!inTauri) {
      show(null, "Advanced search runs in the app's engine: open Plover-life to use it.");
      return;
    }
    // The first search after a load or an edit builds the index.
    const slow = window.setTimeout(() => { if (current()) show(null, "Preparing the dictionaries for Advanced search…"); }, 250);
    invoke("engine_search_advanced", { text: query, mode: queryMode() }).then(
      (json) => { window.clearTimeout(slow); if (current()) showAdvanced(JSON.parse(/** @type {string} */ (json))); },
      (error) => {
        window.clearTimeout(slow);
        // "retired": a newer search replaced this one.
        if (current() && String(error) !== "retired") show(null, String(error?.message ?? error), true);
      },
    );
  }

  /** @param {number} rowIndex @param {number} partIndex */
  function partOutline(rowIndex, partIndex) {
    const p = found?.rows[rowIndex]?.parts[partIndex];
    if (!p) return "";
    const pick = picks[rowIndex]?.[partIndex];
    return p.choices[pick?.choice ?? 0] ?? p.outline;
  }

  /** Where the selected outline comes from: each choice keeps its own dictionary or module. @param {number} rowIndex @param {number} partIndex */
  function partSource(rowIndex, partIndex) {
    const p = found?.rows[rowIndex]?.parts[partIndex];
    if (!p) return "";
    return p.sources?.[picks[rowIndex]?.[partIndex]?.choice ?? 0] ?? p.source;
  }

  /** @param {number} rowIndex */
  function activeParts(rowIndex) {
    const r = found?.rows[rowIndex];
    if (!r) return [];
    return r.parts
      .map((part, partIndex) => ({
        part,
        partIndex,
        active: picks[rowIndex]?.[partIndex]?.active ?? (part.active !== false),
        outline: partOutline(rowIndex, partIndex),
        source: partSource(rowIndex, partIndex),
      }))
      .filter((item) => item.active);
  }

  /** @param {number} rowIndex */
  function mixedOutline(rowIndex) {
    const r = found?.rows[rowIndex];
    if (!r) return "";
    if (r.kind === "entry" && r.parts.length === 1) return r.outline;
    return activeParts(rowIndex).map((item) => item.outline).join("/");
  }

  /** @param {string} outline */
  function strokeCount(outline) {
    return outline ? outline.split("/").length : 0;
  }

  /** @param {RecipePart} p @param {string} fallback */
  function pieceCopyText(p, fallback) {
    return (p.kind === "command" || p.kind === "shortcut" ? p.note : p.text) || fallback;
  }

  /** @param {AdvancedResult} result */
  function showAdvanced(result) {
    shown = [];
    found = result;
    expanded = new Set();
    picks = result.rows.map((r) => r.parts.map((p) => ({ active: p.active !== false, choice: 0 })));
    fromStroke = result.fromOutline?.outline ?? "";
    copyAll.disabled = result.rows.length === 0;
    const n = result.rows.length;
    summary.innerHTML = result.fromOutline
      ? `<span class="steno search-summary__outline">${esc(result.fromOutline.outline)}</span> writes <span class="search-summary__word">${formatTranslation(result.fromOutline.translation)}</span>`
      : "";
    empty.hidden = n > 0;
    empty.classList.remove("is-error");
    empty.innerHTML = `<p>${esc(ADVANCED_EMPTY[result.status] ?? ADVANCED_EMPTY.none).replace("{text}", () => `“${esc(result.text)}”`)}</p>`;
    list.innerHTML = result.rows.map((r, i) => advancedRow(r, i)).join("");
  }

  /**
   * One way to write the text (search-engine.md §8.4, §10a). An entry is one
   * compact row: its text, all its outlines, its dictionary. A route built
   * from pieces is a header (the outline in colored parts) with one sub-row
   * per piece where chips mix and match the selected outline live.
   * @param {AdvancedRow} r
   * @param {number} index
   */
  function advancedRow(r, index) {
    const text = found?.text ?? "";
    const kind = ROW_KIND_LABEL[r.kind];
    if (r.kind === "entry" && r.parts.length === 1) {
      const p = r.parts[0];
      const copyButton = `<button type="button" class="icon-btn icon-btn--sm search-row__copy" data-copy-entry="${index}"
        aria-label="Copy ${esc(text)} with all its outlines" title="Copy this word with all its outlines: text, Tab, each outline">${icon("copy", { size: 14 })}</button>`;
      return `
        <li class="search-row search-row--advanced">
          <div class="search-row__text">
            <span class="search-row__translation">${partText(p, () => formatTranslation(p.text || text))}</span>
            ${p.kind === "root" ? "" : `<span class="search-row__kind">${esc(PART_LABEL[p.kind] ?? p.kind)}</span>`}
          </div>
          <ul class="search-row__outlines" aria-label="Outlines for ${esc(text)}">${choiceChips(p, pieceCopyText(p, text), true).join("")}${[...new Set(p.sources ?? [p.source])].map((s) => `<li>${sourcePill(s)}</li>`).join("")}</ul>
          <span class="search-row__acts">${p.kind === "folded" ? "" : wordButton(p.translation, p.text || text)}${copyButton}</span>
        </li>`;
    }
    const active = activeParts(index);
    const outline = mixedOutline(index);
    const strokes = strokeCount(outline);
    const sources = [...new Set(active.map((a) => a.source).filter(Boolean))];
    const copyButton = `<button type="button" class="icon-btn icon-btn--sm search-row__copy" data-adv="${index}"
      aria-label="Copy ${esc(outline)}" title="Copy: text, Tab, outline">${icon("copy", { size: 14 })}</button>`;
    const header = active.map((a) => `<span class="search-part search-part--${a.part.kind}${isModule(a.source) ? " is-module" : ""}">${esc(a.outline)}</span>`)
      .join(`<span class="search-part__slash" aria-hidden="true">/</span>`);
    const pieces = r.parts.map((p, partIndex) => {
      const pick = picks[index]?.[partIndex] ?? { active: p.active !== false, choice: 0 };
      const selected = partOutline(index, partIndex);
      const source = partSource(index, partIndex);
      const label = pieceCopyText(p, text);
      const copyPiece = `<button type="button" class="icon-btn icon-btn--sm search-row__copy" data-copy-piece="${index}:${partIndex}"
        aria-label="Copy ${esc(selected)} for ${esc(label)}" title="Copy piece: ${esc(label)}, Tab, ${esc(selected)}">${icon("copy", { size: 14 })}</button>`;
      return `
        <li class="search-piece${pick.active ? "" : " is-dim"}">
          <span class="search-piece__text"><span class="search-part search-part--${p.kind}">${partText(p, () => esc(p.text))}</span></span>
          <span class="search-piece__kind">${esc(PART_LABEL[p.kind] ?? p.kind)}</span>
          <ul class="search-row__outlines" aria-label="Outlines for this piece">${mixChips(p, index, partIndex, pick).join("")}</ul>
          ${sourcePill(source)}
          <span class="search-row__acts">${p.kind === "folded" ? "" : wordButton(p.translation, label)}${copyPiece}</span>
        </li>`;
    }).join("");
    return `
      <li class="search-row search-row--advanced search-row--recipe" data-adv-row="${index}">
        <div class="search-row__text">
          <button type="button" class="chip steno search-outline search-parts${index === 0 ? " is-best" : ""}" data-adv="${index}"
            title="${strokes} ${strokes === 1 ? "stroke" : "strokes"} · click to copy" aria-label="${esc(outline)}, click to copy">${header}</button>
          ${kind ? `<span class="search-row__kind">${kind}</span>` : ""}
        </div>
        <div class="search-row__sources">${sources.map((s) => sourcePill(s)).join("")}</div>
        <span class="search-row__acts">
          <button type="button" class="icon-btn icon-btn--sm search-row__copy" data-word="${esc(text)}"
            aria-label="Add a brief for ${esc(text)}" title="Add your own brief for it, in the Advanced editor">${icon("plus", { size: 14 })}</button>
          ${copyButton}
        </span>
        <ul class="search-recipe" aria-label="Pieces of ${esc(outline)}">${pieces}</ul>
      </li>`;
  }

  /**
   * What a piece is: keycaps for a shortcut, a command by what it does.
   * @param {RecipePart} p @param {() => string} plain
   */
  function partText(p, plain) {
    const shortcut = p.kind === "shortcut" ? parseShortcut(p.translation) : null;
    if (shortcut) return shortcutHtml(shortcut);
    return p.kind === "command" || p.kind === "shortcut" ? esc(p.note) : plain();
  }

  /**
   * A piece's outlines side by side, each copied on click (single-entry rows).
   * @param {RecipePart} p @param {string} text what a copy pairs it with @param {boolean} best mark the first
   * @returns {string[]}
   */
  function choiceChips(p, text, best) {
    return p.choices.map((o, n) => `
      <li><button type="button" class="chip steno search-outline${best && n === 0 ? " is-best" : ""}${o === fromStroke ? " is-typed" : ""}${moduleClass(p, n)}" data-copy-outline="${esc(o)}" data-copy-text="${esc(text)}"
        title="${esc(p.sources?.[n] ?? p.source)} · click to copy">${esc(o)}</button></li>`);
  }

  /** @param {RecipePart} p @param {number} n */
  function moduleClass(p, n) {
    return isModule(p.sources?.[n] ?? p.source) ? " is-module" : "";
  }

  /**
   * Where outlines come from. With `edit` and a file that can be edited (a
   * `.json` dictionary or a built-in module), a button to edit it there.
   * @param {string} source @param {{ file: string, outline: string }} [edit]
   */
  function sourcePill(source, edit) {
    const cls = `search-source${isModule(source) ? " is-module" : ""}`;
    if (!edit || !/\.(json|py)$/.test(edit.file)) return `<span class="${cls}">${esc(source)}</span>`;
    return `<button type="button" class="${cls} search-source--edit" data-edit-file="${esc(edit.file)}" data-edit-outline="${esc(edit.outline)}"
      aria-label="Edit ${esc(edit.outline)} in ${esc(source)}" title="Edit in ${esc(source)}: opens it at ${esc(edit.outline)}">${icon("edit", { size: 11 })}${esc(source)}</button>`;
  }

  /**
   * Selectable chips inside a built recipe card: clicking picks the stroke
   * (and switches mutually exclusive alternatives such as join commands).
   * @param {RecipePart} p @param {number} rowIndex @param {number} partIndex @param {PartPick} pick
   * @returns {string[]}
   */
  function mixChips(p, rowIndex, partIndex, pick) {
    return p.choices.map((o, n) => {
      const on = pick.active && n === pick.choice;
      const from = p.sources?.[n] ?? p.source;
      const hint = `${from} · ${on ? "selected" : p.group ? `click to use ${o}` : `click to select ${o}`}`;
      return `
        <li><button type="button" class="chip steno search-outline${on ? " is-selected" : ""}${moduleClass(p, n)}"
          data-mix-row="${rowIndex}" data-mix-part="${partIndex}" data-mix-choice="${n}"
          aria-pressed="${on}" title="${esc(hint)}">${esc(o)}</button></li>`;
    });
  }

  /**
   * Opens the word in the Advanced editor: every outline of it, from every
   * dictionary, in one place. @param {string} translation as written @param {string} label
   */
  function wordButton(translation, label) {
    return `<button type="button" class="icon-btn icon-btn--sm search-row__copy" data-word="${esc(translation)}"
      aria-label="Edit ${esc(label)} in the Advanced editor" title="Edit every outline of it in one place (Advanced editor)">${icon("edit", { size: 14 })}</button>`;
  }

  /**
   * @param {Results | null} results
   * @param {string} message
   * @param {boolean} [isError]
   */
  function show(results, message, isError = false) {
    if (!results) {
      found = null;
      picks = [];
    }
    shown = byDictionary(results?.found ?? []);
    copyAll.disabled = shown.length === 0;
    if (!results) {
      list.replaceChildren();
      summary.textContent = "";
      fromStroke = "";
      empty.hidden = false;
      empty.classList.toggle("is-error", isError);
      empty.innerHTML = message
        ? `<p>${esc(message)}</p>`
        : `<span class="empty__icon">${icon("search", { size: 28 })}</span>
           <p><strong>Look up any word or stroke</strong></p>
           <p>Type a word to see its outlines, type steno in capitals (KAT), or switch to Raw to stroke directly from your machine.</p>`;
      return;
    }
    const { total, query, fromOutline } = results;
    fromStroke = fromOutline?.outline ?? "";
    const words = results.found.length;
    const count = total === 0 ? "" : total > words ? `${total} matches · showing the best ${words}` : `${total} ${total === 1 ? "match" : "matches"}`;
    summary.innerHTML = fromOutline
      ? `<span class="steno search-summary__outline">${esc(fromOutline.outline)}</span> writes <span class="search-summary__word">${formatTranslation(fromOutline.translation)}</span>${count ? ` · ${count}` : ""}`
      : esc(count);
    empty.hidden = shown.length > 0;
    empty.classList.remove("is-error");
    empty.innerHTML = `<p>Nothing in your dictionaries matches “${esc(query)}”.</p>`;
    list.innerHTML = shown.map((f, i) => row(f, i)).join("");
  }

  /**
   * @param {Found} f
   * @param {number} index
   */
  function row(f, index) {
    const kind = KIND_LABEL[f.kind];
    const best = shortest(f.outlines);
    const chips = f.outlines.map((o, n) => `
      <li><button type="button" class="chip steno search-outline${n === best ? " is-best" : ""}${o.outline === fromStroke ? " is-typed" : ""}${o.status ? ` is-${o.status}` : ""}" data-row="${index}" data-outline="${esc(o.outline)}"
        title="${o.strokes} ${o.strokes === 1 ? "stroke" : "strokes"} · ${esc(o.dictionary)}${o.status ? ` · ${o.status === "added" ? "added" : "edited"} by you` : ""} · click to copy">${esc(o.outline)}</button></li>`);
    const edited = f.outlines.filter((o) => o.status);
    const marks = [...new Set(edited.map((o) => o.status))].map((m) => `<span class="entry-mark entry-mark--${esc(m ?? "")}" title="${m === "added" ? "Added by you: not in the file" : "Edited by you: the file says otherwise"}">${m === "added" ? "added" : "edited"}</span>`).join("");
    const first = f.outlines[0];
    const file = first ? sourcePill(first.dictionary, { file: first.file ?? first.dictionary, outline: first.outline }) : "";
    // The same word from the next dictionary down reads as part of the row above.
    const more = index > 0 && shown[index - 1]?.translation === f.translation;
    return `
      <li class="search-row${more ? " is-more" : ""}">
        ${outlineList(`n${index}`, chips, `Outlines for ${f.text}${first ? ` in ${first.dictionary}` : ""}`, { keep: [best], tail: file })}
        <div class="search-row__text">
          <span class="search-row__translation" title="${esc(f.kind === "command" || f.kind === "shortcut" ? `${f.text} · ${f.translation}` : f.translation)}">${entryText(f)}</span>
          ${kind ? `<span class="search-row__kind">${kind}</span>` : ""}${marks}
        </div>
        ${f.outlines.length ? `<span class="search-row__acts">
          ${edited.length ? `<button type="button" class="icon-btn icon-btn--sm search-row__copy" data-reset-row="${index}"
            aria-label="Reset ${esc(edited.map((o) => o.outline).join(", "))} to the file" title="Back to the file: ${esc(edited.map((o) => `${o.outline} in ${o.dictionary}`).join(", "))}">${icon("undo", { size: 14 })}</button>` : ""}
          ${wordButton(f.translation, f.text)}
          <button type="button" class="icon-btn icon-btn--sm search-row__copy" data-copy-row="${index}"
          aria-label="Copy ${esc(f.text)} with these outlines" title="Copy this row: translation, Tab, each of its outlines">${icon("copy", { size: 14 })}</button></span>` : ""}
      </li>`;
  }

  /** @param {string} text @param {string} what */
  const copy = (text, what) => copyText(text, `Copied ${what}`);

  /** @param {boolean} [fromStroke] */
  const handleInput = (fromStroke = false) => {
    if (!fromStroke) {
      const q = input.value.trim();
      const theory = store.activeTheory();
      if (inputMode === "raw") {
        if (!isPartialStenoQuery(q, theory)) {
          inputMode = "words";
          rawCapture = false;
          manualWords = false;
          drawInputMode();
          syncHold();
        }
      } else if (!q || !isStenoQuery(q, theory)) {
        manualWords = false;
      } else if (!manualWords) {
        inputMode = "raw";
        rawCapture = false;
        drawInputMode();
      }
    }
    window.clearTimeout(timer);
    timer = window.setTimeout(run, DEBOUNCE_MS);
  };
  const onInput = () => handleInput(false);
  /** @param {KeyboardEvent} e */
  const onKey = (e) => {
    if (e.key === "Escape" && input.value) {
      e.stopPropagation();
      input.value = "";
      manualWords = false;
      run();
    } else if (e.key === "Enter") {
      window.clearTimeout(timer);
      run();
    }
  };
  /** @param {MouseEvent} e */
  const onClick = (e) => {
    const target = /** @type {HTMLElement} */ (e.target);
    const edit = /** @type {HTMLElement | null} */ (target.closest("[data-edit-file]"));
    if (edit) {
      navigate("dictionaries", { file: edit.dataset.editFile ?? "", find: edit.dataset.editOutline ?? "" });
      return;
    }
    const reset = /** @type {HTMLElement | null} */ (target.closest("[data-reset-row]"));
    if (reset) {
      resetRow(shown[Number(reset.dataset.resetRow)]);
      return;
    }
    const word = /** @type {HTMLElement | null} */ (target.closest("[data-word]"));
    if (word) {
      navigate("words", { text: word.dataset.word ?? "" });
      return;
    }
    const mix = /** @type {HTMLElement | null} */ (target.closest("[data-mix-row]"));
    if (mix && found) {
      const rowIndex = Number(mix.dataset.mixRow);
      const partIndex = Number(mix.dataset.mixPart);
      const choiceIndex = Number(mix.dataset.mixChoice);
      const r = found.rows[rowIndex];
      const rowPicks = picks[rowIndex];
      const picked = r?.parts[partIndex];
      if (r && rowPicks && picked && rowPicks[partIndex]) {
        rowPicks[partIndex].choice = choiceIndex;
        if (picked.group) {
          r.parts.forEach((part, j) => {
            if (part.group === picked.group && rowPicks[j]) rowPicks[j].active = j === partIndex;
          });
        } else {
          rowPicks[partIndex].active = true;
        }
        const li = /** @type {HTMLElement | null} */ (mix.closest("[data-adv-row]"));
        if (li) {
          li.outerHTML = advancedRow(r, rowIndex);
          const focusChip = /** @type {HTMLElement | null} */ (
            list.querySelector(`[data-mix-row="${rowIndex}"][data-mix-part="${partIndex}"][data-mix-choice="${choiceIndex}"]`)
          );
          focusChip?.focus();
        }
      }
      return;
    }
    const copyPiece = /** @type {HTMLElement | null} */ (target.closest("[data-copy-piece]"));
    if (copyPiece && found) {
      const [rowIndex, partIndex] = (copyPiece.dataset.copyPiece ?? "").split(":").map(Number);
      const p = found.rows[rowIndex]?.parts[partIndex];
      if (p) {
        const outline = partOutline(rowIndex, partIndex);
        const text = pieceCopyText(p, found.text);
        copy(`${text}\t${outline}`, `${text} → ${outline}`);
      }
      return;
    }
    const choice = /** @type {HTMLElement | null} */ (target.closest("[data-copy-outline]"));
    if (choice) {
      const text = choice.dataset.copyText ?? "", outline = choice.dataset.copyOutline ?? "";
      copy(`${text}\t${outline}`, `${text} → ${outline}`);
      return;
    }
    const entry = /** @type {HTMLElement | null} */ (target.closest("[data-copy-entry]"));
    if (entry && found) {
      const p = found.rows[Number(entry.dataset.copyEntry)]?.parts[0];
      if (p) {
        const text = pieceCopyText(p, found.text);
        copy(`${text}\t${p.choices.join("\t")}`, `${text} → ${p.choices.join(", ")}`);
      }
      return;
    }
    const adv = /** @type {HTMLElement | null} */ (target.closest("[data-adv]"));
    if (adv && found) {
      const rowIndex = Number(adv.dataset.adv);
      const outline = mixedOutline(rowIndex);
      copy(`${found.text}\t${outline}`, `${found.text} → ${outline}`);
      return;
    }
    const more = /** @type {HTMLElement | null} */ (target.closest("[data-more]"));
    if (more) {
      const key = more.dataset.more ?? "";
      if (!expanded.delete(key)) expanded.add(key);
      redraw();
      /** @type {HTMLElement | null} */ (list.querySelector(`[data-more="${key}"]`))?.focus();
      return;
    }
    const whole = /** @type {HTMLElement | null} */ (target.closest("[data-copy-row]"));
    if (whole) {
      const f = shown[Number(whole.dataset.copyRow)];
      const outlines = f.outlines.map((o) => o.outline);
      copy(`${f.translation}\t${outlines.join("\t")}`, `${f.text} → ${outlines.join(", ")}`);
      return;
    }
    const chip = /** @type {HTMLElement | null} */ (target.closest("[data-outline]"));
    if (!chip) return;
    const f = shown[Number(chip.dataset.row)];
    const outline = chip.dataset.outline ?? "";
    copy(`${f.translation}\t${outline}`, `${f.text} → ${outline}`);
  };
  /** The row's edited outlines back to their files, all at once in Rust, with one Undo. @param {Found} f */
  async function resetRow(f) {
    const theory = store.get().theory;
    const edited = f.outlines.filter((o) => o.status);
    try {
      const r = await resetEntries(theory, edited.map((o) => ({ file: o.file ?? o.dictionary, stroke: o.outline })));
      toast(`${edited.map((o) => o.outline).join(", ")} ${edited.length === 1 ? "is" : "are"} as in the file again`, {
        action: { label: "Undo", run: () => takeBackAll(theory, r.files).catch((e) => toast(String(e), { tone: "error" })) },
      });
    } catch (error) {
      toast(String(error), { tone: "error" });
    }
    // The engine's revision moves with the reset, and the screen searches again.
  }

  const onCopyAll = () => {
    if (found) {
      const text = found.text;
      const rows = found.rows.map((r, i) => (r.kind === "entry" && r.parts.length === 1
        ? `${pieceCopyText(r.parts[0], text)}\t${r.parts[0].choices.join("\t")}`
        : `${text}\t${mixedOutline(i)}`));
      copy(`${rows.join("\n")}\n`, `${rows.length} ${rows.length === 1 ? "line" : "lines"}`);
      return;
    }
    const lines = shown.filter((f) => f.outlines.length).map((f) => `${f.translation}\t${f.outlines[shortest(f.outlines)].outline}`);
    copy(`${lines.join("\n")}\n`, `${lines.length} ${lines.length === 1 ? "line" : "lines"}`);
  };
  input.addEventListener("input", onInput);
  input.addEventListener("keydown", onKey);
  // Like GoldenDict: coming back to the box (a click, Tab, or the window
  // coming back) selects the last search, so typing starts a new one.
  input.addEventListener("focus", () => {
    input.select();
    syncHold();
  });
  /** @param {FocusEvent} e */
  const onFieldFocusOut = (e) => {
    const next = /** @type {HTMLElement | null} */ (e.relatedTarget);
    if (next && searchField.contains(next)) return;
    releaseHold();
  };
  searchField.addEventListener("focusout", onFieldFocusOut);
  const onWindowBlur = () => releaseHold();
  const onWindowFocus = () => syncHold();
  window.addEventListener("blur", onWindowBlur);
  window.addEventListener("focus", onWindowFocus);
  // The click that focuses the box would drop the caret on its mouseup
  // instead; a click in a box that has focus already places the caret.
  let clickFocus = false;
  input.addEventListener("mousedown", () => { clickFocus = document.activeElement !== input; });
  input.addEventListener("mouseup", (e) => {
    if (clickFocus) e.preventDefault();
    clickFocus = false;
  });
  list.addEventListener("click", onClick);
  copyAll.addEventListener("click", onCopyAll);
  /** @param {MouseEvent} e */
  const onMode = (e) => {
    const button = /** @type {HTMLElement | null} */ (/** @type {HTMLElement} */ (e.target).closest("[data-mode]"));
    const next = /** @type {"normal" | "advanced"} */ (button?.dataset.mode);
    if (!next || next === mode()) return;
    store.update((s) => { s.searchMode = next; });
    drawMode();
    run();
    input.focus();
  };
  root.querySelector(".search-mode")?.addEventListener("click", onMode);
  /** @param {MouseEvent} e */
  const onInputMode = (e) => {
    const button = /** @type {HTMLElement | null} */ (/** @type {HTMLElement} */ (e.target).closest("[data-input-mode]"));
    const next = /** @type {"raw" | "words"} */ (button?.dataset.inputMode);
    if (!next) return;
    const theory = store.activeTheory();
    const validSteno = isStenoQuery(input.value, theory);
    if (next === "raw") {
      inputMode = "raw";
      rawCapture = true;
      manualWords = false;
      drawInputMode();
      input.focus();
      input.select();
      syncHold();
      if (validSteno) run();
      return;
    }
    inputMode = "words";
    rawCapture = false;
    manualWords = validSteno;
    drawInputMode();
    syncHold();
    input.focus();
    run();
  };
  root.querySelector(".search-input-mode")?.addEventListener("click", onInputMode);
  exactCaseBtn.addEventListener("click", () => {
    const next = !exactCase();
    store.update((s) => { s.searchExactCase = next; });
    exactCaseBtn.setAttribute("aria-pressed", String(next));
    run();
    input.focus();
  });

  // Search again when the dictionaries finish loading or the theory changes.
  const unsubscribe = onDictionariesChange(run);
  const unsubscribeStore = store.subscribe((changed) => {
    if (changed.includes("engineOn")) syncHold();
  });

  run();
  input.focus();
  input.select();

  return () => {
    window.clearTimeout(timer);
    runs.drop();
    unsubscribe();
    unsubscribeStore();
    window.removeEventListener("blur", onWindowBlur);
    window.removeEventListener("focus", onWindowFocus);
    releaseHold();
    if (inTauri) invoke("engine_release_search").catch(() => {});
  };
}
