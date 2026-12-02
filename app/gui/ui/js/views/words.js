// @ts-check
// Advanced editor, the "one place edit" (today.md §4): one word, and every
// outline that writes it from every dictionary, on one screen. The files
// stay one entry per outline (`"PWAOE/-Z": "bees"`, `"PWAOEZ": "bees"`);
// this screen only groups them, one line per dictionary in stack order:
//
//   [ 🔍 Find a word or steno...         Advanced editor | Lapwing ]
//   bees   3 outlines in 2 dictionaries
//   [ in main.json ] [ PWAOEZ                 ] [●]  [Del] [Discard] [Save] [×]
//   ┌ Outlines ───────────────────┬ Translate output ──────────────┐
//   │ |PWAOEZ| |PWAOE/-Z|   main  │ bees                           │
//   │ |PWAOES|              user  │ [ bees                       ] │
//   │                             │ PWAOEZ writes: bees (wins)     │
//   └─────────────────────────────┴────────────────────────────────┘
//   Other ways to write it …
//
// Focus drives the toolbar automatically: clicking an outline on the left
// lights up Outline tools and dims other files; clicking the Translate box
// on the right lights up Translate tools (formatting chips + Record keys)
// and dims the Outlines pane. Manual Save (`Save` or `Ctrl+S`, not `Enter`)
// is the default, with an Office-style unsaved popup when leaving.

import * as store from "../core/state.js";
import { invoke, inTauri } from "../core/tauri.js";
import * as dictionaries from "../core/dictionaries.js";
import { search } from "../core/lookup.js";
import { entryText, formatTranslation, KIND_LABEL } from "../core/translation.js";
import { esc } from "../core/dom.js";
import { icon } from "../core/icons.js";
import { toast } from "../core/toast.js";
import { navigate, setParams } from "../core/actions.js";
import { captureStrokes } from "../core/stroke-capture.js";
import { recordShortcut } from "../core/recorders.js";
import { parseShortcut, shortcutHtml, comboWords } from "../core/keycaps.js";
import { braceInput, commandMenuItems, insertAt, smartInsert, syncMirror, wordCommandMenuItems } from "../core/brace-field.js";
import { openMenu } from "../core/popover.js";
import { strokeOf, strokeProblem, strokeTool } from "./word-stroke-tool.js";
import { dictionariesLoading, LOADING_MESSAGE, onDictionariesChange } from "../core/engine.js";
import { askUnsaved, setLeaveGuard } from "../core/unsaved.js";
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
 * What the tools work on: an outline of the word, or the word's translation text.
 * @typedef {{ kind: "outline", file: string, outline: string } | { kind: "text" }} Target
 */

const LIST_LIMIT = 80;
const DEBOUNCE_MS = 120;
/** Built ways shown under the split. */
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
  /** Matches show in place of the word while the search is being typed. */
  let finding = !selected;
  let query = finding ? (params.q ?? lastQuery) : "";
  /** @type {Found[]} */
  let matches = [];
  let matchMessage = "";
  let matchTotal = 0;
  /** The search `matches` answer (trimmed): Enter waits for its own. */
  let matchedFor = "";
  /** @type {Word | null} */
  let word = null;
  let wordError = "";
  /** The stack, for which files can be edited and their order. @type {Item[]} */
  let stack = [];
  /** Common commands from Rust (`labels::COMMON_COMMANDS`), filtered for the menu. @type {{ translation: string, label: string }[]} */
  let commands = [];
  /** @type {Way[]} */
  let ways = [];
  let waysState = /** @type {"idle" | "loading" | "done" | "none"} */ ("idle");
  /** @type {Target | null} */
  let target = null;
  /** The strokes field of the outline tool, kept across redraws. */
  let strokeDraft = "";
  /** The text field inside the right-hand Translate Output pane. */
  let textDraft = "";
  /**
   * Changes not saved yet, by target (`draftKey`), so going to another
   * outline or translation keeps them. Their chip/pane shows a dot. Per word.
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

  const autoSave = () => Boolean(store.get().settings.logging.editorAutoSave);
  const requireBoth = () => store.get().settings.logging.editorRequireBoth !== false;

  root.innerHTML = `
    <div class="view-body view-body--flush adv-editor">
      <div class="toolbar adv-search-bar">
        <div class="search-field adv-search-field">
          ${icon("search", { size: 15 })}
          <input type="search" class="input" data-query placeholder="Find a word to edit, or steno like KAT" aria-label="Find a word to edit"
            spellcheck="false" autocomplete="off" />
          <span class="adv-search-badge" aria-hidden="true">
            <span class="adv-search-badge__title">Advanced editor</span>
            <span class="adv-search-badge__sep">|</span>
            <span class="adv-search-badge__theory" data-theory-name></span>
          </span>
        </div>
      </div>
      <div class="adv-word-bar" data-word-bar hidden></div>
      <div class="toolbar adv-tools-bar" data-tools hidden></div>
      <div class="adv-editor__body">
        <section class="adv-editor__main" aria-label="Editor"></section>
      </div>
    </div>`;
  const searchField = /** @type {HTMLElement} */ (root.querySelector(".adv-search-field"));
  const input = /** @type {HTMLInputElement} */ (root.querySelector("[data-query]"));
  const theoryName = /** @type {HTMLElement} */ (root.querySelector("[data-theory-name]"));
  const wordBar = /** @type {HTMLElement} */ (root.querySelector("[data-word-bar]"));
  const tools = /** @type {HTMLElement} */ (root.querySelector("[data-tools]"));
  const main = /** @type {HTMLElement} */ (root.querySelector(".adv-editor__main"));
  input.value = query;

  const syncSearchBadge = () => {
    const searching = Boolean(query.trim()) || (finding && document.activeElement === input);
    searchField.classList.toggle("is-searching", searching);
  };

  const remember = () => {
    lastQuery = finding ? query : "";
    lastWord = selected;
    setParams({ ...(selected ? { text: selected } : {}), ...(finding && query ? { q: query } : {}) });
  };

  /** @param {string} file */
  const item = (file) => stack.find((d) => d.file === file || d.name === file);
  /** @param {string} file */
  const nameOf = (file) => item(file)?.name ?? file;
  /** @param {string} file */
  const canEdit = (file) => Boolean(item(file)?.editable);
  const theoryKeys = () => store.activeTheory();

  /** @param {Target} t */
  const draftKey = (t) => (t.kind === "text" ? "t" : `o|${t.file}|${t.outline}`);
  /** What a target's field holds with no change. @param {Target} t */
  const original = (t) => (t.kind === "text" ? word?.translation ?? "" : t.outline);
  /** Whether the target's field holds a change (strokes compared as steno: kpwh is KPWH). @param {Target} t */
  const changed = (t) => (t.kind === "text" ? textDraft !== original(t) : strokeOf(strokeDraft) !== original(t));

  /** Saves the active target's current field value into `drafts` (or removes if unchanged). */
  function keepDraft() {
    if (!target) return;
    const value = target.kind === "text" ? textDraft : strokeDraft;
    const keep = target.kind === "text" ? (!requireBoth() || Boolean(value.trim())) : Boolean(value.trim());
    if (changed(target) && keep) drafts.set(draftKey(target), value);
    else drafts.delete(draftKey(target));
  }

  /** All pending unsaved entries (including the currently active target if changed). */
  function pendingEntries() {
    const map = new Map(drafts);
    if (target) {
      const key = draftKey(target);
      const value = target.kind === "text" ? textDraft : strokeDraft;
      if (changed(target)) map.set(key, value);
      else map.delete(key);
    }
    return map;
  }

  function unsavedCount() {
    return pendingEntries().size;
  }

  function canSave() {
    if (busy || !word) return false;
    const map = pendingEntries();
    if (!map.size) return false;
    for (const [key, value] of map) {
      if (key === "t") {
        if ((requireBoth() && !value.trim()) || !word.outlines.some((o) => canEdit(o.file))) return false;
      } else {
        const [, file] = key.split("|");
        if (!canEdit(file) || strokeProblem(strokeOf(value), theoryKeys()).message) return false;
      }
    }
    return true;
  }

  function syncSaveButtons() {
    const n = unsavedCount();
    const ok = canSave();
    const saveBtn = /** @type {HTMLButtonElement | null} */ (tools.querySelector("[data-save-all]"));
    if (saveBtn) {
      saveBtn.disabled = !ok;
      const span = saveBtn.querySelector("span");
      if (span) span.textContent = n > 0 ? `Save (${n})` : "Save";
    }
    const discardBtn = /** @type {HTMLButtonElement | null} */ (tools.querySelector("[data-discard-all]"));
    if (discardBtn) discardBtn.disabled = busy || n === 0;
    syncDraftDots();
  }

  /** Updates `.has-draft` indicators on chips and Translate pane without re-rendering DOM. */
  function syncDraftDots() {
    const map = pendingEntries();
    for (const chip of main.querySelectorAll(".adv-chip[data-outline]")) {
      const el = /** @type {HTMLElement} */ (chip);
      const file = /** @type {HTMLElement | null} */ (el.closest("[data-file]"))?.dataset.file ?? "";
      el.classList.toggle("has-draft", map.has(`o|${file}|${el.dataset.outline ?? ""}`));
    }
    const translatePane = main.querySelector(".adv-pane--translate");
    if (translatePane) translatePane.classList.toggle("has-draft", map.has("t"));
  }

  /** A selector for the control that opens a target in the view. @param {Target} t */
  const openerOf = (t) => (t.kind === "text" ? "[data-text-field]"
    : `[data-file="${CSS.escape(t.file)}"] [data-outline="${CSS.escape(t.outline)}"]`);

  /** The outline tool (word-stroke-tool.js): top toolbar + live stroke output in the right pane. */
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
    order: () => stack.map((d) => d.file),
    writesHost: () => /** @type {HTMLElement | null} */ (main.querySelector("[data-writes-panel]")),
    autoSave,
    unsavedCount,
    canSave,
    syncSaveButtons,
  });

  // ---------- finding a word ----------

  async function loadList() {
    const current = listReq.next();
    theoryName.textContent = store.activeTheory().name;
    const q = query.trim();
    matchMessage = "";
    if (!q) {
      matches = [];
      return drawMain();
    }
    if (dictionariesLoading()) {
      matches = [];
      matchMessage = LOADING_MESSAGE;
      matchedFor = q;
      return drawMain();
    }
    try {
      const results = await search(q, LIST_LIMIT);
      if (!current() || gone) return;
      matches = results.found;
      matchTotal = results.total;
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
      <p>Find a word above: every outline that writes it shows on the left, with its translation output on the right.</p></div>`;
    if (matchMessage) return `<p class="adv-editor__hint">${esc(matchMessage)}</p>`;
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
      <ul class="adv-matches" aria-label="Words">${rows}</ul>`;
  }

  // ---------- the word ----------

  async function loadStack() {
    try {
      const data = await dictionaries.list(theory);
      stack = data.items;
      commands = data.commands ?? [];
    } catch {
      stack = [];
      commands = [];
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
      if (!drafts.has("t")) textDraft = found.translation;
    } catch (error) {
      if (!current() || gone) return;
      word = null;
      wordError = String(error);
    }
    // The outline the tools had may be gone (deleted elsewhere, an undo).
    if (!busy && target?.kind === "outline" && !word?.outlines.some((o) => target?.kind === "outline" && o.file === target.file && o.outline === target.outline)) {
      drafts.delete(draftKey(target));
      target = null;
    }
    drawAll();
  }

  /** Advanced search's built routes for the word: read-only reference of built ways. */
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

  /** Redraws word bar, split workspace, and top tools toolbar; preserves focus & caret. */
  function drawAll() {
    const a = /** @type {HTMLInputElement | null} */ (document.activeElement);
    const key = a && root.contains(a)
      ? (a.matches("[data-stroke]") ? "[data-stroke]" : a.matches("[data-text-field]") ? "[data-text-field]" : "")
      : "";
    const caret = key && a ? [a.selectionStart ?? 0, a.selectionEnd ?? 0] : [0, 0];
    drawWordBar();
    drawMain();
    drawTools();
    const field = key ? /** @type {HTMLInputElement | null} */ (root.querySelector(key)) : null;
    if (field) {
      field.focus();
      field.setSelectionRange(Math.min(caret[0], field.value.length), Math.min(caret[1], field.value.length));
    } else if (pendingFocus && word && !finding) {
      const next = pendingFocus.split("||").map((s) => /** @type {HTMLElement | null} */ (root.querySelector(s))).find(Boolean);
      pendingFocus = "";
      (next ?? input).focus();
    }
  }

  /** Updates focus-dimming classes in place without recreating `main` (keeps text caret exact). */
  function syncFocusClasses() {
    const split = main.querySelector(".adv-split");
    if (!split) return;
    const isOutline = target?.kind === "outline";
    const isTranslate = target?.kind === "text";
    split.classList.toggle("is-focus-outline", isOutline);
    split.classList.toggle("is-focus-translate", isTranslate);
    const focusFile = isOutline ? target.file : "";
    const list = main.querySelector(".adv-lines");
    if (list) list.classList.toggle("has-focus", Boolean(focusFile));
    for (const row of main.querySelectorAll(".adv-line[data-file]")) {
      const el = /** @type {HTMLElement} */ (row);
      const activeFile = Boolean(focusFile && el.dataset.file === focusFile);
      el.classList.toggle("is-active-file", activeFile);
      el.classList.toggle("has-active-outline", activeFile && isOutline);
    }
    for (const chip of main.querySelectorAll(".adv-chip[data-outline]")) {
      const el = /** @type {HTMLElement} */ (chip);
      const file = /** @type {HTMLElement | null} */ (el.closest("[data-file]"))?.dataset.file ?? "";
      const on = isOutline && target.file === file && target.outline === el.dataset.outline;
      el.classList.toggle("is-target", on);
      el.setAttribute("aria-pressed", String(on));
    }
    const writesHost = /** @type {HTMLElement | null} */ (main.querySelector("[data-writes]"));
    const noteHost = /** @type {HTMLElement | null} */ (main.querySelector("[data-stroke-note]"));
    if (!isOutline && writesHost) {
      writesHost.innerHTML = idleWritesHtml();
      if (noteHost) noteHost.hidden = true;
    }
    syncDraftDots();
  }

  function wordSummary() {
    if (!word) return "";
    const lines = groups();
    const off = word.outlines.filter((o) => o.shadowedBy).length;
    return word.outlines.length
      ? `${word.outlines.length} ${word.outlines.length === 1 ? "outline" : "outlines"} in ${lines.length} ${lines.length === 1 ? "dictionary" : "dictionaries"}${off ? ` · ${off} off` : ""}`
      : "No outline writes it yet.";
  }

  function drawWordBar() {
    const show = Boolean(!finding && word);
    wordBar.hidden = !show;
    if (!show || !word) {
      wordBar.innerHTML = "";
      return;
    }
    const kind = KIND_LABEL[word.kind];
    wordBar.innerHTML = `
      <span class="adv-word__heading">${entryText(word)}</span>
      ${kind ? `<span class="search-row__kind">${esc(kind)}</span>` : ""}
      <span class="adv-word__meta">${esc(wordSummary())}</span>`;
  }

  /** Rendered translation preview HTML for `raw` (live when editing text). @param {string} raw */
  function translatePreviewHtml(raw) {
    const shortcut = parseShortcut(raw);
    if (shortcut) {
      return `
        <div class="adv-translate-card__value">${shortcutHtml(shortcut)}</div>
        <div class="adv-translate-card__sub">
          <code class="adv-translate-card__raw">${esc(raw)}</code>
          <span class="adv-editor__hint">${esc(comboWords(shortcut.combo))}</span>
        </div>`;
    }
    if (word && word.kind === "command" && raw === word.translation && word.text !== word.translation) {
      return `
        <div class="adv-translate-card__value">${esc(word.text)}</div>
        <div class="adv-translate-card__sub"><code class="adv-translate-card__raw">${esc(raw)}</code></div>`;
    }
    const formatted = formatTranslation(raw);
    const showRaw = raw.includes("{") || raw.includes("}");
    return `
      <div class="adv-translate-card__value">${formatted || `<span class="adv-editor__hint">Empty</span>`}</div>
      ${showRaw ? `<div class="adv-translate-card__sub"><code class="adv-translate-card__raw">${esc(raw)}</code></div>` : ""}`;
  }

  /** Idle summary inside the Translate Output's stroke panel when no outline is selected. */
  function idleWritesHtml() {
    if (!word) return "";
    const shadowed = word.outlines.filter((o) => o.shadowedBy);
    if (!word.outlines.length) {
      return `<p class="adv-editor__hint">No outline writes this word yet.</p>`;
    }
    if (shadowed.length) {
      return `
        <span class="adv-field__label">Shadowed outlines</span>
        <ul class="adv-writes__list">${shadowed.map((o) => `
          <li class="is-off">
            <span class="steno adv-writes__stroke">${esc(o.outline)}</span>
            <span class="adv-writes__text">“${esc(o.shadowText ?? "")}”</span>
            <span class="search-source">${esc(o.shadowedBy ?? "")}</span>
            <span class="adv-writes__state">wins</span>
          </li>`).join("")}</ul>
        <p class="adv-editor__hint">Click any outline on the left to inspect what it writes or edit it.</p>`;
    }
    return `<p class="adv-editor__hint">Click any outline on the left to inspect what its strokes write across your dictionaries.</p>`;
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
    const isOutline = target?.kind === "outline";
    const isTranslate = target?.kind === "text";
    const focusFile = isOutline ? target.file : "";
    const edits = word.outlines.filter((o) => canEdit(o.file));
    const currentText = drafts.get("t") ?? textDraft ?? word.translation;
    textDraft = currentText;
    const textDraftOn = currentText !== word.translation;
    main.innerHTML = `
      <div class="adv-split${isOutline ? " is-focus-outline" : ""}${isTranslate ? " is-focus-translate" : ""}">
        <section class="adv-pane adv-pane--outlines" aria-label="Outlines">
          <div class="adv-pane__head">
            <h2 class="eyebrow">Outlines</h2>
            <span class="adv-pane__meta">${esc(wordSummary())}</span>
          </div>
          ${lines.length
            ? `<ul class="adv-lines${focusFile ? " has-focus" : ""}">${lines.map(([file, outlines]) => line(file, outlines, focusFile)).join("")}</ul>`
            : `<p class="adv-editor__hint">No outline writes this word yet.</p>`}
        </section>
        <section class="adv-pane adv-pane--translate${textDraftOn ? " has-draft" : ""}" aria-label="Translate output">
          <div class="adv-pane__head">
            <h2 class="eyebrow">Translate output</h2>
            ${KIND_LABEL[word.kind] ? `<span class="search-row__kind">${esc(KIND_LABEL[word.kind])}</span>` : ""}
          </div>
          <div class="adv-translate-card" data-translate-preview>${translatePreviewHtml(currentText)}</div>
          <label class="adv-translate-editor">
            <span class="adv-field__label">${edits.length ? "Translation (click to edit)" : "Translation (read-only)"}</span>
            <div class="cell-wrap">
              ${braceInput(`type="text" data-text-field value="${esc(currentText)}" spellcheck="false" autocomplete="off" aria-label="Translation, as written" ${edits.length ? "" : "readonly"}`)}
              <button type="button" class="icon-btn icon-btn--sm cell-record-keys" data-record-keys aria-label="Record keyboard shortcut" title="Record keyboard shortcut" ${edits.length ? "" : "disabled"}>${icon("keyboard", { size: 14 })}</button>
            </div>
          </label>
          <div class="adv-writes-panel" data-writes-panel>
            <div class="adv-writes" data-writes aria-live="polite">${isOutline ? "" : idleWritesHtml()}</div>
            <p class="cell-note word-note" data-stroke-note role="status" hidden></p>
          </div>
        </section>
      </div>
      <section class="adv-ways" data-ways hidden></section>`;
    const textField = /** @type {HTMLInputElement | null} */ (main.querySelector("[data-text-field]"));
    if (textField) syncMirror(textField);
    drawWays();
  }

  /**
   * One dictionary's outlines on one line, its file at the end. An outline
   * another dictionary hides is struck through, with a note under the line.
   * When another file is being edited, this row dims to keep focus.
   * @param {string} file @param {WordOutline[]} outlines @param {string} focusFile
   */
  function line(file, outlines, focusFile) {
    const name = outlines[0].dictionary;
    const editable = canEdit(file);
    const module = dictionaries.isModule(name);
    const activeFile = Boolean(focusFile && file === focusFile);
    const activeOutline = target?.kind === "outline" && target.file === file;
    const chips = outlines.map((o) => {
      const on = activeOutline && target?.kind === "outline" && target.outline === o.outline;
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
    const offNotes = outlines.filter((o) => o.shadowedBy).map((o) =>
      `<p class="adv-line__note"><span class="tip-mark" aria-hidden="true">!</span>${esc(o.outline)} is off: ${esc(o.shadowedBy)} has it (“${esc(o.shadowText)}”) and wins.</p>`).join("");
    return `
      <li class="adv-line${activeFile ? " is-active-file" : ""}${activeOutline ? " has-active-outline" : ""}" data-file="${esc(file)}">
        <ul class="adv-line__outlines" aria-label="From ${esc(name)}">
          ${chips}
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
      <ul class="adv-ways__list">${ways.map((w) => {
        const parts = w.parts.filter((p) => p.active !== false)
          .map((p) => `<span class="search-part search-part--${esc(p.kind)}">${esc(p.outline)}</span>`)
          .join(`<span class="search-part__slash" aria-hidden="true">/</span>`);
        return `
          <li class="adv-way">
            <span class="chip steno search-parts">${parts || esc(w.outline)}</span>
            <span class="search-row__kind">${esc(WAY_LABEL[w.kind] ?? w.kind)} · ${w.strokes} ${w.strokes === 1 ? "stroke" : "strokes"}</span>
          </li>`;
      }).join("")}</ul>`;
  }

  // ---------- the top tools toolbar ----------

  function drawTools() {
    const show = Boolean(word && !finding);
    tools.hidden = !show;
    if (!show) {
      tools.innerHTML = "";
      return;
    }
    if (!target) {
      const manual = !autoSave();
      const n = unsavedCount();
      tools.classList.add("adv-tools-bar--idle");
      tools.dataset.focusMode = "";
      tools.innerHTML = `
        <span class="adv-editor__hint">Click an outline on the left or the translation box on the right to edit.</span>
        ${manual ? `
          <div class="adv-tools-bar__actions">
            <button type="button" class="btn btn--ghost btn--sm" data-discard-all ${n === 0 ? "disabled" : ""}>Discard</button>
            <button type="button" class="btn btn--primary btn--sm" data-save-all ${canSave() ? "" : "disabled"} title="Save changes (Ctrl+S)">${icon("check", { size: 14 })}<span>${n > 0 ? `Save (${n})` : "Save"}</span></button>
          </div>` : ""}`;
      return;
    }
    if (target.kind === "text") return drawTextTool();
    outlineTool.draw();
  }

  /** The translate toolbar: single clean row matching Dictionaries' topbar (Record keys, Command menu, Save/Discard). */
  function drawTextTool() {
    if (!word) return;
    const edits = word.outlines.filter((o) => canEdit(o.file));
    const files = new Set(edits.map((o) => o.file)).size;
    const manual = !autoSave();
    const n = unsavedCount();
    tools.classList.remove("adv-tools-bar--idle");
    tools.dataset.focusMode = "translate";
    tools.innerHTML = `
      <div class="adv-tools-bar__where">
        <strong class="adv-tools-bar__tag">Translate</strong>
        <span class="adv-editor__hint">${edits.length
          ? `${edits.length} ${edits.length === 1 ? "outline" : "outlines"} in ${files} ${files === 1 ? "dict" : "dicts"}`
          : word.outlines.length ? "Read-only" : "No outlines"}</span>
      </div>
      <button type="button" class="btn btn--sm" data-record-keys ${edits.length ? "" : "disabled"} title="Press the keys this translation should send">${icon("keyboard", { size: 14 })}<span>Record keys</span></button>
      <button type="button" class="btn btn--sm" data-insert-command aria-haspopup="menu" ${edits.length ? "" : "disabled"} title="Wrap as suffix/prefix/infix/glue or insert a standalone command">${icon("command", { size: 14 })}<span>Command</span></button>
      <div class="adv-tools-bar__actions">
        ${manual ? `
          <button type="button" class="btn btn--ghost btn--sm" data-discard-all ${n === 0 ? "disabled" : ""}>Discard</button>
          <button type="button" class="btn btn--primary btn--sm" data-save-all ${canSave() ? "" : "disabled"} title="Save changes (Ctrl+S)">${icon("check", { size: 14 })}<span>${n > 0 ? `Save (${n})` : "Save"}</span></button>` : ""}
        <button type="button" class="icon-btn icon-btn--sm" data-close-tool aria-label="Close translate bar" title="Close (Esc)">${icon("close", { size: 14 })}</button>
      </div>`;
    syncSaveButtons();
  }

  function syncText() {
    if (!word) return;
    const preview = /** @type {HTMLElement | null} */ (main.querySelector("[data-translate-preview]"));
    if (preview) preview.innerHTML = translatePreviewHtml(textDraft);
    syncSaveButtons();
  }

  /**
   * Switches active target cleanly without destroying `main` (keeps text caret exact).
   * @param {Target | null} next @param {{ focus?: boolean }} [options]
   */
  function setTarget(next, { focus = true } = {}) {
    const same = Boolean(next && target && draftKey(next) === draftKey(target));
    if (same) {
      if (focus) {
        const sel = next?.kind === "text" ? "[data-text-field]" : "[data-stroke]";
        /** @type {HTMLInputElement | null} */ (root.querySelector(sel))?.focus();
      }
      return;
    }
    keepDraft();
    const left = target;
    target = next;
    if (next?.kind === "text") textDraft = drafts.get("t") ?? textDraft ?? original(next);
    else if (next) strokeDraft = drafts.get(draftKey(next)) ?? original(next);
    syncFocusClasses();
    drawTools();
    if (!next) {
      if (left && focus) {
        const back = /** @type {HTMLElement | null} */ (root.querySelector(openerOf(left)));
        if (back && left.kind === "outline") back.focus();
      }
      return;
    }
    if (!focus) return;
    const field = /** @type {HTMLInputElement | null} */ (root.querySelector(next.kind === "text" ? "[data-text-field]" : "[data-stroke]"));
    if (!field) return;
    field.focus();
    if (next.kind === "outline" && !field.readOnly) field.select();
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

  /** Saves the active outline (used by auto-save on blur/Enter). */
  async function saveStroke() {
    if (!word || !target || target.kind !== "outline") return false;
    const from = target;
    const stroke = strokeOf(strokeDraft);
    const file = from.file;
    if (!canEdit(file) || strokeProblem(stroke, theoryKeys()).message || stroke === from.outline) return true;
    const name = nameOf(file);
    const translation = word.translation;
    const ok = await apply(file, { key: from.outline, expected: translation, stroke, translation }, `${from.outline} is now ${stroke} in ${name}`);
    if (ok) {
      drafts.delete(draftKey(from));
      if (target === from) target = { kind: "outline", file, outline: stroke };
    }
    if (!gone) refresh();
    return ok;
  }

  /** @param {string} file @param {string} outline */
  async function remove(file, outline) {
    if (!word || !canEdit(file) || busy) return;
    const ok = await apply(file, { key: outline, expected: word.translation }, `Deleted ${outline} from ${nameOf(file)}`);
    if (ok) {
      const key = `o|${file}|${outline}`;
      drafts.delete(key);
      if (target && draftKey(target) === key) target = null;
      const at = CSS.escape(file);
      pendingFocus = `[data-file="${at}"] [data-outline]`;
    }
    if (!gone) refresh();
  }

  /**
   * Every outline that can be edited writes the new text: one change in
   * Rust (`dict_change_everywhere`), all of it or none, one Undo.
   */
  async function rename(nextText = textDraft) {
    if (!word || busy) return false;
    if ((requireBoth() && !nextText.trim()) || nextText === word.translation) return true;
    const old = word.translation;
    const forTheory = theory;
    busy = true;
    let ok = false;
    try {
      const r = await dictionaries.changeEverywhere(forTheory, old, nextText);
      ok = true;
      const n = r.changed;
      const files = r.files.length;
      const undo = async () => {
        await dictionaries.takeBackAll(forTheory, r.files).catch((e) => toast(String(e), { tone: "error" }));
        if (gone) return;
        if (selected === nextText) openWord(old);
        else refresh();
      };
      toast(`${n} ${n === 1 ? "outline" : "outlines"}${files > 1 ? ` in ${files} dictionaries` : ""} now ${n === 1 ? "writes" : "write"} “${nextText}”`,
        files ? { action: { label: "Undo", run: undo } } : {});
    } catch (error) {
      toast(String(error), { tone: "error" });
    }
    busy = false;
    if (ok) {
      drafts.delete("t");
      if (!gone && selected === old) {
        selected = nextText;
        textDraft = nextText;
        remember();
        refresh();
      }
    } else if (!gone) refresh();
    return ok;
  }

  /** Saves all pending outline drafts and any pending translation rename. */
  async function saveAll() {
    if (!word || busy) return false;
    keepDraft();
    const map = pendingEntries();
    if (!map.size) return true;
    if (!canSave()) {
      toast("Fix invalid strokes or empty text before saving.", { tone: "error" });
      return false;
    }
    const outlineEntries = [...map.entries()].filter(([k]) => k !== "t");
    for (const [key, value] of outlineEntries) {
      const [, file, oldOutline] = key.split("|");
      const stroke = strokeOf(value);
      if (stroke === oldOutline) {
        drafts.delete(key);
        continue;
      }
      const ok = await apply(file, { key: oldOutline, expected: word.translation, stroke, translation: word.translation }, `${oldOutline} is now ${stroke} in ${nameOf(file)}`);
      if (!ok) return false;
      drafts.delete(key);
      if (target?.kind === "outline" && target.file === file && target.outline === oldOutline) {
        target = { kind: "outline", file, outline: stroke };
        strokeDraft = stroke;
      }
    }
    if (map.has("t")) {
      const nextText = map.get("t") ?? "";
      const ok = await rename(nextText);
      if (!ok) return false;
    } else if (!gone) {
      refresh();
    }
    return true;
  }

  /** Discards all unsaved drafts and restores the current fields. */
  function discardAll() {
    drafts.clear();
    if (word) textDraft = word.translation;
    if (target?.kind === "outline") strokeDraft = target.outline;
    const textField = /** @type {HTMLInputElement | null} */ (main.querySelector("[data-text-field]"));
    if (textField && word) {
      textField.value = word.translation;
      syncMirror(textField);
    }
    const strokeField = /** @type {HTMLInputElement | null} */ (tools.querySelector("[data-stroke]"));
    if (strokeField && target?.kind === "outline") strokeField.value = target.outline;
    syncText();
    if (target?.kind === "outline") outlineTool.sync();
    syncSaveButtons();
  }

  // ---------- choosing a word ----------

  /** Opens `text` directly (after unsaved check has already passed). @param {string} text */
  function openWord(text) {
    if (text !== selected) {
      selected = text;
      target = null;
      word = null;
      waysState = "idle";
      drafts.clear();
      pendingFocus = "";
      strokeDraft = "";
      textDraft = text;
    }
    finding = false;
    query = "";
    input.value = "";
    syncSearchBadge();
    remember();
    drawAll();
    loadWord().then(() => {
      if (gone || selected !== text) return;
      loadWays();
    });
  }

  /** @param {string} text */
  async function select(text) {
    if (text !== selected && !autoSave() && unsavedCount() > 0) {
      const answer = await askUnsaved({ detail: `You have ${unsavedCount()} unsaved ${unsavedCount() === 1 ? "edit" : "edits"} on “${selected}”.` });
      if (answer === "cancel") return;
      if (answer === "save" && !(await saveAll())) return;
      if (answer === "discard") discardAll();
    }
    openWord(text);
  }

  /** After an edit, or the stack changed: the word and its ways again. */
  function refresh() {
    if (finding) loadList();
    loadWord().then(() => {
      if (!gone && word && waysState !== "idle") loadWays();
    });
  }

  /** Back from the matches to the word, if there is one. */
  function stopFinding() {
    if (!selected) return false;
    finding = false;
    query = "";
    input.value = "";
    syncSearchBadge();
    remember();
    drawAll();
    return true;
  }

  // ---------- events ----------

  input.addEventListener("input", () => {
    query = input.value;
    finding = true;
    syncSearchBadge();
    remember();
    drawWordBar();
    drawTools();
    window.clearTimeout(listTimer);
    listTimer = window.setTimeout(loadList, DEBOUNCE_MS);
  });
  input.addEventListener("focus", () => {
    input.select();
    syncSearchBadge();
  });
  input.addEventListener("blur", () => syncSearchBadge());
  input.addEventListener("keydown", async (event) => {
    if (event.key === "Enter") {
      const q = query.trim();
      if (!q) return;
      if (matchedFor !== q) {
        window.clearTimeout(listTimer);
        await loadList();
        if (gone || query.trim() !== q || matchedFor !== q) return;
      }
      const exact = matches.find((f) => f.translation === q);
      const pick = exact?.translation ?? matches[0]?.translation;
      if (pick) select(pick);
    } else if (event.key === "ArrowDown" && finding) {
      event.preventDefault();
      /** @type {HTMLElement | null} */ (main.querySelector(".adv-match"))?.focus();
    } else if (event.key === "Escape" && finding && selected) {
      event.preventDefault();
      event.stopPropagation();
      stopFinding();
    }
  });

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
    } else if (t.matches("[data-text-field]")) {
      if (event.key === "Escape") {
        event.preventDefault();
        event.stopPropagation();
        if (word && textDraft !== word.translation) {
          const box = /** @type {HTMLInputElement} */ (t);
          box.value = word.translation;
          box.dispatchEvent(new Event("input", { bubbles: true }));
          box.select();
          return;
        }
        /** @type {HTMLInputElement} */ (t).blur();
        setTarget(null, { focus: false });
      } else if (event.key === "Enter" && autoSave()) {
        event.preventDefault();
        rename();
      }
    }
  });

  // Auto-detect focus on the direct-editable Translate box without losing caret position.
  main.addEventListener("focusin", (event) => {
    const t = /** @type {HTMLElement} */ (event.target);
    if (t.matches("[data-text-field]") && target?.kind !== "text") {
      setTarget({ kind: "text" }, { focus: false });
    }
  });

  main.addEventListener("focusout", (event) => {
    const t = /** @type {HTMLElement} */ (event.target);
    const next = /** @type {HTMLElement | null} */ (event.relatedTarget);
    if (autoSave() && t.matches("[data-text-field]") && (!next || !tools.contains(next))) {
      if (word && textDraft !== word.translation && (!requireBoth() || textDraft.trim())) rename();
    }
  });

  main.addEventListener("input", (event) => {
    const field = /** @type {HTMLInputElement} */ (event.target);
    if (!field.matches("[data-text-field]")) return;
    textDraft = field.value;
    syncMirror(field);
    syncText();
  });

  main.addEventListener("click", async (event) => {
    const t = /** @type {HTMLElement} */ (event.target);
    /** @param {string} selector */
    const hit = (selector) => /** @type {HTMLElement | null} */ (t.closest(selector));
    const match = hit("[data-text]");
    if (match) return void select(match.dataset.text ?? "");
    const file = hit("[data-file]")?.dataset.file ?? "";
    const outline = hit("[data-outline]");
    if (outline) return setTarget({ kind: "outline", file, outline: outline.dataset.outline ?? "" });
    const open = hit("[data-open-file]");
    if (open) return navigate("dictionaries", { file: open.dataset.openFile ?? "", find: open.dataset.openOutline ?? "" });
    const recordK = hit("[data-record-keys]");
    if (recordK) {
      event.preventDefault();
      const textField = /** @type {HTMLInputElement | null} */ (main.querySelector("[data-text-field]"));
      if (!textField || textField.readOnly) return;
      const was = selected;
      const got = await recordShortcut(recordK, textDraft);
      if (got !== null && !gone && selected === was) {
        textDraft = got;
        textField.value = got;
        syncMirror(textField);
        syncText();
        if (autoSave()) rename();
      }
      return;
    }
    // Clicking the Translate Output preview card focuses the translation input directly.
    if (hit("[data-translate-preview]")) {
      const textField = /** @type {HTMLInputElement | null} */ (main.querySelector("[data-text-field]"));
      textField?.focus();
    }
  });

  tools.addEventListener("click", async (event) => {
    const t = /** @type {HTMLElement} */ (event.target);
    /** @param {string} selector */
    const hit = (selector) => /** @type {HTMLElement | null} */ (t.closest(selector));
    if (hit("[data-close-tool]")) return setTarget(null);
    if (hit("[data-save-all]")) return void saveAll();
    if (hit("[data-discard-all]")) return discardAll();
    const was = target;
    if (hit("[data-delete]") && target?.kind === "outline") return void remove(target.file, target.outline);
    const open = hit("[data-open-file]");
    if (open) return navigate("dictionaries", { file: open.dataset.openFile ?? "", find: open.dataset.openOutline ?? "" });
    const textField = /** @type {HTMLInputElement | null} */ (main.querySelector("[data-text-field]"));
    const cmdBtn = hit("[data-insert-command]");
    if (cmdBtn && textField) {
      const trimmed = textDraft.trim();
      const isWord = Boolean(trimmed) && !/^(\{MODE:|\{\^\r?\n|\{\*|\{\})/.test(trimmed);
      const openStandalone = () => {
        openMenu(cmdBtn, commandMenuItems(commands, (c) => {
          textField.focus();
          insertAt(textField, `${c.translation}$`);
          if (autoSave()) rename();
        }), { placement: "bottom-start", label: "Standalone commands" });
      };
      if (isWord) {
        openMenu(cmdBtn, wordCommandMenuItems(trimmed, commands, (ins) => {
          textField.focus();
          smartInsert(textField, ins);
          if (autoSave()) rename();
        }, openStandalone), { placement: "bottom-start", label: "Word commands" });
      } else {
        openStandalone();
      }
      return;
    }
    const recordK = hit("[data-record-keys]");
    if (recordK && textField) {
      const got = await recordShortcut(recordK, textDraft);
      if (got !== null && !gone && target === was) {
        textDraft = got;
        textField.value = got;
        syncMirror(textField);
        syncText();
        if (autoSave()) rename();
      }
    }
  });
  // Record keys doesn't take focus from the translation field.
  tools.addEventListener("mousedown", (event) => {
    if (/** @type {HTMLElement} */ (event.target).closest("[data-record-keys]")) event.preventDefault();
  });

  tools.addEventListener("input", (event) => {
    const field = /** @type {HTMLInputElement} */ (event.target);
    if (field.matches("[data-stroke]")) {
      strokeDraft = field.value;
      outlineTool.sync();
    }
  });

  tools.addEventListener("focusout", (event) => {
    const field = /** @type {HTMLElement} */ (event.target);
    const next = /** @type {HTMLElement | null} */ (event.relatedTarget);
    if (autoSave() && field.matches("[data-stroke]") && (!next || !tools.contains(next))) {
      if (target?.kind === "outline" && changed(target)) saveStroke();
    }
  });

  tools.addEventListener("keydown", (event) => {
    const field = /** @type {HTMLElement} */ (event.target);
    if (event.key === "Escape") {
      event.preventDefault();
      event.stopPropagation();
      if (target && changed(target) && field.matches("[data-stroke]")) {
        const box = /** @type {HTMLInputElement} */ (field);
        box.value = original(target);
        box.dispatchEvent(new Event("input", { bubbles: true }));
        box.select();
        return;
      }
      setTarget(null);
      return;
    }
    // Manual Save mode (default): Enter does NOT save — use Save or Ctrl+S.
    if (event.key === "Enter" && field.matches("[data-stroke]") && autoSave()) {
      event.preventDefault();
      saveStroke();
    }
  });

  /** Ctrl+S / Cmd+S saves all unsaved edits in the Advanced editor. @param {KeyboardEvent} event */
  const onWindowKeydown = (event) => {
    if ((event.ctrlKey || event.metaKey) && !event.altKey && event.key.toLowerCase() === "s") {
      event.preventDefault();
      if (canSave()) saveAll();
    }
  };
  window.addEventListener("keydown", onWindowKeydown);

  const stopCapture = captureStrokes(tools, ".word-stroke");

  setLeaveGuard({
    hasUnsaved: () => !autoSave() && unsavedCount() > 0,
    description: () => `You have ${unsavedCount()} unsaved ${unsavedCount() === 1 ? "edit" : "edits"} on “${selected}”.`,
    save: () => saveAll(),
    discard: () => discardAll(),
  });

  const unsubscribeStore = store.subscribe(() => {
    if (!gone && word && !finding) drawTools();
  });

  // Again when the dictionaries change (an edit here or elsewhere, a load)
  // or the theory does. What is typed in the tools stays.
  const unsubscribe = onDictionariesChange(() => {
    if (store.get().theory !== theory) {
      theory = store.get().theory;
      target = null;
      drafts.clear();
      theoryName.textContent = store.activeTheory().name;
    }
    refresh();
  });

  theoryName.textContent = store.activeTheory().name;
  syncSearchBadge();
  if (selected && !finding) openWord(selected);
  else {
    drawAll();
    loadList();
  }
  if (!params.text) input.focus();

  return () => {
    gone = true;
    setLeaveGuard(null);
    window.removeEventListener("keydown", onWindowKeydown);
    window.clearTimeout(listTimer);
    outlineTool.stop();
    stopCapture();
    unsubscribeStore();
    unsubscribe();
  };
}
