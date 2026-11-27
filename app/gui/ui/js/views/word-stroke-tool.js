// @ts-check
// The Advanced editor's outline tool (views/words.js): the strokes field, a
// steno board to press keys by hand, what the strokes write now and where
// (`engine_writes`, with the duplicate tip), Save and Delete. words.js owns
// the word, what the tools are on and the draft; this draws the tool and
// edits the strokes through `ctx`.

import { inTauri } from "../core/tauri.js";
import * as dictionaries from "../core/dictionaries.js";
import { esc } from "../core/dom.js";
import { icon } from "../core/icons.js";
import { latest } from "../core/latest.js";
import { boardHtml, formatStroke, parseStroke } from "../core/steno-board.js";

/** @typedef {import("./words.js").Target} Target */
/** @typedef {import("../core/dictionaries.js").Word} Word */
/** @typedef {import("../core/dictionaries.js").Item} Item */

/** How long the strokes rest before what they write is looked up. */
const TIP_MS = 300;

/** Steno as typed: capitals, strokes split by `/`. @param {string} value */
export const strokeOf = (value) => value.trim().toUpperCase().replace(/\s+/g, "/");

/**
 * Why the strokes can't be saved, or "". `quiet`: an empty stroke (one
 * being started with + Stroke) is no message, only a disabled Save.
 * @param {string} stroke as `strokeOf` gives it @param {{ name: string }} keys the theory (`store.activeTheory()`)
 * @returns {{ message: string, quiet: boolean }}
 */
export function strokeProblem(stroke, keys) {
  if (!stroke) return { message: "No strokes yet.", quiet: true };
  const parts = stroke.split("/");
  const bad = parts.find((p) => p && !parseStroke(p, /** @type {any} */ (keys)));
  if (bad !== undefined) return { message: `“${bad}” isn't a stroke of ${keys.name}'s keys.`, quiet: false };
  if (parts.some((p) => !p)) return { message: "A stroke is empty.", quiet: true };
  return { message: "", quiet: true };
}

/**
 * @param {HTMLElement} tools the tools pane
 * @param {{
 *   word: () => Word | null, target: () => Target | null, busy: () => boolean, gone: () => boolean,
 *   theory: () => string, keys: () => any, draft: () => string, setDraft: (value: string) => void,
 *   canEdit: (file: string) => boolean, nameOf: (file: string) => string, targets: () => Item[], order: () => string[],
 * }} ctx
 */
export function strokeTool(tools, ctx) {
  /** The stroke the board edits; -1: the last one. */
  let boardAt = -1;
  let tipTimer = 0;
  const tipReq = latest();

  /** Which of `strokes` the board edits: the picked one while it is there, else the last. @param {string[]} strokes */
  const boardIndex = (strokes) => (boardAt >= 0 && boardAt < strokes.length ? boardAt : strokes.length - 1);

  /** The outline tool, for an outline of the word or a new one. */
  function draw() {
    const word = ctx.word();
    const target = ctx.target();
    if (!word || !target || target.kind === "text") return;
    const isNew = target.kind === "new";
    const file = target.file;
    const editable = isNew || ctx.canEdit(file);
    const o = target.kind === "outline" ? word.outlines.find((x) => x.file === file && x.outline === target.outline) : undefined;
    const files = ctx.targets();
    tools.innerHTML = `
      <div class="adv-tools__head">
        <h2 class="adv-tools__title">${isNew ? "New outline" : "Outline"}</h2>
        <button type="button" class="icon-btn icon-btn--sm" data-close-tool aria-label="Close the tools" title="Close (Esc)">${icon("close", { size: 14 })}</button>
      </div>
      <div class="adv-tools__body">
        ${isNew
          ? `<label class="adv-field"><span class="adv-field__label">Dictionary</span>
              <select class="select" data-add-to aria-label="Dictionary to add it in">
                ${files.map((d) => `<option value="${esc(d.file)}"${d.file === file ? " selected" : ""}>${esc(d.name)}</option>`).join("")}
              </select></label>`
          : `<p class="adv-tools__where">in <button type="button" class="search-source search-source--edit${dictionaries.isModule(file) ? " is-module" : ""}" data-open-file="${esc(file)}"
              data-open-outline="${esc(o?.outline ?? "")}" title="Open it in Dictionaries">${icon("book", { size: 11 })}${esc(ctx.nameOf(file))}</button>
              ${o?.shadowedBy ? `<span class="adv-tools__off">off: ${esc(o.shadowedBy)} wins</span>` : ""}</p>`}
        <label class="adv-field"><span class="adv-field__label">Strokes</span>
          <span class="adv-field__row">
            <input type="text" class="input steno word-stroke" data-stroke value="${esc(ctx.draft())}" placeholder="Like KPWH-D, or write it on your machine"
              aria-label="Strokes" spellcheck="false" autocomplete="off" ${editable ? "" : "readonly"} />
            ${editable && inTauri ? `<button type="button" class="icon-btn" data-record-stroke aria-label="Record strokes from the machine" title="Record strokes from your machine">${icon("record", { size: 15 })}</button>` : ""}
          </span></label>
        <div class="adv-board" data-board></div>
        <div class="adv-writes" data-writes aria-live="polite"></div>
        <p class="cell-note word-note" data-stroke-note role="status" hidden></p>
      </div>
      <div class="adv-tools__foot">
        ${!editable ? `<p class="adv-editor__hint">${esc(ctx.nameOf(file))} can't be edited.</p>`
          : isNew
            ? `<button type="button" class="btn btn--primary" data-save-stroke>${icon("plus", { size: 15 })}<span>Add</span></button>`
            : `<button type="button" class="btn btn--primary" data-save-stroke>${icon("check", { size: 15 })}<span>Save</span></button>
               <button type="button" class="btn btn--ghost adv-tools__delete" data-delete>${icon("trash", { size: 15 })}<span>Delete</span></button>`}
      </div>`;
    sync();
  }

  /** The strokes field to `value`, and everything that follows it. @param {string} value */
  function setStrokes(value) {
    ctx.setDraft(value);
    const field = /** @type {HTMLInputElement | null} */ (tools.querySelector("[data-stroke]"));
    if (field) field.value = value;
    sync();
  }

  /** Presses or lets go of `key` in the stroke the board edits. @param {string} key */
  function toggleKey(key) {
    const target = ctx.target();
    if (!target || target.kind === "text") return;
    const strokes = strokeOf(ctx.draft()).split("/");
    const at = boardIndex(strokes);
    const on = parseStroke(strokes[at] ?? "", ctx.keys());
    if (!on) return;
    if (!on.delete(key)) on.add(key);
    strokes[at] = formatStroke(on, ctx.keys());
    setStrokes(strokes.join("/"));
  }

  /** The board edits stroke `i`. @param {number} i */
  function pick(i) {
    boardAt = i;
    sync();
  }

  /** + Stroke: an empty stroke at the end, for the board to fill. */
  function addStroke() {
    boardAt = -1;
    setStrokes(`${strokeOf(ctx.draft())}/`);
  }

  /** Takes out the stroke the board shows. */
  function popStroke() {
    const strokes = strokeOf(ctx.draft()).split("/");
    strokes.splice(boardIndex(strokes), 1);
    boardAt = -1;
    setStrokes(strokes.join("/"));
  }

  /** The board, what the strokes write, and the buttons, after the strokes changed. */
  function sync() {
    const target = ctx.target();
    if (!target || target.kind === "text") return;
    const stroke = strokeOf(ctx.draft());
    const strokes = stroke.split("/");
    const at = boardIndex(strokes);
    const on = parseStroke(strokes[at] ?? "", ctx.keys());
    const editable = target.kind === "new" || ctx.canEdit(target.file);
    const problem = strokeProblem(stroke, ctx.keys());
    const board = /** @type {HTMLElement | null} */ (tools.querySelector("[data-board]"));
    if (board) {
      // A board key or button pressed from the keyboard keeps the focus.
      const had = /** @type {HTMLElement | SVGElement | null} */ (document.activeElement);
      const focusSel = had && board.contains(had)
        ? had.dataset.keyId ? `[data-key-id="${CSS.escape(had.dataset.keyId)}"]`
          : had.dataset.pick ? `[data-pick="${CSS.escape(had.dataset.pick)}"]`
            : had.matches("[data-stroke-add]") ? "[data-stroke-add]" : "[data-stroke-pop]"
        : "";
      // More than one stroke: pick the one the board edits.
      const picks = strokes.length > 1 ? `
        <div class="adv-board__picks" role="group" aria-label="Stroke the keys edit">${strokes.map((s, i) => `
          <button type="button" class="chip steno adv-board__pick${i === at ? " is-target" : ""}" data-pick="${i}" aria-pressed="${i === at}"
            title="Stroke ${i + 1} of ${strokes.length}: edit it on the board">${esc(s) || "…"}</button>`).join(`<span class="search-part__slash" aria-hidden="true">/</span>`)}</div>` : "";
      board.innerHTML = `
        <div class="adv-board__head">
          <span class="adv-field__label">Keys${strokes.length > 1 ? ` · stroke ${at + 1} of ${strokes.length}` : ""}</span>
          <span class="adv-board__acts">
            <button type="button" class="btn btn--ghost btn--sm" data-stroke-add ${editable && strokes[strokes.length - 1] ? "" : "disabled"} title="Add a stroke at the end">${icon("plus", { size: 13 })}<span>Stroke</span></button>
            <button type="button" class="btn btn--ghost btn--sm" data-stroke-pop ${editable && stroke ? "" : "disabled"} title="Take out the stroke the board shows">${icon("trash", { size: 13 })}<span>Stroke</span></button>
          </span>
        </div>
        ${picks}
        ${boardHtml(on ?? new Set(), ctx.theory(), { disabled: !editable || !on, label: `Keys of stroke ${at + 1}` })}
        ${problem.quiet ? "" : `<p class="cell-note is-error">${esc(problem.message)}</p>`}`;
      const back = focusSel ? /** @type {HTMLElement | null} */ (board.querySelector(focusSel)) : null;
      if (back && !back.matches(":disabled, [aria-disabled='true']")) back.focus();
      else if (focusSel) /** @type {HTMLElement | null} */ (tools.querySelector("[data-stroke]"))?.focus();
    }
    const save = /** @type {HTMLButtonElement | null} */ (tools.querySelector("[data-save-stroke]"));
    if (save) save.disabled = ctx.busy() || !editable || Boolean(problem.message) || (target.kind === "outline" && stroke === target.outline);
    writes();
  }

  /**
   * What the strokes write now, in every dictionary that has them (the top
   * one wins), and the duplicate tip for the dictionary they go in.
   */
  function writes() {
    window.clearTimeout(tipTimer);
    const current = tipReq.next();
    const host = /** @type {HTMLElement | null} */ (tools.querySelector("[data-writes]"));
    const note = /** @type {HTMLElement | null} */ (tools.querySelector("[data-stroke-note]"));
    const target = ctx.target();
    if (!host || !note || !target || target.kind === "text") return;
    const stroke = strokeOf(ctx.draft());
    const file = target.file;
    const same = target.kind === "outline" ? target.outline : "";
    if (!inTauri || strokeProblem(stroke, ctx.keys()).message) {
      host.innerHTML = "";
      showNote(note, "");
      return;
    }
    tipTimer = window.setTimeout(async () => {
      /** @type {Awaited<ReturnType<typeof dictionaries.writers>>} */
      let found = [];
      try {
        found = await dictionaries.writers(stroke);
      } catch {
        return; // a help only; saving works without it
      }
      if (!current() || ctx.gone() || !host.isConnected) return;
      host.innerHTML = `<span class="adv-field__label">${esc(stroke)} writes</span>${found.length
        ? `<ul class="adv-writes__list">${found.map((f, n) => `
            <li class="${n === 0 ? "is-winner" : "is-off"}"><span class="adv-writes__text">${esc(f.translation)}</span>
              <span class="search-source${dictionaries.isModule(f.dictionary) ? " is-module" : ""}">${esc(ctx.nameOf(f.dictionary))}</span>
              <span class="adv-writes__state">${n === 0 ? "wins" : "off"}</span></li>`).join("")}</ul>`
        : `<p class="adv-editor__hint">Nothing yet: it is free.</p>`}`;
      const tip = stroke === same ? null : dictionaries.duplicateTip(found, file, ctx.order());
      showNote(note, tip?.text ?? "", tip?.error, Boolean(tip && !tip.error));
    }, TIP_MS);
  }

  /** @param {HTMLElement} note @param {string} text @param {boolean} [error] @param {boolean} [tip] */
  function showNote(note, text, error = false, tip = false) {
    note.hidden = !text;
    note.textContent = text;
    if (tip) note.prepend(Object.assign(document.createElement("span"), { className: "tip-mark", textContent: "!", ariaHidden: "true" }));
    note.classList.toggle("is-error", error);
    note.classList.toggle("is-tip", tip);
  }

  return {
    draw,
    sync,
    writes,
    toggleKey,
    pick,
    addStroke,
    popStroke,
    /** Another target: the board starts on the last stroke again. */
    resetBoard: () => { boardAt = -1; },
    stop: () => window.clearTimeout(tipTimer),
  };
}
