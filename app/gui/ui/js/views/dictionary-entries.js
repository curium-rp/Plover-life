// @ts-check
// The Dictionaries screen's entries pane (views/dictionaries.js): the shown
// dictionary's entries, edited in place. Only the rows in view are drawn,
// fetched a page at a time; a row saves when you leave it; new rows sit
// above the list until saved; a stroke another dictionary has gets a tip
// (!). A built-in module also has its Tables view (module-tables.js). This
// owns which dictionary is shown; the stack pane (dictionary-stack.js)
// gives the list through `ctx`.

import * as store from "../core/state.js";
import * as dictionaries from "../core/dictionaries.js";
import * as actions from "../core/actions.js";
import { inTauri } from "../core/tauri.js";
import { esc, REVEAL_LABEL } from "../core/dom.js";
import { icon } from "../core/icons.js";
import { openMenu } from "../core/popover.js";
import { toast, toastError as report } from "../core/toast.js";
import { askUnsaved } from "../core/unsaved.js";
import { backButton } from "../core/split.js";
import { comboWords, parseShortcut, shortcutHtml } from "../core/keycaps.js";
import { recordIcon, recordShortcut } from "../core/recorders.js";
import { captureStrokes } from "../core/stroke-capture.js";
import { braceInput, commandMenuItems, insertAt, smartInsert, syncMirror, wordCommandMenuItems } from "../core/brace-field.js";
import { mountTables } from "./module-tables.js";
import { latest } from "../core/latest.js";

/** @typedef {import("../core/dictionaries.js").Item} Item */
/** @typedef {import("../core/dictionaries.js").Row} Row */

const KIND_LABEL = { json: "JSON", py: "PY", modal: "MOD" };
/** Rows fetched at a time. */
const PAGE = 200;
/** A row's height until one is measured, and rows drawn past each edge. */
const ROW_GUESS = 34;
const OVERSCAN = 12;
const FILTER_DELAY_MS = 150;

/**
 * @param {HTMLElement} detailPane
 * @param {{ theory: string, params: Record<string, string>, items: () => Item[], commands: () => { translation: string, label: string }[],
 *   markSelected: () => void, showDetail: () => void, showList: () => void }} ctx
 */
export function mountEntries(detailPane, ctx) {
  let theory = ctx.theory;
  /** The dictionary shown. @type {string | null} */
  let selected = null;
  let gone = false;
  const items = ctx.items;
  /** What the entries table is showing. */
  let filter = "";
  let total = 0;
  let matched = 0;
  /** The editor mode: keycaps, recorders and Add shortcut / command (search-engine.md §7.3). */
  let shortcutMode = true;
  /** A built-in module shows its entries, or its tables. */
  let moduleView = /** @type {"entries" | "tables"} */ ("entries");
  /** @type {ReturnType<typeof mountTables> | null} */
  let stopTables = null;

  // ---------- detail ----------

  /**
   * What is saved for each row on screen. No key: a row not saved yet.
   * @typedef {{ theory: string, file: string, key: string | null, translation: string, valid: boolean,
   *   shownStroke: string, shownText: string, queue: Promise<boolean>, kind: string, shadowedBy: string }} RowState
   * @type {Map<HTMLTableRowElement, RowState>}
   */
  const rows = new Map();
  /** Offscreen unsaved edits for existing rows when auto-save is off, keyed by original entry key.
   * @type {Map<string, { theory: string, file: string, key: string, expected: string, stroke: string, translation: string, shownStroke: string, shownText: string }>}
   */
  const pendingEdits = new Map();
  /** Currently focused editable translation input, so topbar Command matches Advanced editor. @type {HTMLInputElement | HTMLTextAreaElement | null} */
  let activeTranslation = null;
  const autoSave = () => Boolean(store.get().settings.logging.editorAutoSave);
  const requireBoth = () => store.get().settings.logging.editorRequireBoth !== false;
  /** A row's note line, the row right under it (see `note`). @type {WeakMap<HTMLTableRowElement, HTMLTableRowElement>} */
  const notes = new WeakMap();
  let noteSeq = 0;
  /** Takes a row out of the table, with its note. @param {HTMLTableRowElement} tr */
  const removeRow = (tr) => {
    notes.get(tr)?.remove();
    tr.remove();
  };

  /** @param {string | null} file */
  function showFile(file) {
    selected = file;
    // Back and Forward return to this dictionary (opened at an entry: there).
    if (file && file !== ctx.params.file) actions.setParams({ file });
    ctx.markSelected();
    filter = "";
    total = matched = 0;
    rows.clear();
    pendingEdits.clear();
    activeTranslation = null;
    resetList();
    stopTables?.();
    stopTables = null;
    const d = items().find((x) => x.file === file);
    if (!d) {
      detailPane.innerHTML = `
        <div class="pane__head">${backButton("Stack")}</div>
        <div class="empty"><span class="empty__icon">${icon("book", { size: 28 })}</span>
          <p><strong>No dictionary selected</strong></p><p>Choose one from the stack to see its entries.</p></div>`;
      return;
    }
    if (!d.editable) {
      const why = d.error || (d.kind === "py"
        ? "This dictionary is a set of rules built into the app, so it has no entries to list or edit."
        : "Modal dictionaries are rule files, so their entries can't be listed or edited here.");
      detailPane.innerHTML = `
        <div class="pane__head pane__head--detail">
          ${backButton("Stack")}
          <h2 class="pane__title"><span class="truncate">${esc(d.name)}</span></h2>
          <span class="badge badge--${esc(d.kind)}">${esc(KIND_LABEL[d.kind] ?? "")}</span>
        </div>
        <div class="pane__scroll">
          <div class="notice">${icon("lock", { size: 16 })}
            <div><strong>Read-only</strong><p>${esc(why)}</p></div>
          </div>
          <dl class="facts">
            <dt>Location</dt><dd><code class="truncate">${esc(d.path)}</code>
              ${d.kind === "py" ? "" : `<button type="button" class="icon-btn icon-btn--sm" data-action="copy-path" aria-label="Copy path" title="Copy path">${icon("copy", { size: 14 })}</button>`}</dd>
          </dl>
          ${d.kind === "py" || d.error ? "" : `<button type="button" class="btn" data-action="reveal">${icon("folder", { size: 15 })}<span>${REVEAL_LABEL}</span></button>`}
        </div>`;
      return;
    }
    const module = d.role === "module";
    const tablesView = module && moduleView === "tables";
    const views = module ? `
        <div class="segmented" role="group" aria-label="Show">
          <button type="button" class="segmented__opt" data-action="module-view" data-view="entries" aria-pressed="${!tablesView}" title="Every stroke the module writes, with your edits">Entries</button>
          <button type="button" class="segmented__opt" data-action="module-view" data-view="tables" aria-pressed="${tablesView}" title="The module's settings and tables">Tables</button>
        </div>` : "";
    const history = `<button type="button" class="btn" data-action="history" title="Every edit of this dictionary, on the History screen: revert, restore, export">${icon("history", { size: 15 })}<span>History</span></button>`;
    if (tablesView) {
      detailPane.innerHTML = `
        <div class="pane__head pane__head--detail">
          ${backButton("Stack")}
          <h2 class="pane__title"><span class="truncate" title="${esc(d.path)}">${esc(d.name)}</span></h2>
        </div>
        <div class="toolbar">${views}${history}</div>
        <div class="pane__scroll" data-tables><p class="pane__meta">Loading…</p></div>`;
      stopTables = mountTables(/** @type {HTMLElement} */ (detailPane.querySelector("[data-tables]")), {
        theory, file: d.file, changed: () => {},
      });
      return;
    }
    detailPane.innerHTML = `
      <div class="pane__head pane__head--detail">
        ${backButton("Stack")}
        <h2 class="pane__title"><span class="truncate" title="${esc(d.path)}">${esc(d.name)}</span></h2>
        <div class="search-field">
          ${icon("search", { size: 15 })}
          <input type="search" class="input" placeholder="Filter strokes or words" aria-label="Filter entries" data-filter />
        </div>
      </div>
      <div class="toolbar dict-toolbar">
        ${views}
        <button type="button" class="btn" data-action="shortcut-mode" aria-pressed="${shortcutMode}"
          title="${shortcutMode ? "On: shortcuts as keycaps, with recorders and the list of commands. Off: edit the raw text." : "Off: the raw text is edited. On: shortcuts as keycaps, with recorders and the list of commands."}">${icon("keyboard", { size: 15 })}<span>Shortcut mode</span></button>
        ${history}
        <button type="button" class="btn" data-action="add-row" aria-label="Add entry" title="Add entry">${icon("plus", { size: 15 })}<span>Add entry</span></button>
        ${shortcutMode ? `
          <button type="button" class="btn" data-action="add-shortcut" aria-label="Add shortcut" title="A stroke that presses keys">${icon("keyboard", { size: 15 })}<span>Add shortcut</span></button>
          <button type="button" class="btn" data-action="add-command" aria-label="Add command" aria-haspopup="menu" title="A stroke for a Plover command">${icon("command", { size: 15 })}<span>Add command</span></button>` : ""}
        <div class="dict-toolbar__save" data-save-group${autoSave() ? " hidden" : ""}>
          <button type="button" class="btn btn--ghost btn--sm" data-action="discard-all" disabled>Discard</button>
          <button type="button" class="btn btn--primary btn--sm" data-action="save-all" disabled title="Save unsaved edits (Ctrl+S)">${icon("check", { size: 14 })}<span>Save</span></button>
        </div>
      </div>
      ${module ? `<p class="pane__meta dict-module-note">${icon("info", { size: 14 })} Built into the app: its rules write these entries, and your edits sit on top. Reset brings the rule's entry back. Tables changes the rules themselves.</p>` : ""}
      <div class="pane__scroll pane__scroll--flush" data-list>
        <table class="entries">
          <thead><tr><th scope="col" class="entries__line">#</th><th scope="col">Stroke</th><th scope="col">Translation</th><th scope="col"><span class="sr-only">Actions</span></th></tr></thead>
          <tbody class="entries__new"></tbody>
          <tbody class="entries__list"></tbody>
        </table>
        <div class="entries-empty" hidden></div>
      </div>
      <div class="pane__foot"><span class="pane__meta" data-entry-count>Loading…</span><span class="saved" data-saved aria-live="polite"></span>
        <button type="button" class="pane__foot-link" data-shadows title="Which outlines a higher dictionary hides, for the whole stack">Hidden outlines</button></div>`;
    reload();
  }

  // ---------- the entries list: only the rows in view are drawn ----------

  /** Rows by their place in the list, as far as fetched. @type {Map<number, Row>} */
  let cache = new Map();
  /** Pages asked for since the list was last read. */
  let asking = new Set();
  /** Bumped whenever the list is read again: older answers are dropped. */
  let listGen = 0;
  /** Rows drawn, by place, and the data each was drawn from. @type {Map<number, HTMLTableRowElement>} */
  let drawn = new Map();
  /** @type {WeakMap<HTMLTableRowElement, string>} */
  const drawnFrom = new WeakMap();
  let rowHeight = ROW_GUESS;
  let measured = false;
  let drawFrame = 0;
  let staleTimer = 0;

  const scroller = () => /** @type {HTMLElement | null} */ (detailPane.querySelector("[data-list]"));
  const listBody = () => /** @type {HTMLTableSectionElement | null} */ (detailPane.querySelector(".entries__list"));
  /** Where new rows go, above the list. */
  const tbody = () => /** @type {HTMLTableSectionElement | null} */ (detailPane.querySelector(".entries__new"));

  function resetList() {
    listGen++;
    cache = new Map();
    asking = new Set();
    drawn = new Map();
    window.clearTimeout(staleTimer);
  }

  /** What a row was drawn from: drawn again only when this changes. @param {Row} r */
  const signature = (r) => [r.key, r.translation, r.status, r.valid, r.shadowedBy, r.note, r.kind, r.label].join("\u0000");

  /** A row the user is in, or whose save isn't done: never drawn over. @param {HTMLTableRowElement} tr */
  const busy = (tr) => tr.contains(document.activeElement) || isDirty(tr) || tr.hasAttribute("data-recording");

  /**
   * Reads the list again from the first page. `keep`: the rows on screen
   * stay where they are and are drawn again only where they changed (after
   * an edit); otherwise back to the top (a new filter or file).
   * @param {{ keep?: boolean }} [options]
   */
  async function reload({ keep = false } = {}) {
    const gen = ++listGen;
    cache = new Map();
    asking = new Set();
    if (!keep) {
      for (const tr of drawn.values()) rows.delete(tr);
      drawn = new Map();
      listBody()?.replaceChildren();
      const box = scroller();
      if (box) box.scrollTop = 0;
    }
    const [first, last] = range();
    const pages = new Set([Math.floor(first / PAGE), Math.floor(Math.max(first, last - 1) / PAGE)]);
    await Promise.all([...pages].map((p) => fetchPage(p, gen)));
    // Fewer rows than before, and the view was below them: the scroll
    // moved up, so read the pages now in view.
    const [nowFirst, nowLast] = range();
    const more = [Math.floor(nowFirst / PAGE), Math.floor(Math.max(nowFirst, nowLast - 1) / PAGE)].filter((p) => !asking.has(p));
    if (gen === listGen && more.length) await Promise.all([...new Set(more)].map((p) => fetchPage(p, gen)));
  }

  /** The list again after an edit, soon: edits in a row are read once. */
  function stale() {
    window.clearTimeout(staleTimer);
    // The Tables view has no list: its tables are read again instead.
    staleTimer = window.setTimeout(() => {
      if (gone) return;
      if (stopTables) stopTables.reload();
      else if (listBody()) reload({ keep: true });
    }, 250);
  }

  /** @param {number} page @param {number} gen */
  async function fetchPage(page, gen) {
    if (asking.has(page)) return;
    asking.add(page);
    const asked = { theory, file: selected ?? "" };
    try {
      const got = await dictionaries.entries(asked.theory, asked.file, filter, page * PAGE, PAGE);
      if (gone || gen !== listGen || asked.file !== selected || asked.theory !== theory) return;
      got.rows.forEach((r, i) => cache.set(page * PAGE + i, r));
      total = got.total;
      matched = got.matched;
      renderCounts();
      draw();
    } catch (error) {
      if (gone || gen !== listGen) return;
      asking.delete(page);
      const empty = /** @type {HTMLElement | null} */ (detailPane.querySelector(".entries-empty"));
      if (!empty) return report(error);
      empty.hidden = false;
      empty.innerHTML = `<p><strong>Couldn't read this dictionary</strong></p><p>${esc(error)}</p>`;
      const count = detailPane.querySelector("[data-entry-count]");
      if (count) count.textContent = "";
    }
  }

  /** The places in view, with some to spare on each side. @returns {[number, number]} */
  function range() {
    const box = scroller();
    const body = listBody();
    if (!box || !body) return [0, Math.min(matched || PAGE, OVERSCAN * 3)];
    const start = body.getBoundingClientRect().top - box.getBoundingClientRect().top + box.scrollTop;
    const y = box.scrollTop - start;
    const first = Math.max(0, Math.floor(y / rowHeight) - OVERSCAN);
    const last = Math.min(matched, Math.ceil((y + box.clientHeight) / rowHeight) + OVERSCAN);
    return [Math.min(first, matched), Math.max(first, last)];
  }

  function scheduleDraw() {
    if (drawFrame) return;
    drawFrame = window.requestAnimationFrame(() => {
      drawFrame = 0;
      draw();
    });
  }

  /** A spacer row standing for rows not drawn. @param {number} height */
  function spacer(height) {
    const tr = document.createElement("tr");
    tr.className = "entries__spacer";
    tr.setAttribute("aria-hidden", "true");
    tr.innerHTML = `<td colspan="4" style="height:${Math.max(0, Math.round(height))}px"></td>`;
    return tr;
  }

  /** A row not fetched yet. */
  function pending() {
    const tr = document.createElement("tr");
    tr.className = "entries__pending";
    tr.innerHTML = `<td colspan="4" style="height:${rowHeight}px"></td>`;
    return tr;
  }

  /** Draws the rows in view; rows out of view are saved if needed, then dropped. */
  function draw() {
    const body = listBody();
    if (!body || gone) return;
    // A recorder's popover is anchored to its row: wait for it.
    if ([...drawn.values()].some((tr) => tr.hasAttribute("data-recording"))) return;
    const [first, last] = range();
    for (const [i, tr] of [...drawn]) {
      if (i >= first && i < last) continue;
      if (tr.contains(document.activeElement)) /** @type {HTMLElement} */ (document.activeElement).blur();
      if (isDirty(tr)) {
        if (autoSave()) commit(tr);
        else syncRowDirty(tr);
      }
      rows.delete(tr);
      drawn.delete(i);
      removeRow(tr);
    }
    /** @type {HTMLTableRowElement[]} */
    const want = [];
    for (let i = first; i < last; i++) {
      const data = cache.get(i);
      let tr = drawn.get(i);
      if (data && (!tr || (!busy(tr) && drawnFrom.get(tr) !== signature(data)))) {
        if (tr) rows.delete(tr);
        tr = makeRow(theory, selected ?? "", data, i + 1);
        drawnFrom.set(tr, signature(data));
        drawn.set(i, tr);
      } else if (!tr) {
        tr = /** @type {HTMLTableRowElement} */ (pending());
      }
      want.push(tr);
    }
    // Each row with a note brings it along, right under it.
    want.splice(0, want.length, ...want.flatMap((tr) => {
      const line = notes.get(tr);
      return line ? [tr, line] : [tr];
    }));
    // Put the rows in order without moving the ones kept: moving the one
    // being edited would take its focus. Kept rows are already in order.
    const top = body.firstElementChild?.classList.contains("entries__spacer") ? /** @type {HTMLTableRowElement} */ (body.firstElementChild) : body.insertBefore(spacer(0), body.firstChild);
    const keep = new Set(want);
    for (const child of [...body.children]) if (child !== top && !keep.has(/** @type {HTMLTableRowElement} */ (child))) child.remove();
    /** @type {Element | null} */
    let at = top.nextElementSibling;
    for (const tr of want) {
      if (at === tr) at = at.nextElementSibling;
      else body.insertBefore(tr, at);
    }
    /** @type {HTMLElement} */ (top.firstElementChild).style.height = `${first * rowHeight}px`;
    body.append(spacer((matched - last) * rowHeight));
    if (!measured) {
      const sample = want.find((tr) => tr.matches("tr:not(.entries__pending, .entries__note)") && !tr.querySelector(".cell-label, .cell-comment"));
      if (sample && sample.offsetHeight > 10) {
        rowHeight = sample.offsetHeight;
        measured = true;
      }
    }
    // Pages the rows in view need.
    for (let p = Math.floor(first / PAGE); p * PAGE < last; p++) {
      if (!asking.has(p)) fetchPage(p, listGen);
    }
  }

  function renderCounts() {
    const count = detailPane.querySelector("[data-entry-count]");
    if (!count) return;
    const n = (/** @type {number} */ x) => x.toLocaleString("en-US");
    count.textContent = filter.trim() ? `${n(matched)} of ${n(total)} entries` : `${n(total)} ${total === 1 ? "entry" : "entries"}`;
    const empty = /** @type {HTMLElement} */ (detailPane.querySelector(".entries-empty"));
    empty.hidden = matched > 0 || (tbody()?.childElementCount ?? 0) > 0;
    empty.innerHTML = filter.trim()
      ? `<p>No entries match “${esc(filter)}”.</p><button type="button" class="btn btn--ghost btn--sm" data-action="clear-filter">Clear filter</button>`
      : `<p><strong>This dictionary is empty</strong></p><p>Add an entry to define your first stroke.</p>`;
  }

  /**
   * @param {string} forTheory @param {string} file @param {Row | null} row @param {number} [line]
   * @param {{ kind: "shortcut" | "command", translation: string, label?: string }} [preset] a new shortcut or command
   */
  function makeRow(forTheory, file, row, line, preset) {
    const tr = document.createElement("tr");
    const text = row?.translation ?? preset?.translation ?? "";
    const kind = row?.kind ?? preset?.kind ?? "word";
    const status = row?.status ?? "";
    const mark = status === "changed" ? "edited" : status;
    // Shortcut mode off: every row is raw text; multi-combo shortcuts fall back to raw text too.
    const rich = shortcutMode;
    const keycaps = rich && kind === "shortcut" && (!text || Boolean(parseShortcut(text)));
    tr.innerHTML = `
      <td class="entries__line">${line ?? "+"}</td>
      <td><input class="cell steno" value="${esc(row?.key ?? "")}" aria-label="Stroke" spellcheck="false" data-field="stroke" />
        ${mark ? `<span class="entry-mark entry-mark--${esc(status)}" title="${status === "added" ? "Added by you: not in the file" : "Edited by you: the file says otherwise"}">${mark}</span>` : ""}</td>
      <td>${keycaps
        ? `<input type="hidden" data-field="translation" /><button type="button" class="keycaps-btn" data-record-keys>${keycapsInner(text)}</button>`
        : `<div class="cell-wrap">${/[\r\n]/.test(text)
          // An <input> drops line breaks, so those entries get a textarea.
          ? `<textarea class="cell" rows="2" aria-label="Translation" spellcheck="false" data-field="translation"></textarea>`
          : braceInput(`aria-label="Translation" spellcheck="false" data-field="translation"`)}
          <button type="button" class="icon-btn icon-btn--sm cell-record-keys" data-record-keys aria-label="Record keyboard shortcut" title="Record keyboard shortcut">${icon("keyboard", { size: 14 })}</button></div>`}
        ${rich && kind === "command" && (row?.label || preset?.label) ? `<small class="cell-label">${esc(row?.label ?? preset?.label ?? "")}</small>` : ""}
        ${row?.note ? `<small class="cell-comment" title="Note on your edit">${esc(row.note)}</small>` : ""}</td>
      <td class="entries__act">${status ? `<button type="button" class="icon-btn icon-btn--sm" data-reset aria-label="Reset ${esc(row?.key ?? "")} to the file" title="${status === "added" ? "Remove: not in the file" : "Back to the file's translation"}">${icon("undo", { size: 14 })}</button>` : ""}<button type="button" class="icon-btn icon-btn--sm" data-delete aria-label="Delete ${esc(row?.key || "entry")}">${icon("trash", { size: 14 })}</button></td>`;
    const field = cell(tr, "translation");
    field.value = text;
    syncMirror(field);
    const keys = tr.querySelector(".keycaps-btn");
    if (keys) keys.setAttribute("aria-label", keysLabelFor(text));
    rows.set(tr, {
      theory: forTheory, file, key: row?.key ?? null, translation: text, valid: row?.valid ?? true,
      shownStroke: row?.key ?? "", shownText: field.value, queue: Promise.resolve(true),
      kind, shadowedBy: row?.shadowedBy ?? "",
    });
    if (row) {
      showState(tr, row.valid, row.shadowedBy);
      const draft = !autoSave() ? pendingEdits.get(row.key) : undefined;
      if (draft) {
        cell(tr, "stroke").value = draft.stroke;
        field.value = draft.translation;
        syncMirror(field);
        if (keys) {
          keys.innerHTML = keycapsInner(draft.translation);
          keys.setAttribute("aria-label", keysLabelFor(draft.translation));
        }
        tr.classList.add("is-unsaved");
      }
    }
    return tr;
  }

  /** What a shortcut's keycaps button shows. @param {string} text */
  function keycapsInner(text) {
    const shortcut = parseShortcut(text);
    if (shortcut) return shortcutHtml(shortcut);
    return text ? `<code>${esc(text)}</code>` : `<span class="keycaps-btn__empty">${recordIcon()} Record keys</span>`;
  }

  /** @param {string} text */
  function keysLabelFor(text) {
    const shortcut = parseShortcut(text);
    return shortcut ? `Keys: ${comboWords(shortcut.combo)}${shortcut.repeat > 1 ? `, ${shortcut.repeat} times` : ""}. Press to record other keys.` : "Record keys";
  }

  /** Removes an untouched new row once focus is no longer in it. @param {HTMLTableRowElement} tr */
  function discardIfEmpty(tr) {
    const state = rows.get(tr);
    if (!state || !tr.isConnected || state.key !== null || isDirty(tr) || tr.contains(document.activeElement) || tr.hasAttribute("data-recording")) return;
    rows.delete(tr);
    removeRow(tr);
    renderCounts();
  }

  /** The Key Combo Recorder for a row (shortcut keycaps or inline keyboard icon). @param {HTMLTableRowElement} tr @param {HTMLElement} button */
  async function recordKeysInto(tr, button) {
    const state = rows.get(tr);
    if (!state) return;
    const field = cell(tr, "translation");
    tr.setAttribute("data-recording", "");
    const next = await recordShortcut(button, field.value);
    tr.removeAttribute("data-recording");
    if (next === null || !tr.isConnected || next === field.value) {
      queueMicrotask(() => discardIfEmpty(tr));
      return;
    }
    field.value = next;
    syncMirror(field);
    const keycapsBtn = /** @type {HTMLElement | null} */ (tr.querySelector(".keycaps-btn"));
    if (keycapsBtn) {
      keycapsBtn.innerHTML = keycapsInner(next);
      keycapsBtn.setAttribute("aria-label", keysLabelFor(next));
    }
    syncRowDirty(tr);
    scheduleCheck(tr);
    if (cell(tr, "stroke").value.trim()) {
      if (autoSave()) commit(tr);
    } else cell(tr, "stroke").focus();
  }

  /** @param {Element} tr @param {"stroke" | "translation"} field */
  function cell(tr, field) {
    return /** @type {HTMLInputElement} */ (tr.querySelector(`[data-field="${field}"]`));
  }

  /**
   * A row's note: a state, an error, or a tip (marked "!"). It is a line of
   * its own right under the row, as wide as the table (under the stroke and
   * the translation), so the row keeps its size; the stroke field names it
   * for screen readers. No text takes it away.
   * @param {HTMLTableRowElement} tr @param {string} text @param {boolean} [error] @param {boolean} [tip]
   */
  function note(tr, text, error = false, tip = false) {
    const stroke = cell(tr, "stroke");
    stroke.classList.toggle("is-error", error && Boolean(text));
    let line = notes.get(tr);
    if (!text) {
      line?.remove();
      notes.delete(tr);
      tr.classList.remove("has-note");
      stroke.removeAttribute("aria-describedby");
      return;
    }
    if (!line) {
      line = document.createElement("tr");
      line.className = "entries__note";
      line.innerHTML = `<td></td><td colspan="3"><small class="cell-note" id="entry-note-${++noteSeq}" role="status"></small></td>`;
      notes.set(tr, line);
    }
    const small = /** @type {HTMLElement} */ (line.querySelector(".cell-note"));
    small.textContent = text;
    if (tip) small.prepend(Object.assign(document.createElement("span"), { className: "tip-mark", textContent: "!", ariaHidden: "true" }));
    small.classList.toggle("is-error", error);
    small.classList.toggle("is-tip", tip);
    line.classList.toggle("is-error", error);
    line.classList.toggle("is-tip", tip);
    stroke.setAttribute("aria-describedby", small.id);
    tr.classList.add("has-note");
    if (tr.parentElement && tr.nextElementSibling !== line) tr.after(line);
  }

  /** @param {Element} tr @param {boolean} valid @param {string} shadowedBy */
  function showState(tr, valid, shadowedBy) {
    note(tr, !valid ? "Not valid steno, so it is never used." : shadowedBy ? `${shadowedBy} is higher and wins for this stroke.` : "");
    cell(tr, "stroke").classList.toggle("is-warn", !valid || Boolean(shadowedBy));
  }

  /** @param {HTMLTableRowElement} tr */
  function isDirty(tr) {
    const state = rows.get(tr);
    if (!state) return false;
    return cell(tr, "stroke").value !== state.shownStroke || cell(tr, "translation").value !== state.shownText;
  }

  /** Keeps a row's `.is-unsaved` state, offscreen `pendingEdits`, and Save buttons in sync. @param {HTMLTableRowElement} tr */
  function syncRowDirty(tr) {
    const state = rows.get(tr);
    if (!state) return;
    const dirty = isDirty(tr);
    tr.classList.toggle("is-unsaved", dirty && !autoSave());
    if (!autoSave() && state.key !== null) {
      if (dirty) {
        pendingEdits.set(state.key, {
          theory: state.theory, file: state.file, key: state.key, expected: state.translation,
          stroke: cell(tr, "stroke").value, translation: cell(tr, "translation").value,
          shownStroke: state.shownStroke, shownText: state.shownText,
        });
      } else {
        pendingEdits.delete(state.key);
      }
    }
    syncSaveButtons();
  }

  function unsavedCount() {
    if (autoSave()) return [...rows.keys()].filter(isDirty).length;
    let count = pendingEdits.size;
    for (const [tr, state] of rows) {
      if (state.key === null && isDirty(tr)) count++;
      else if (state.key !== null && isDirty(tr) && !pendingEdits.has(state.key)) count++;
    }
    return count;
  }

  const hasUnsaved = () => unsavedCount() > 0;

  function unsavedDescription() {
    const n = unsavedCount();
    const name = items().find((d) => d.file === selected)?.name ?? "this dictionary";
    return `You have ${n} unsaved ${n === 1 ? "edit" : "edits"} in ${name}.`;
  }

  function syncSaveButtons() {
    const group = /** @type {HTMLElement | null} */ (detailPane.querySelector("[data-save-group]"));
    if (!group) return;
    const manual = !autoSave();
    group.hidden = !manual;
    if (!manual) return;
    const n = unsavedCount();
    const saveBtn = /** @type {HTMLButtonElement | null} */ (group.querySelector("[data-action='save-all']"));
    const discardBtn = /** @type {HTMLButtonElement | null} */ (group.querySelector("[data-action='discard-all']"));
    if (saveBtn) {
      saveBtn.disabled = n === 0;
      const label = saveBtn.querySelector("span");
      if (label) label.textContent = n > 0 ? `Save (${n})` : "Save";
    }
    if (discardBtn) discardBtn.disabled = n === 0;
  }

  function syncAutoSave() {
    syncSaveButtons();
    for (const tr of rows.keys()) tr.classList.toggle("is-unsaved", isDirty(tr) && !autoSave());
  }

  /**
   * Saves a row if it changed. False: it is still unsaved.
   * @param {HTMLTableRowElement} tr
   * @returns {Promise<boolean>}
   */
  function commit(tr) {
    const state = rows.get(tr);
    if (!state) return Promise.resolve(true);
    state.queue = state.queue.then(() => saveRow(tr, state));
    return state.queue;
  }

  /** @param {HTMLTableRowElement} tr @param {RowState} state */
  async function saveRow(tr, state) {
    const strokeField = cell(tr, "stroke");
    const textField = cell(tr, "translation");
    const typed = strokeField.value;
    const text = textField.value;
    if (typed === state.shownStroke && text === state.shownText) return true;
    const adding = state.key === null;
    if (adding && !typed.trim() && !text) return true;
    const needText = requireBoth();
    if (!typed.trim() || (needText && !text.trim())) {
      note(tr, typed.trim() ? "Type a translation to save this entry." : "Type a stroke to save this entry.", true);
      return false;
    }
    const change = {
      stroke: typed === state.key ? typed : typed.trim().toUpperCase().replace(/\s+/g, "/"),
      // Unchanged text goes back as stored: a textarea turns CRLF into LF.
      translation: text === state.shownText ? state.translation : text,
      ...(adding ? {} : { key: /** @type {string} */ (state.key), expected: state.translation }),
    };
    try {
      const result = await dictionaries.edit(state.theory, state.file, change);
      const prevKey = state.key;
      // Anything typed while this saved stays, and is saved next.
      if (strokeField.value === typed) strokeField.value = result.key;
      // `text`, not the field now: text typed while this saved is still unsaved.
      Object.assign(state, { key: result.key, translation: change.translation, shownStroke: result.key, shownText: text,
        valid: state.valid || typed !== state.key, shadowedBy: result.shadowedBy });
      if (prevKey !== null) pendingEdits.delete(prevKey);
      pendingEdits.delete(result.key);
      tr.classList.toggle("is-unsaved", isDirty(tr) && !autoSave());
      tr.querySelector("[data-delete]")?.setAttribute("aria-label", `Delete ${result.key}`);
      showState(tr, state.valid, result.shadowedBy);
      // Rust says what the entry is now: edited back to the file's value, it has no mark.
      setMark(tr, result.status ?? (adding || tr.querySelector(".entry-mark--added") ? "added" : "changed"));
      if (tr.isConnected) {
        if (adding) { total++; matched++; }
        renderCounts();
        flashSaved();
      }
      syncSaveButtons();
      // The list may have moved: an added entry is listed first, a new stroke elsewhere.
      stale();
      // A new row saved goes into the list once you leave it.
      if (adding && tr.parentElement === tbody()) {
        if (tr.contains(document.activeElement)) tr.setAttribute("data-saved-new", "");
        else dropNew(tr);
      }
      return true;
    } catch (error) {
      note(tr, String(error), true);
      if (!tr.isConnected) report(`${typed} was not saved. ${error}`);
      return false;
    }
  }

  async function commitAll() {
    const changed = [...rows.keys()].filter(isDirty);
    const results = await Promise.all(changed.map(commit));
    const failed = changed[results.indexOf(false)];
    if (failed) {
      if (failed.isConnected) {
        cell(failed, "stroke").focus();
        toast("Finish or clear the unsaved entry first.", { tone: "error" });
      }
      syncSaveButtons();
      return false;
    }
    // Commit any offscreen edits preserved in `pendingEdits` while scrolled away.
    for (const [key, edit] of [...pendingEdits]) {
      const stroke = edit.stroke === key ? edit.stroke : edit.stroke.trim().toUpperCase().replace(/\s+/g, "/");
      if (!stroke) {
        toast(`“${key}” needs a stroke to save.`, { tone: "error" });
        syncSaveButtons();
        return false;
      }
      if (requireBoth() && !edit.translation.trim()) {
        toast(`“${key}” needs a translation to save.`, { tone: "error" });
        syncSaveButtons();
        return false;
      }
      try {
        await dictionaries.edit(edit.theory, edit.file, {
          key, expected: edit.expected, stroke,
          translation: edit.translation === edit.shownText ? edit.expected : edit.translation,
        });
        pendingEdits.delete(key);
        flashSaved();
        stale();
      } catch (error) {
        report(`${stroke} was not saved. ${error}`);
        syncSaveButtons();
        return false;
      }
    }
    syncSaveButtons();
    return true;
  }

  function discardAll() {
    pendingEdits.clear();
    for (const [tr, state] of [...rows]) {
      if (state.key === null) {
        rows.delete(tr);
        removeRow(tr);
      } else {
        cell(tr, "stroke").value = state.shownStroke;
        const textField = cell(tr, "translation");
        textField.value = state.shownText;
        syncMirror(textField);
        const keys = tr.querySelector(".keycaps-btn");
        if (keys) {
          keys.innerHTML = keycapsInner(state.shownText);
          keys.setAttribute("aria-label", keysLabelFor(state.shownText));
        }
        tr.classList.remove("is-unsaved");
        showState(tr, state.valid, state.shadowedBy);
      }
    }
    renderCounts();
    syncSaveButtons();
  }

  /** Prompts Save / Don't save / Cancel when auto-save is off and edits are pending. */
  async function guardUnsaved() {
    if (!hasUnsaved()) return true;
    if (autoSave()) return commitAll();
    const answer = await askUnsaved({ detail: unsavedDescription() });
    if (answer === "save") return commitAll();
    if (answer === "discard") {
      discardAll();
      return true;
    }
    return false;
  }

  let savedTimer = 0;
  const flashSaved = () => {
    const saved = /** @type {HTMLElement | null} */ (detailPane.querySelector("[data-saved]"));
    if (!saved) return;
    saved.innerHTML = `${icon("check", { size: 13 })}Saved`;
    saved.classList.add("is-visible");
    window.clearTimeout(savedTimer);
    savedTimer = window.setTimeout(() => saved.classList.remove("is-visible"), 1600);
  };

  /** A new row, saved and left: the list shows it from now on. @param {HTMLTableRowElement} tr */
  function dropNew(tr) {
    rows.delete(tr);
    removeRow(tr);
    renderCounts();
    stale();
  }

  /** @param {{ kind: "shortcut" | "command", translation: string, label?: string }} [preset] */
  async function addRow(preset) {
    const tb = tbody();
    if (!tb || !selected) return;
    const input = /** @type {HTMLInputElement} */ (detailPane.querySelector("[data-filter]"));
    if (filter || input.value) {
      if (!(await guardUnsaved())) return;
      filter = input.value = "";
      await reload();
    }
    if (!tb.isConnected) return;
    let tr = preset ? undefined : /** @type {HTMLTableRowElement[]} */ ([...tb.children]).find((r) => rows.get(r)?.key === null && rows.get(r)?.kind === "word" && !isDirty(r));
    if (!tr) {
      tr = makeRow(theory, selected, null, undefined, preset);
      tb.prepend(tr);
    }
    const box = scroller();
    if (box) box.scrollTop = 0;
    renderCounts();
    cell(tr, "stroke").focus();
  }

  /** @param {HTMLTableRowElement} tr */
  async function deleteRow(tr) {
    const state = rows.get(tr);
    if (!state) return;
    await state.queue;
    const focusAfter = () => {
      const line = notes.get(tr);
      const next = /** @type {HTMLElement | null} */ ((line ?? tr).nextElementSibling ?? tr.previousElementSibling);
      rows.delete(tr);
      for (const [i, t] of drawn) if (t === tr) drawn.delete(i);
      removeRow(tr);
      renderCounts();
      /** @type {HTMLElement | null} */ (next?.querySelector("[data-delete]") ?? detailPane.querySelector("[data-action='add-row']"))?.focus();
    };
    const { key, translation, file } = state;
    const forTheory = state.theory;
    if (key === null) return focusAfter();
    /** @type {Awaited<ReturnType<typeof dictionaries.edit>>} */
    let deleted;
    try {
      deleted = await dictionaries.edit(forTheory, file, { key, expected: translation });
    } catch (error) {
      note(tr, String(error), true);
      return;
    }
    if (tr.isConnected) {
      total--;
      matched--;
      focusAfter();
    }
    stale();
    // Undo takes back this delete by its batch: the entry as it was, never a new add.
    toast(`Deleted ${key}`, deleted.batch ? {
      action: {
        label: "Undo",
        run: async () => {
          try {
            await dictionaries.takeBack(forTheory, file, deleted.batch);
            if (gone || forTheory !== theory || file !== selected) return;
            stale();
          } catch (error) {
            report(error);
          }
        },
      },
    } : {});
  }

  /** Marks a row as edited or added by you, with its Reset button; "" takes both off. @param {Element} tr @param {"" | "changed" | "added"} status */
  function setMark(tr, status) {
    tr.querySelector(".entry-mark")?.remove();
    if (!status) {
      tr.querySelector("[data-reset]")?.remove();
      return;
    }
    const mark = document.createElement("span");
    mark.className = `entry-mark entry-mark--${status}`;
    mark.textContent = status === "changed" ? "edited" : "added";
    mark.title = status === "added" ? "Added by you: not in the file" : "Edited by you: the file says otherwise";
    // After the stroke's field and record button, as a new row draws it.
    const stroke = cell(tr, "stroke");
    (stroke.closest(".cell-wrap") ?? stroke).after(mark);
    const act = tr.querySelector(".entries__act");
    if (act && !act.querySelector("[data-reset]")) {
      act.insertAdjacentHTML("afterbegin", `<button type="button" class="icon-btn icon-btn--sm" data-reset aria-label="Reset to the file" title="Back to the file's translation">${icon("undo", { size: 14 })}</button>`);
    }
  }

  /** One entry back to its file's value (or gone, if you added it). @param {HTMLTableRowElement} tr */
  async function resetRow(tr) {
    const state = rows.get(tr);
    if (!state?.key) return;
    await state.queue;
    try {
      const done = await dictionaries.resetEntry(state.theory, state.file, state.key);
      toast(done.now === null ? `${done.key} removed: it is not in the file` : `${done.key} is “${done.now}” again, as in the file`, {
        action: { label: "Undo", run: () => dictionaries.takeBack(state.theory, state.file, done.batch).then(() => {
          stale();
        }, report) },
      });
      stale();
    } catch (error) {
      note(tr, String(error), true);
    }
  }

  // ---------- the duplicate tip (search-engine.md §7.4): a tip, never a block ----------

  let checkTimer = 0;
  const checks = latest();

  /** @param {HTMLTableRowElement} tr */
  function scheduleCheck(tr) {
    window.clearTimeout(checkTimer);
    checkTimer = window.setTimeout(() => checkNew(tr), 450);
  }

  /**
   * A new entry, or one whose stroke changed: does another dictionary on the
   * stack have the stroke? You can still add it. A lower one's entry is
   * hidden (shadowed) while this one wins; a higher one's wins over this.
   * The same stroke in this dictionary is refused when saved, so that is
   * said as an error.
   * @param {HTMLTableRowElement} tr
   */
  async function checkNew(tr) {
    const state = rows.get(tr);
    if (!state || !inTauri) return;
    const stroke = cell(tr, "stroke").value.trim().toUpperCase().replace(/\s+/g, "/");
    const isNew = state.key === null;
    const current = checks.next();
    /** @type {Awaited<ReturnType<typeof dictionaries.writers>>} */
    let found = [];
    try {
      if (stroke && (isNew || stroke !== state.key)) found = await dictionaries.writers(stroke);
    } catch {
      return; // the tip is a help; saving works without it
    }
    const now = rows.get(tr);
    if (gone || !current() || !tr.isConnected || !now) return;
    const tip = dictionaries.duplicateTip(found, now.file, items().map((d) => d.file));
    if (tip) {
      note(tr, tip.text, tip.error, !tip.error);
    } else if (tr.hasAttribute("data-dup-note")) {
      // Fixed since: the row's own state is back.
      tr.removeAttribute("data-dup-note");
      showState(tr, now.valid, now.shadowedBy);
      return;
    } else {
      return;
    }
    // Only a higher dictionary's entry makes this one unused.
    cell(tr, "stroke").classList.toggle("is-warn", Boolean(tip.higher));
    tr.setAttribute("data-dup-note", "");
  }

  let filterTimer = 0;
  /** @param {string} value */
  async function setFilter(value) {
    if (!(await guardUnsaved())) return;
    filter = value;
    await reload();
  }

  detailPane.addEventListener("mousedown", (event) => {
    // Keep focus in the translation cell when clicking the topbar Command button.
    if (/** @type {HTMLElement} */ (event.target).closest("[data-action='add-command']")) event.preventDefault();
  });

  detailPane.addEventListener("focusin", (event) => {
    const t = /** @type {HTMLElement} */ (event.target);
    if (t.matches(`.entries [data-field="translation"]:not([readonly]):not([type="hidden"])`)) {
      activeTranslation = /** @type {HTMLInputElement | HTMLTextAreaElement} */ (t);
    } else if (t.closest(".entries")) {
      activeTranslation = null;
    }
  });

  detailPane.addEventListener("click", async (event) => {
    const target = /** @type {HTMLElement} */ (event.target);
    if (target.closest("[data-shadows]")) return actions.navigate("shadows", {});
    const del = target.closest("[data-delete]");
    if (del) return void deleteRow(/** @type {HTMLTableRowElement} */ (del.closest("tr")));
    const reset = target.closest("[data-reset]");
    if (reset) return void resetRow(/** @type {HTMLTableRowElement} */ (reset.closest("tr")));
    const keys = /** @type {HTMLElement | null} */ (target.closest("[data-record-keys]"));
    if (keys) return void recordKeysInto(/** @type {HTMLTableRowElement} */ (keys.closest("tr")), keys);
    const find = /** @type {HTMLElement | null} */ (target.closest("[data-find]"));
    if (find) {
      const key = find.dataset.find ?? "";
      // In Tables there is no list to filter: to Entries first.
      if (!detailPane.querySelector("[data-filter]")) {
        if (key.startsWith("@") || !selected || !(await guardUnsaved())) return;
        moduleView = "entries";
        showFile(selected);
      }
      const input = /** @type {HTMLInputElement | null} */ (detailPane.querySelector("[data-filter]"));
      if (!input) return;
      input.value = key;
      return void setFilter(key);
    }
    const actionBtn = /** @type {HTMLElement | null} */ (target.closest("[data-action]"));
    switch (actionBtn?.dataset.action) {
      case "back": ctx.showList(); break;
      case "add-row": addRow(); break;
      case "add-shortcut": addRow({ kind: "shortcut", translation: "" }); break;
      case "add-command": {
        const anchor = /** @type {HTMLElement} */ (actionBtn);
        if (activeTranslation?.isConnected && document.activeElement === activeTranslation) {
          const field = activeTranslation;
          const trimmed = field.value.trim();
          const isWord = Boolean(trimmed) && !/^(\{MODE:|\{\^\r?\n|\{\*|\{\})/.test(trimmed);
          const openStandalone = () => {
            openMenu(anchor, commandMenuItems(ctx.commands(), (c) => {
              field.focus();
              insertAt(field, `${c.translation}$`);
            }), { placement: "bottom-end", label: "Standalone commands" });
          };
          if (isWord) {
            openMenu(anchor, wordCommandMenuItems(trimmed, ctx.commands(), (ins) => {
              field.focus();
              smartInsert(field, ins);
            }, openStandalone), { placement: "bottom-end", label: "Word commands" });
          } else {
            openStandalone();
          }
        } else {
          openMenu(anchor, commandMenuItems(ctx.commands(), (c) => {
            addRow({ kind: "command", translation: c.translation, label: c.label });
          }), { placement: "bottom-end", label: "Add a command" });
        }
        break;
      }
      case "save-all":
        commitAll();
        break;
      case "discard-all":
        discardAll();
        break;
      case "shortcut-mode": {
        const kept = filter;
        guardUnsaved().then((ok) => {
          if (!ok || !selected) return;
          shortcutMode = !shortcutMode;
          showFile(selected);
          if (kept) {
            /** @type {HTMLInputElement} */ (detailPane.querySelector("[data-filter]")).value = kept;
            setFilter(kept);
          }
        });
        break;
      }
      case "module-view": {
        const view = /** @type {"entries" | "tables"} */ (actionBtn.dataset.view);
        if (view === moduleView) break;
        guardUnsaved().then((ok) => {
          if (!ok || !selected) return;
          moduleView = view;
          showFile(selected);
        });
        break;
      }
      case "history":
        if (selected) actions.navigate("history", { file: selected });
        break;
      case "reveal": if (selected) dictionaries.reveal(theory, selected).catch(report); break;
      case "clear-filter": {
        const input = /** @type {HTMLInputElement} */ (detailPane.querySelector("[data-filter]"));
        input.value = "";
        input.focus();
        setFilter("");
        break;
      }
      case "copy-path": {
        const path = items().find((d) => d.file === selected)?.path ?? "";
        copyText(path, "Path copied");
      }
    }
  });

  detailPane.addEventListener("input", (event) => {
    const target = /** @type {HTMLInputElement} */ (event.target);
    const row = /** @type {HTMLTableRowElement | null} */ (target.closest(".entries tbody tr"));
    if (target.matches(".cell-hl > input")) syncMirror(target);
    if (row && rows.has(row)) {
      syncRowDirty(row);
      return scheduleCheck(row);
    }
    if (!target.matches("[data-filter]")) return;
    window.clearTimeout(filterTimer);
    const file = selected;
    filterTimer = window.setTimeout(() => { if (file === selected) setFilter(target.value); }, FILTER_DELAY_MS);
  });

  // A row saves on blur only when auto-save is on; otherwise it stays unsaved until Save / Ctrl+S.
  detailPane.addEventListener("focusout", (event) => {
    const tr = /** @type {HTMLTableRowElement | null} */ (/** @type {HTMLElement} */ (event.target).closest(".entries tbody tr"));
    const next = /** @type {Node | null} */ (event.relatedTarget);
    const state = tr && rows.get(tr);
    // A recorder has the focus for now; the row saves when it is done.
    if (!tr || !state || !tr.isConnected || (next && tr.contains(next)) || tr.hasAttribute("data-recording")) return;
    if (isDirty(tr)) {
      if (autoSave()) commit(tr);
      else syncRowDirty(tr);
    } else if (tr.hasAttribute("data-saved-new")) {
      queueMicrotask(() => { if (tr.isConnected && !tr.contains(document.activeElement) && !isDirty(tr)) dropNew(tr); });
    } else if (state.key === null && document.hasFocus()) {
      // An untouched new row goes away; removing it inside focusout would throw.
      queueMicrotask(() => discardIfEmpty(tr));
    }
  });

  detailPane.addEventListener("keydown", async (event) => {
    const input = /** @type {HTMLInputElement} */ (event.target);
    const field = input.dataset.field;
    const tr = /** @type {HTMLTableRowElement | null} */ (input.closest("tr"));
    const state = tr && rows.get(tr);
    if (!tr || !state) return;
    if (event.key === "Escape" && state.key === null) {
      rows.delete(tr);
      removeRow(tr);
      renderCounts();
      syncSaveButtons();
      return;
    }
    if (!field) return;
    if (event.key === "Escape") {
      input.value = field === "stroke" ? state.shownStroke : state.shownText;
      syncMirror(input);
      note(tr, "");
      syncRowDirty(tr);
      input.blur();
      return;
    }
    if (event.key !== "Enter" || event.isComposing || (input.tagName === "TEXTAREA" && event.shiftKey)) return;
    event.preventDefault();
    if (field === "stroke") {
      // On to the translation when it can be typed in; a shortcut with no
      // keys yet goes to its keycaps; with keys set it advances/saves.
      const translation = cell(tr, "translation");
      const keys = /** @type {HTMLElement | null} */ (tr.querySelector(".keycaps-btn"));
      if (!keys && !translation.readOnly) return translation.focus();
      if (keys && !translation.value) return keys.focus();
    }
    // Manual Save mode (default): Enter only moves to the next row, never saves (use Save or Ctrl+S).
    if (!autoSave()) {
      syncRowDirty(tr);
      let next = tr.nextElementSibling;
      while (next && !rows.has(/** @type {HTMLTableRowElement} */ (next))) next = next.nextElementSibling;
      if (next) {
        cell(next, "stroke").focus();
        next.scrollIntoView({ block: "nearest" });
      } else {
        input.blur();
      }
      return;
    }
    // Auto-save on: Enter saves and moves on, like a spreadsheet; after a new entry, another.
    const adding = state.key === null;
    if (!(await commit(tr)) || !tr.isConnected) return;
    if (adding) return void addRow(shortcutMode && state.kind === "shortcut" ? { kind: "shortcut", translation: "" } : undefined);
    let next = tr.nextElementSibling;
    while (next && !rows.has(/** @type {HTMLTableRowElement} */ (next))) next = next.nextElementSibling;
    if (next) {
      cell(next, "stroke").focus();
      next.scrollIntoView({ block: "nearest" });
    } else {
      input.blur();
    }
  });

  /** Ctrl+S / Cmd+S saves all unsaved edits in the open dictionary. @param {KeyboardEvent} event */
  const onWindowKeydown = (event) => {
    if ((event.ctrlKey || event.metaKey) && !event.altKey && event.key.toLowerCase() === "s") {
      event.preventDefault();
      if (hasUnsaved()) commitAll();
    }
  };
  window.addEventListener("keydown", onWindowKeydown);

  // Scrolling draws the rows in view; a field's highlight follows its text.
  detailPane.addEventListener("scroll", (event) => {
    const target = /** @type {HTMLElement} */ (event.target);
    if (target.matches?.("[data-list]")) scheduleDraw();
    else if (target.matches?.(".cell-hl > input")) syncMirror(/** @type {HTMLInputElement} */ (target));
  }, true);
  const onResize = () => scheduleDraw();
  window.addEventListener("resize", onResize);
  const stopCapture = captureStrokes(detailPane, `.entries [data-field="stroke"]`);

  /** Rows with unsaved typing are saved (each in the theory it was typed in). */
  function commitDirty() {
    for (const tr of [...rows.keys()].filter(isDirty)) commit(tr).then((ok) => { if (!ok) report(`${cell(tr, "stroke").value || "The new entry"} was not saved.`); });
  }

  /**
   * Opens at what the screen was asked for: from Search a dictionary by file
   * or name, at an entry (`file`, `find`); a new row (`add`, with `text`).
   * @param {Record<string, string>} params
   */
  async function openAt(params) {
    // From Search: a dictionary by file or name, at an entry.
    const asked = params.file ? items().find((d) => d.file === params.file || d.name === params.file) : undefined;
    if (asked?.editable && asked.file !== selected) showFile(asked.file);
    if (asked) ctx.showDetail();
    if (params.find && asked?.editable) {
      const input = /** @type {HTMLInputElement | null} */ (detailPane.querySelector("[data-filter]"));
      if (input) {
        input.value = params.find;
        await setFilter(params.find);
        const first = /** @type {HTMLTableRowElement | undefined} */ ([...rows.keys()].find((tr) => rows.get(tr)?.key === params.find) ?? [...rows.keys()][0]);
        if (first) {
          first.classList.add("is-target");
          first.scrollIntoView({ block: "center" });
          // The first part to edit: keycaps for a shortcut, else the translation.
          const translation = cell(first, "translation");
          const keys = /** @type {HTMLElement | null} */ (first.querySelector(".keycaps-btn"));
          (keys ?? (translation.readOnly ? cell(first, "stroke") : translation)).focus();
        }
      }
    }
    if (params.add && items().some((d) => d.file === selected && d.editable)) {
      ctx.showDetail();
      await addRow();
      const tr = [...rows.keys()].find((r) => rows.get(r)?.key === null);
      if (tr && params.text) {
        cell(tr, "translation").value = params.text;
        syncMirror(cell(tr, "translation"));
        cell(tr, "stroke").focus();
        scheduleCheck(tr);
      }
    }
  }

  return {
    showFile,
    commitAll,
    discardAll,
    guardUnsaved,
    hasUnsaved,
    unsavedDescription,
    syncAutoSave,
    stale,
    openAt,
    commitDirty,
    selected: () => selected,
    /** A new visit or theory: nothing shown yet. */
    clear: () => { selected = null; pendingEdits.clear(); activeTranslation = null; },
    /** The entries list is on screen (not Tables, not read-only). */
    hasList: () => Boolean(listBody()),
    setTheory: (/** @type {string} */ t) => { theory = t; },
    stop() {
      window.removeEventListener("keydown", onWindowKeydown);
      window.removeEventListener("resize", onResize);
      window.cancelAnimationFrame(drawFrame);
      window.clearTimeout(staleTimer);
      stopCapture();
      stopTables?.();
      if (autoSave()) commitDirty();
      gone = true;
      window.clearTimeout(filterTimer);
      window.clearTimeout(checkTimer);
    },
  };
}
