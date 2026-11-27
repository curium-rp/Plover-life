// @ts-check
// Advanced editor, the "one place edit" (today.md §4): one word, and every
// outline that writes it from every dictionary, on one screen. The files
// stay one entry per outline (`"PWAOE/-Z": "bees"`, `"PWAOEZ": "bees"`);
// this screen only groups them, one line per dictionary in stack order:
//
//   bees                                            ┌ Tools ─────────────┐
//   |PWAOEZ| |PWAOE/-Z|  +            main.json     │ what you clicked:  │
//   |PWAOES|             +            user.json     │ steno board, …     │
//
// The search at the top finds a word (Normal search, `core/lookup.js`); its
// matches show in place of the word until one is picked. The word's outlines
// come from Rust `engine_word` (the shadowed ones too, with what hides them).
// The tools on the right follow what was clicked:
//  - an outline: its strokes, a steno board to press keys by hand, what the
//    strokes write now and where (`engine_writes`, with the duplicate tip),
//    Save and Delete (word-stroke-tool.js);
//  - a dictionary's + (or Add outline, or a built way's Add): the same, for
//    a new outline, with the dictionary to add it in;
//  - the word: its text as written, with insert chips, Record keys for a
//    shortcut, and Change everywhere.
// "Other ways to write it" are Advanced search's built routes
// (`engine_search_advanced`). Every change is a normal edit of its own
// dictionary (History, Undo in the toast). Machine strokes go straight into
// a strokes field (`stroke-capture.js`).

import * as store from "../core/state.js";
import { invoke, inTauri } from "../core/tauri.js";
import * as dictionaries from "../core/dictionaries.js";
import { search } from "../core/lookup.js";
import { entryText, KIND_LABEL } from "../core/translation.js";
import { esc } from "../core/dom.js";
import { icon } from "../core/icons.js";
import { toast } from "../core/toast.js";
import { navigate, setParams } from "../core/actions.js";
import { captureStrokes } from "../core/stroke-capture.js";
import { recordShortcut, recordStroke } from "../core/recorders.js";
import { parseShortcut, shortcutHtml, comboWords } from "../core/keycaps.js";
import { braceInput, chipsFor, insertAt, syncMirror } from "../core/brace-field.js";
import { strokeOf, strokeProblem, strokeTool } from "./word-stroke-tool.js";
import { dictionariesLoading, LOADING_MESSAGE, onDictionariesChange } from "../core/engine.js";
import { latest } from "../core/latest.js";

/** @typedef {import("../core/lookup.js").Found} Found */
/** @typedef {import("../core/dictionaries.js").Word} Word */
/** @typedef {import("../core/dictionaries.js").WordOutline} WordOutline */
/** @typedef {import("../core/dictionaries.js").Item} Item */
/**
 * An Advanced search route (backend/src/search/recipe.rs), as much as this screen needs.
 * @typedef {{ outline: string, kind: "entry" | "built" | "phrase" | "spelled" | "words", strokes: number,
 *   parts: { outline: string, kind: string, active?: boolean }[] }} Way
 */
/**
 * What the tools work on: an outline of the word, a new outline, or the word's text.
 * @typedef {{ kind: "outline", file: string, outline: string } | { kind: "new", file: string } | { kind: "text" }} Target
 */

const LIST_LIMIT = 80;
const DEBOUNCE_MS = 120;
/** Built ways shown under the outlines. */
const WAYS = 6;

const WAY_LABEL = /** @type {Record<string, string>} */ ({
  built: "built",
  phrase: "phrase brief",
  spelled: "fingerspelled",
  words: "word by word",
});

/** Kept between visits: coming back shows the last word. */
let lastQuery = "";
let lastWord = "";

/**
 * @param {HTMLElement} root
 * @param {Record<string, string>} params `text`: the word to open (a translation as written); `q`: the search
 * @returns {() => void}
 */
export function mount(root, params) {
  let theory = store.get().theory;
  /** The translation being edited, as written; "" for none. */
  let selected = params.text ?? lastWord;
  let query = params.q ?? params.text ?? lastQuery;
  /** Matches show in place of the word while the search is being typed. */
  let finding = !selected;
  /** @type {Found[]} */
  let matches = [];
  let matchMessage = "";
  let matchTotal = 0;
  /** The search `matches` answer (trimmed): Enter waits for its own. */
  let matchedFor = "";
  /** The search was an outline that is an entry (KAT): no "New word" for it. */
  let matchFromOutline = false;
  /** @type {Word | null} */
  let word = null;
  let wordError = "";
  /** The stack, for which files can be edited and their order. @type {Item[]} */
  let stack = [];
  /** @type {Way[]} */
  let ways = [];
  let waysState = /** @type {"idle" | "loading" | "done" | "none"} */ ("idle");
  /** @type {Target | null} */
  let target = null;
  /** The strokes field of the outline tool, kept across redraws. */
  let strokeDraft = "";
  /** The text field of the text tool. */
  let textDraft = "";
  /**
   * Changes not saved yet, by target (`draftKey`), so going to another
   * outline and back keeps them. Their chip shows a dot. Per word.
   * @type {Map<string, string>}
   */
  const drafts = new Map();
  /** What gets the focus once the word is drawn again (a chip after a delete, the opener after the tools close). */
  let pendingFocus = "";
  /** Edits under way: one at a time, so their commits keep their order. */
  let busy = false;
  /** Newest request wins, for each of: the matches, the word, its ways. */
  const listReq = latest();
  const wordReq = latest();
  const waysReq = latest();
  let listTimer = 0;
  let gone = false;

  root.innerHTML = `
    <header class="view-head">
      <h1 tabindex="-1">Advanced editor <span class="view-head__sub"></span></h1>
    </header>
    <div class="view-body view-body--flush adv-editor">
      <div class="toolbar">
        <div class="search-field">
          ${icon("search", { size: 15 })}
          <input type="search" class="input" data-query placeholder="Find a word to edit, or steno like KAT" aria-label="Find a word to edit"
            spellcheck="false" autocomplete="off" />
        </div>
      </div>
      <div class="adv-editor__body">
        <section class="adv-editor__main" aria-label="Word"></section>
        <aside class="adv-editor__tools" aria-label="Tools"></aside>
      </div>
    </div>`;
  const input = /** @type {HTMLInputElement} */ (root.querySelector("[data-query]"));
  const main = /** @type {HTMLElement} */ (root.querySelector(".adv-editor__main"));
  const tools = /** @type {HTMLElement} */ (root.querySelector(".adv-editor__tools"));
  const sub = /** @type {HTMLElement} */ (root.querySelector(".view-head__sub"));
  input.value = query;

  const remember = () => {
    lastQuery = query;
    lastWord = selected;
    setParams({ ...(selected ? { text: selected } : {}), ...(query ? { q: query } : {}) });
  };

  /** @param {string} file */
  const item = (file) => stack.find((d) => d.file === file || d.name === file);
  /** @param {string} file */
  const nameOf = (file) => item(file)?.name ?? file;
  /** @param {string} file */
  const canEdit = (file) => Boolean(item(file)?.editable);
  /** Files a new outline can go in, top first: the ones that can be edited and are on. */
  const targets = () => stack.filter((d) => d.editable && d.enabled);
  const theoryKeys = () => store.activeTheory();

  /** @param {Target} t */
  const draftKey = (t) => (t.kind === "text" ? "t" : t.kind === "new" ? `n|${t.file}` : `o|${t.file}|${t.outline}`);
  /** What a target's field holds with no change. @param {Target} t */
  const original = (t) => (t.kind === "text" ? word?.translation ?? "" : t.kind === "new" ? "" : t.outline);
  /** Whether the target's field holds a change (strokes compared as steno: kpwh is KPWH). @param {Target} t */
  const changed = (t) => (t.kind === "text" ? textDraft !== original(t) : strokeOf(strokeDraft) !== original(t));
  /** The draft of the target on screen, kept or dropped. */
  function keepDraft() {
    if (!target) return;
    const value = target.kind === "text" ? textDraft : strokeDraft;
    if (changed(target) && value.trim()) drafts.set(draftKey(target), value);
    else drafts.delete(draftKey(target));
  }
  /** A selector for the control that opens a target in the word. @param {Target} t */
  const openerOf = (t) => (t.kind === "text" ? "[data-target-text]"
    : t.kind === "new" ? `[data-add-in="${CSS.escape(t.file)}"]||[data-new-outline]`
      : `[data-file="${CSS.escape(t.file)}"] [data-outline="${CSS.escape(t.outline)}"]`);

  /** The outline tool (word-stroke-tool.js): the strokes field, the board, what they write. */
  const outlineTool = strokeTool(tools, {
    word: () => word,
    target: () => target,
    busy: () => busy,
    gone: () => gone,
    theory: () => theory,
    keys: theoryKeys,
    draft: () => strokeDraft,
    setDraft: (value) => { strokeDraft = value; },
    canEdit,
    nameOf,
    targets,
    order: () => stack.map((d) => d.file),
  });

  // ---------- finding a word ----------

  async function loadList() {
    const current = listReq.next();
    sub.textContent = `· ${store.activeTheory().name}`;
    const q = query.trim();
    matchMessage = "";
    if (!q) {
      matches = [];
      return drawMain();
    }
    if (dictionariesLoading()) {
      matches = [];
      matchMessage = LOADING_MESSAGE;
      // No matches yet is this search's answer: Enter opens the word typed.
      matchedFor = q;
      return drawMain();
    }
    try {
      const results = await search(q, LIST_LIMIT);
      if (!current() || gone) return;
      matches = results.found;
      matchTotal = results.total;
      matchFromOutline = Boolean(results.fromOutline);
    } catch (error) {
      if (!current() || gone) return;
      matches = [];
      matchMessage = String(error);
    }
    matchedFor = q;
    drawMain();
  }

  function matchesHtml() {
    const q = query.trim();
    if (!q) return `<div class="empty"><span class="empty__icon">${icon("edit", { size: 28 })}</span>
      <p><strong>Edit a word in one place</strong></p>
      <p>Find a word above: every outline that writes it, from every dictionary, shows here. Click one to change it in the tools.</p></div>`;
    if (matchMessage) return `<p class="adv-editor__hint">${esc(matchMessage)}</p>`;
    // A word nothing writes yet can be started here.
    const fresh = !matchFromOutline && !matches.some((f) => f.translation === q) ? `
      <li><button type="button" class="adv-match adv-match--new" data-text="${esc(q)}">
        <span class="adv-match__text">${icon("plus", { size: 14 })}<span>New word “${esc(q)}”</span></span>
        <span class="adv-match__meta">Not in your dictionaries yet</span></button></li>` : "";
    const rows = matches.map((f) => {
      const kind = KIND_LABEL[f.kind];
      const n = f.outlines.length;
      return `
        <li><button type="button" class="adv-match" data-text="${esc(f.translation)}" title="${esc(f.translation)}">
          <span class="adv-match__text">${entryText(f)}</span>
          <span class="adv-match__outlines steno">${f.outlines.slice(0, 4).map((o) => esc(o.outline)).join("  ")}${n > 4 ? `  +${n - 4}` : ""}</span>
          <span class="adv-match__meta">${kind ? `${kind} · ` : ""}${n} ${n === 1 ? "outline" : "outlines"}</span></button></li>`;
    }).join("");
    const count = matchTotal > matches.length ? `Best ${matches.length} of ${matchTotal}` : `${matchTotal} ${matchTotal === 1 ? "word" : "words"}`;
    return `<p class="adv-editor__hint">${matches.length ? `${count} · Enter or click to edit` : "No word matches."}${selected ? ` · Esc goes back to “${esc(selected)}”` : ""}</p>
      <ul class="adv-matches" aria-label="Words">${fresh}${rows}</ul>`;
  }

  // ---------- the word ----------

  async function loadStack() {
    try {
      stack = (await dictionaries.list(theory)).items;
    } catch {
      stack = [];
    }
  }

  async function loadWord() {
    const current = wordReq.next();
    if (!selected) {
      word = null;
      return drawAll();
    }
    try {
      const [found] = await Promise.all([dictionaries.word(theory, selected), loadStack()]);
      if (!current() || gone) return;
      word = found;
      wordError = "";
    } catch (error) {
      if (!current() || gone) return;
      word = null;
      wordError = String(error);
    }
    // The outline the tools had may be gone (deleted elsewhere, an undo).
    // Not while it is being saved: its old strokes are gone until the save says where it went.
    if (!busy && target?.kind === "outline" && !word?.outlines.some((o) => target?.kind === "outline" && o.file === target.file && o.outline === target.outline)) {
      drafts.delete(draftKey(target));
      target = null;
    }
    drawAll();
  }

  /** Advanced search's built routes for the word: ways it could be written that are not entries. */
  async function loadWays() {
    const current = waysReq.next();
    ways = [];
    if (!inTauri || !selected || !word || !/^(word|punctuation)$/.test(word.kind) || !word.text.trim()) {
      waysState = "idle";
      return drawWays();
    }
    waysState = "loading";
    drawWays();
    try {
      /** @type {{ rows: Way[] }} */
      const result = JSON.parse(String(await invoke("engine_search_advanced", { text: selected })));
      if (!current() || gone) return;
      const have = new Set(word.outlines.map((o) => o.outline));
      ways = result.rows.filter((r) => r.kind !== "entry" && !have.has(r.outline)).slice(0, WAYS);
      waysState = ways.length ? "done" : "none";
    } catch (error) {
      if (!current() || gone || String(error) === "retired") return;
      waysState = "none";
    }
    drawWays();
  }

  /** Each dictionary with outlines, in stack order (Rust sends them so). */
  function groups() {
    /** @type {Map<string, WordOutline[]>} */
    const by = new Map();
    for (const o of word?.outlines ?? []) by.set(o.file, [...(by.get(o.file) ?? []), o]);
    return [...by];
  }

  /** Both sides again. A field in the tools keeps the focus and its caret. */
  function drawAll() {
    drawMain();
    const a = /** @type {HTMLInputElement | null} */ (document.activeElement);
    const key = a && tools.contains(a) ? (a.matches("[data-stroke]") ? "[data-stroke]" : a.matches("[data-text-field]") ? "[data-text-field]" : "") : "";
    const caret = key && a ? [a.selectionStart ?? 0, a.selectionEnd ?? 0] : [0, 0];
    drawTools();
    const field = key ? /** @type {HTMLInputElement | null} */ (tools.querySelector(key)) : null;
    if (field) {
      field.focus();
      field.setSelectionRange(Math.min(caret[0], field.value.length), Math.min(caret[1], field.value.length));
    } else if (pendingFocus && word && !finding) {
      // Once the word is on screen: the first of the selectors ("||") that is there, else the search.
      const next = pendingFocus.split("||").map((s) => /** @type {HTMLElement | null} */ (main.querySelector(s))).find(Boolean);
      pendingFocus = "";
      (next ?? input).focus();
    }
  }

  function drawMain() {
    main.classList.toggle("is-finding", finding);
    if (finding) {
      main.innerHTML = matchesHtml();
      return;
    }
    if (!word) {
      main.innerHTML = `<div class="empty${wordError ? " is-error" : ""}"><p>${esc(wordError || "Loading…")}</p></div>`;
      return;
    }
    const lines = groups();
    const kind = KIND_LABEL[word.kind];
    const off = word.outlines.filter((o) => o.shadowedBy).length;
    const summary = word.outlines.length
      ? `${word.outlines.length} ${word.outlines.length === 1 ? "outline" : "outlines"} in ${lines.length} ${lines.length === 1 ? "dictionary" : "dictionaries"}${off ? ` · ${off} off` : ""}`
      : "No outline writes it yet.";
    const textOn = target?.kind === "text";
    const textDraftOn = textOn ? textDraft !== word.translation : drafts.has("t");
    main.innerHTML = `
      <div class="adv-word">
        <div class="adv-word__head">
          <button type="button" class="adv-word__title${textOn ? " is-target" : ""}${textDraftOn ? " has-draft" : ""}" data-target-text aria-pressed="${textOn}"
            title="Edit the text: what every outline below writes${textDraftOn ? " (changed, not saved)" : ""}">${entryText(word)}${icon("edit", { size: 14 })}</button>
          ${kind ? `<span class="search-row__kind">${esc(kind)}</span>` : ""}
          <span class="adv-word__meta">${esc(summary)}</span>
          ${targets().length ? `<button type="button" class="btn btn--sm" data-new-outline>${icon("plus", { size: 14 })}<span>Add outline</span></button>` : ""}
        </div>
        ${lines.length ? `<ul class="adv-lines">${lines.map(([file, outlines]) => line(file, outlines)).join("")}</ul>` : ""}
        <section class="adv-ways" data-ways hidden></section>
      </div>`;
    drawWays();
  }

  /**
   * One dictionary's outlines on one line, its file at the end. An outline
   * another dictionary hides is struck through, with a note under the line.
   * @param {string} file @param {WordOutline[]} outlines
   */
  function line(file, outlines) {
    const name = outlines[0].dictionary;
    const editable = canEdit(file);
    const module = dictionaries.isModule(name);
    const chips = outlines.map((o) => {
      const on = target?.kind === "outline" && target.file === file && target.outline === o.outline;
      const draft = on ? strokeOf(strokeDraft) !== o.outline : drafts.has(`o|${file}|${o.outline}`);
      const state = o.shadowedBy ? `off: ${o.shadowedBy} has it (“${o.shadowText}”) and wins` : "on";
      const mark = o.status === "added" ? " · added by you" : o.status === "changed" ? " · edited by you" : "";
      return `
        <li class="adv-outline${o.shadowedBy ? " is-off" : ""}${o.status ? ` is-${o.status}` : ""}">
          <button type="button" class="chip steno adv-chip${module ? " is-module" : ""}${on ? " is-target" : ""}${draft ? " has-draft" : ""}" data-outline="${esc(o.outline)}" aria-pressed="${on}"
            title="${o.strokes} ${o.strokes === 1 ? "stroke" : "strokes"} · ${esc(state)}${mark}${draft ? " · changed, not saved" : ""}${editable ? " · click to edit, Delete removes it" : ` · ${esc(name)} can't be edited`}"
            aria-label="${esc(o.outline)}, ${esc(state)}${mark}${draft ? ", changed, not saved" : ""}">${esc(o.outline)}</button>
        </li>`;
    }).join("");
    const adding = target?.kind === "new" && target.file === file;
    const offNotes = outlines.filter((o) => o.shadowedBy).map((o) =>
      `<p class="adv-line__note"><span class="tip-mark" aria-hidden="true">!</span>${esc(o.outline)} is off: ${esc(o.shadowedBy)} has it (“${esc(o.shadowText)}”) and wins.</p>`).join("");
    return `
      <li class="adv-line" data-file="${esc(file)}">
        <ul class="adv-line__outlines" aria-label="From ${esc(name)}">
          ${chips}
          ${editable ? `<li><button type="button" class="icon-btn icon-btn--sm adv-line__add${adding ? " is-target" : ""}" data-add-in="${esc(file)}"
            aria-label="Add an outline in ${esc(name)}" title="Add an outline in ${esc(name)}">${icon("plus", { size: 14 })}</button></li>` : ""}
        </ul>
        <button type="button" class="search-source search-source--edit${module ? " is-module" : ""}" data-open-file="${esc(file)}"
          data-open-outline="${esc(outlines[0].outline)}" title="Open ${esc(name)} in Dictionaries">${icon("book", { size: 11 })}${esc(name)}</button>
        ${offNotes}
      </li>`;
  }

  function drawWays() {
    const host = /** @type {HTMLElement | null} */ (main.querySelector("[data-ways]"));
    if (!host) return;
    host.hidden = waysState === "idle";
    if (host.hidden) return;
    const head = `<h3 class="eyebrow">Other ways to write it</h3>`;
    if (waysState === "loading") {
      host.innerHTML = `${head}<p class="adv-editor__hint">Looking for built ways…</p>`;
      return;
    }
    if (waysState === "none") {
      host.innerHTML = `${head}<p class="adv-editor__hint">No built way to write it that is not an outline already.</p>`;
      return;
    }
    host.innerHTML = `${head}
      <ul class="adv-ways__list">${ways.map((w, i) => {
        const parts = w.parts.filter((p) => p.active !== false)
          .map((p) => `<span class="search-part search-part--${esc(p.kind)}">${esc(p.outline)}</span>`)
          .join(`<span class="search-part__slash" aria-hidden="true">/</span>`);
        return `
          <li class="adv-way">
            <span class="chip steno search-parts">${parts || esc(w.outline)}</span>
            <span class="search-row__kind">${esc(WAY_LABEL[w.kind] ?? w.kind)} · ${w.strokes} ${w.strokes === 1 ? "stroke" : "strokes"}</span>
            <button type="button" class="btn btn--sm" data-use-way="${i}" ${targets().length ? "" : "disabled"}
              title="Make ${esc(w.outline)} an outline of this word: pick the dictionary in the tools">${icon("plus", { size: 14 })}<span>Add</span></button>
          </li>`;
      }).join("")}</ul>`;
  }

  // ---------- the tools ----------

  function drawTools() {
    if (!word || finding || !target) {
      tools.innerHTML = `
        <div class="adv-tools__empty">
          <span class="empty__icon">${icon("keyboard", { size: 24 })}</span>
          <p><strong>Tools</strong></p>
          <p>${word && !finding
            ? "Click an outline to change its strokes, the word to change its text, or + to add an outline."
            : "Pick a word: the tools for what you click on it show here."}</p>
        </div>`;
      return;
    }
    if (target.kind === "text") return drawTextTool();
    outlineTool.draw();
  }

  /** The text tool: what every outline writes, as written. */
  function drawTextTool() {
    if (!word) return;
    const edits = word.outlines.filter((o) => canEdit(o.file));
    const files = new Set(edits.map((o) => o.file)).size;
    const chips = chipsFor(word.kind === "shortcut" || word.kind === "command" ? "commands" : "words");
    tools.innerHTML = `
      <div class="adv-tools__head">
        <h2 class="adv-tools__title">Text</h2>
        <button type="button" class="icon-btn icon-btn--sm" data-close-tool aria-label="Close the tools" title="Close (Esc)">${icon("close", { size: 14 })}</button>
      </div>
      <div class="adv-tools__body">
        <label class="adv-field"><span class="adv-field__label">What the outlines write, as written</span>
          ${braceInput(`type="text" data-text-field value="${esc(textDraft)}" spellcheck="false" autocomplete="off" aria-label="Text, as written" ${edits.length ? "" : "readonly"}`)}
        </label>
        <div class="adv-field"><span class="adv-field__label">Insert</span>
          <div class="adv-chips" role="toolbar" aria-label="Insert">${chips.map((c, i) =>
            `<button type="button" class="chip steno" data-insert="${i}" title="${esc(c.title)}" ${edits.length ? "" : "disabled"}>${esc(c.label)}</button>`).join("")}</div>
        </div>
        <div class="adv-field"><span class="adv-field__label">Shortcut</span>
          <div class="adv-field__row">
            <span class="adv-keys" data-keys></span>
            <button type="button" class="btn btn--sm" data-record-keys ${edits.length ? "" : "disabled"} title="Press the keys this stroke should press">${icon("keyboard", { size: 14 })}<span>Record keys</span></button>
          </div>
        </div>
        <p class="adv-editor__hint">${edits.length
          ? `Change everywhere: ${edits.length} ${edits.length === 1 ? "outline" : "outlines"} in ${files} ${files === 1 ? "dictionary" : "dictionaries"} will write it, all at once; one Undo takes it back.`
          : word.outlines.length ? "None of its dictionaries can be edited." : "No outline writes it yet: add one first."}</p>
      </div>
      <div class="adv-tools__foot">
        <button type="button" class="btn btn--primary" data-rename>${icon("check", { size: 15 })}<span>Change everywhere</span></button>
        <button type="button" class="btn btn--ghost" data-text-reset>Reset</button>
      </div>`;
    const field = /** @type {HTMLInputElement} */ (tools.querySelector("[data-text-field]"));
    syncMirror(field);
    syncText();
  }

  function syncText() {
    if (!word) return;
    const shortcut = parseShortcut(textDraft);
    const keys = /** @type {HTMLElement | null} */ (tools.querySelector("[data-keys]"));
    if (keys) {
      keys.innerHTML = shortcut ? shortcutHtml(shortcut) : `<span class="adv-editor__hint">Not a shortcut</span>`;
      keys.title = shortcut ? `Keys: ${comboWords(shortcut.combo)}` : "";
    }
    const editable = word.outlines.some((o) => canEdit(o.file));
    const ready = textDraft !== word.translation && Boolean(textDraft.trim());
    const rename = /** @type {HTMLButtonElement | null} */ (tools.querySelector("[data-rename]"));
    if (rename) rename.disabled = busy || !editable || !ready;
    const reset = /** @type {HTMLButtonElement | null} */ (tools.querySelector("[data-text-reset]"));
    if (reset) reset.disabled = textDraft === word.translation;
  }

  /**
   * Shows the tools for `next` (null: none). What was typed for the target
   * left is kept as its draft; `next` gets its own draft back, or `stroke`.
   * The field gets the focus with all of it selected, so a stroke written
   * on the machine (or typing) replaces it. Closing puts the focus back on
   * what opened the tools.
   * @param {Target | null} next @param {{ stroke?: string, focus?: boolean }} [options]
   */
  function setTarget(next, { stroke, focus = true } = {}) {
    const same = Boolean(next && target && draftKey(next) === draftKey(target));
    if (same && stroke === undefined) {
      /** @type {HTMLInputElement | null} */ (tools.querySelector("[data-stroke], [data-text-field]"))?.focus();
      return;
    }
    keepDraft();
    const left = target;
    target = next;
    outlineTool.resetBoard();
    if (next?.kind === "text") textDraft = drafts.get("t") ?? original(next);
    else if (next) strokeDraft = stroke ?? drafts.get(draftKey(next)) ?? original(next);
    if (!next && left && focus) pendingFocus = openerOf(left);
    drawAll();
    if (!next || !focus) return;
    const field = /** @type {HTMLInputElement | null} */ (tools.querySelector(next.kind === "text" ? "[data-text-field]" : "[data-stroke]"));
    if (!field) return;
    field.focus();
    if (!field.readOnly) field.select();
  }

  // ---------- edits ----------

  /**
   * One edit of one dictionary, then says so with Undo (this edit taken
   * back by its batch, never whatever is newest). One at a time.
   * @param {string} file @param {import("../core/dictionaries.js").EntryEdit} change @param {string} message
   * @returns {Promise<boolean>} whether it landed
   */
  async function apply(file, change, message) {
    if (busy) return false;
    busy = true;
    const forTheory = theory;
    try {
      const saved = await dictionaries.edit(forTheory, file, change);
      const undo = async () => {
        await dictionaries.takeBack(forTheory, file, saved.batch).catch((e) => toast(String(e), { tone: "error" }));
        if (!gone) refresh();
      };
      toast(message, saved.batch ? { action: { label: "Undo", run: undo } } : {});
      return true;
    } catch (error) {
      toast(String(error), { tone: "error" });
      return false;
    } finally {
      busy = false;
    }
  }

  /**
   * Save or Add in the outline tool. Checked again here, as Enter gets here
   * without the button: strokes of the theory's keys, a file that can be edited.
   */
  async function saveStroke() {
    if (!word || !target || target.kind === "text") return;
    const from = target;
    const stroke = strokeOf(strokeDraft);
    const file = from.file;
    if (!(from.kind === "new" || canEdit(file)) || strokeProblem(stroke, theoryKeys()).message || (from.kind === "outline" && stroke === from.outline)) return;
    const name = nameOf(file);
    const translation = word.translation;
    const change = from.kind === "outline" ? { key: from.outline, expected: translation, stroke, translation } : { stroke, translation };
    const ok = await apply(file, change, from.kind === "outline" ? `${from.outline} is now ${stroke} in ${name}` : `Added ${stroke} in ${name}`);
    if (ok) {
      drafts.delete(draftKey(from));
      // The tools follow the outline to its new strokes, unless another target was picked meanwhile.
      if (target === from) target = { kind: "outline", file, outline: stroke };
    }
    if (!gone) refresh();
  }

  /** @param {string} file @param {string} outline */
  async function remove(file, outline) {
    if (!word || !canEdit(file) || busy) return;
    const ok = await apply(file, { key: outline, expected: word.translation }, `Deleted ${outline} from ${nameOf(file)}`);
    if (ok) {
      const key = `o|${file}|${outline}`;
      drafts.delete(key);
      // The tools close only if they were on the deleted outline.
      if (target && draftKey(target) === key) target = null;
      // The focus goes to the next outline of that dictionary, else its +, else Add outline.
      const at = CSS.escape(file);
      pendingFocus = [`[data-file="${at}"] [data-outline]`, `[data-add-in="${at}"]`, "[data-new-outline]"].join("||");
    }
    if (!gone) refresh();
  }

  /**
   * Every outline that can be edited writes the new text: one change in
   * Rust (`dict_change_everywhere`), all of it or none, one Undo.
   */
  async function rename() {
    if (!word || busy) return;
    const next = textDraft;
    if (!next.trim() || next === word.translation) return;
    const old = word.translation;
    const forTheory = theory;
    busy = true;
    let ok = false;
    try {
      const r = await dictionaries.changeEverywhere(forTheory, old, next);
      ok = true;
      const n = r.changed;
      const files = r.files.length;
      // Undo goes back to the old word: the new one would have nothing left.
      const undo = async () => {
        await dictionaries.takeBackAll(forTheory, r.files).catch((e) => toast(String(e), { tone: "error" }));
        if (gone) return;
        if (selected === next) select(old);
        else refresh();
      };
      toast(`${n} ${n === 1 ? "outline" : "outlines"}${files > 1 ? ` in ${files} dictionaries` : ""} now ${n === 1 ? "writes" : "write"} “${next}”`,
        files ? { action: { label: "Undo", run: undo } } : {});
    } catch (error) {
      toast(String(error), { tone: "error" });
    }
    busy = false;
    if (ok && !gone && selected === old) {
      select(next);
      target = { kind: "text" };
      textDraft = next;
    } else if (!gone) refresh();
  }

  // ---------- choosing a word ----------

  /** @param {string} text */
  function select(text) {
    if (text !== selected) {
      selected = text;
      target = null;
      word = null;
      waysState = "idle";
      drafts.clear();
      pendingFocus = "";
    }
    finding = false;
    query = text;
    input.value = text;
    remember();
    drawAll();
    loadWord().then(() => {
      if (gone || selected !== text) return;
      // A word nothing writes yet: straight to adding its first outline.
      const top = targets()[0];
      if (word && !word.outlines.length && !target && top) setTarget({ kind: "new", file: top.file });
      loadWays();
    });
  }

  /** After an edit, or the stack changed: the word and its ways again. */
  function refresh() {
    if (finding) loadList();
    loadWord().then(() => {
      // The built ways skip the outlines the word has, so they follow its edits.
      if (!gone && word && waysState !== "idle") loadWays();
    });
  }

  /** Back from the matches to the word, if there is one. */
  function stopFinding() {
    if (!selected) return false;
    finding = false;
    query = selected;
    input.value = selected;
    remember();
    drawAll();
    return true;
  }

  // ---------- events ----------

  input.addEventListener("input", () => {
    query = input.value;
    finding = true;
    remember();
    drawTools();
    window.clearTimeout(listTimer);
    listTimer = window.setTimeout(loadList, DEBOUNCE_MS);
  });
  input.addEventListener("keydown", async (event) => {
    if (event.key === "Enter") {
      // The word typed if it is there (or new), else the best match: of
      // this search, so a quick Enter waits for it rather than using the last.
      const q = query.trim();
      if (!q) return;
      if (matchedFor !== q) {
        window.clearTimeout(listTimer);
        await loadList();
        if (gone || query.trim() !== q || matchedFor !== q) return;
      }
      const exact = matches.find((f) => f.translation === q);
      select(exact?.translation ?? (matches[0] && !/\p{Ll}/u.test(q) ? matches[0].translation : q));
    } else if (event.key === "ArrowDown" && finding) {
      event.preventDefault();
      /** @type {HTMLElement | null} */ (main.querySelector(".adv-match"))?.focus();
    } else if (event.key === "Escape" && finding && selected) {
      // Not the search box's own Escape, which would empty it again after going back.
      event.preventDefault();
      event.stopPropagation();
      stopFinding();
    }
  });
  input.addEventListener("focus", () => input.select());

  main.addEventListener("keydown", (event) => {
    const t = /** @type {HTMLElement} */ (event.target);
    if (t.matches(".adv-match") && (event.key === "ArrowDown" || event.key === "ArrowUp")) {
      const items = /** @type {HTMLElement[]} */ ([...main.querySelectorAll(".adv-match")]);
      const i = items.indexOf(t);
      event.preventDefault();
      if (event.key === "ArrowUp" && i === 0) input.focus();
      else items[Math.min(items.length - 1, i + (event.key === "ArrowDown" ? 1 : -1))]?.focus();
    } else if (t.matches("[data-outline]") && (event.key === "Delete" || event.key === "Backspace")) {
      const file = /** @type {HTMLElement | null} */ (t.closest("[data-file]"))?.dataset.file ?? "";
      event.preventDefault();
      remove(file, t.dataset.outline ?? "");
    }
  });

  main.addEventListener("click", (event) => {
    const t = /** @type {HTMLElement} */ (event.target);
    /** @param {string} selector */
    const hit = (selector) => /** @type {HTMLElement | null} */ (t.closest(selector));
    const match = hit("[data-text]");
    if (match) return select(match.dataset.text ?? "");
    const file = hit("[data-file]")?.dataset.file ?? "";
    const outline = hit("[data-outline]");
    if (outline) return setTarget({ kind: "outline", file, outline: outline.dataset.outline ?? "" });
    const addIn = hit("[data-add-in]");
    if (addIn) return setTarget({ kind: "new", file: addIn.dataset.addIn ?? "" });
    if (hit("[data-new-outline]")) return setTarget({ kind: "new", file: targets()[0]?.file ?? "" });
    if (hit("[data-target-text]")) return setTarget(target?.kind === "text" ? null : { kind: "text" });
    const open = hit("[data-open-file]");
    if (open) return navigate("dictionaries", { file: open.dataset.openFile ?? "", find: open.dataset.openOutline ?? "" });
    const way = hit("[data-use-way]");
    const w = way ? ways[Number(way.dataset.useWay)] : undefined;
    if (w) setTarget({ kind: "new", file: targets()[0]?.file ?? "" }, { stroke: w.outline });
  });

  tools.addEventListener("click", async (event) => {
    const t = /** @type {HTMLElement} */ (event.target);
    /** @param {string} selector */
    const hit = (selector) => /** @type {HTMLElement | null} */ (t.closest(selector));
    if (hit("[data-close-tool]")) return setTarget(null);
    const key = /** @type {HTMLElement | null} */ (t.closest("[data-key]"));
    if (key) {
      if (!key.closest(".is-disabled")) outlineTool.toggleKey(key.dataset.key ?? "");
      return;
    }
    const pick = hit("[data-pick]");
    if (pick) return outlineTool.pick(Number(pick.dataset.pick));
    if (hit("[data-stroke-add]")) return outlineTool.addStroke();
    if (hit("[data-stroke-pop]")) return outlineTool.popStroke();
    // A recorder answers later: only into the target it was opened for.
    const was = target;
    const recordS = hit("[data-record-stroke]");
    if (recordS) {
      const got = await recordStroke(recordS);
      if (got && !gone && target === was) {
        strokeDraft = got;
        drawTools();
      }
      return;
    }
    if (hit("[data-save-stroke]")) return void saveStroke();
    if (hit("[data-delete]") && target?.kind === "outline") return void remove(target.file, target.outline);
    const open = hit("[data-open-file]");
    if (open) return navigate("dictionaries", { file: open.dataset.openFile ?? "", find: open.dataset.openOutline ?? "" });
    const textField = /** @type {HTMLInputElement | null} */ (tools.querySelector("[data-text-field]"));
    const insert = hit("[data-insert]");
    if (insert && textField && word) {
      const chips = chipsFor(word.kind === "shortcut" || word.kind === "command" ? "commands" : "words");
      textField.focus();
      insertAt(textField, chips[Number(insert.dataset.insert)].insert);
      return;
    }
    const recordK = hit("[data-record-keys]");
    if (recordK && textField) {
      const got = await recordShortcut(recordK, textDraft);
      if (got !== null && !gone && target === was) {
        textDraft = got;
        drawTools();
      }
      return;
    }
    if (hit("[data-rename]")) return void rename();
    if (hit("[data-text-reset]") && textField && word) {
      textField.value = word.translation;
      textField.dispatchEvent(new Event("input", { bubbles: true }));
    }
  });
  // Board keys and insert chips don't take the focus from the field.
  tools.addEventListener("mousedown", (event) => {
    if (/** @type {HTMLElement} */ (event.target).closest("[data-key], [data-insert], [data-pick]")) event.preventDefault();
  });

  tools.addEventListener("input", (event) => {
    const field = /** @type {HTMLInputElement} */ (event.target);
    if (field.matches("[data-stroke]")) {
      strokeDraft = field.value;
      outlineTool.sync();
    } else if (field.matches("[data-text-field]")) {
      textDraft = field.value;
      syncMirror(field);
      syncText();
    }
  });
  tools.addEventListener("change", (event) => {
    const field = /** @type {HTMLSelectElement} */ (event.target);
    if (!field.matches("[data-add-to]") || target?.kind !== "new") return;
    target = { kind: "new", file: field.value };
    drawMain();
    outlineTool.writes();
  });
  tools.addEventListener("keydown", (event) => {
    const field = /** @type {HTMLElement} */ (event.target);
    // A board key is a toggle: Enter or Space presses it.
    if ((event.key === "Enter" || event.key === " ") && field.matches?.("[data-key]")) {
      event.preventDefault();
      if (!field.closest(".is-disabled")) outlineTool.toggleKey(field.dataset.key ?? "");
      return;
    }
    if (event.key === "Escape") {
      event.preventDefault();
      event.stopPropagation();
      // In a changed field, Escape first puts it back; then it closes the tools.
      if (target && changed(target) && field.matches("[data-stroke], [data-text-field]")) {
        const box = /** @type {HTMLInputElement} */ (field);
        box.value = original(target);
        box.dispatchEvent(new Event("input", { bubbles: true }));
        box.select();
        return;
      }
      setTarget(null);
      return;
    }
    if (event.key !== "Enter") return;
    if (field.matches("[data-stroke]")) {
      event.preventDefault();
      saveStroke();
    } else if (field.matches("[data-text-field]")) {
      event.preventDefault();
      rename();
    }
  });

  const stopCapture = captureStrokes(tools, ".word-stroke");

  // Again when the dictionaries change (an edit here or elsewhere, a load)
  // or the theory does. What is typed in the tools stays.
  const unsubscribe = onDictionariesChange(() => {
    if (store.get().theory !== theory) {
      theory = store.get().theory;
      target = null;
      drafts.clear();
      sub.textContent = `· ${store.activeTheory().name}`;
    }
    refresh();
  });

  sub.textContent = `· ${store.activeTheory().name}`;
  if (selected && !finding) select(selected);
  else {
    drawAll();
    loadList();
  }
  if (!params.text) input.focus();

  return () => {
    gone = true;
    window.clearTimeout(listTimer);
    outlineTool.stop();
    stopCapture();
    unsubscribe();
  };
}
