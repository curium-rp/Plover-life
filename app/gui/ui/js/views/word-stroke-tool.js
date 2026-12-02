// @ts-check
// The Advanced editor's outline tool (views/words.js): a compact horizontal
// toolbar with the target dictionary status, strokes field (with machine
// capture and record), Delete, and Save/Discard actions in the right corner.
// Live "what these strokes write" and duplicate tips render into the
// right-hand Translate Output pane (`writesHost`).

import { inTauri } from "../core/tauri.js";
import * as dictionaries from "../core/dictionaries.js";
import { esc } from "../core/dom.js";
import { icon } from "../core/icons.js";
import { latest } from "../core/latest.js";
import { parseStroke } from "../core/steno-board.js";

/** @typedef {import("./words.js").Target} Target */
/** @typedef {import("../core/dictionaries.js").Word} Word */

/** How long the strokes rest before what they write is looked up. */
const TIP_MS = 300;

/** Steno as typed: capitals, strokes split by `/`. @param {string} value */
export const strokeOf = (value) => value.trim().toUpperCase().replace(/\s+/g, "/");

/**
 * Why the strokes can't be saved, or "". `quiet`: an empty stroke is no
 * message, only a disabled Save.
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
 * @param {HTMLElement} toolsBar the top tools toolbar
 * @param {{
 *   word: () => Word | null, target: () => Target | null, busy: () => boolean, gone: () => boolean,
 *   theory: () => string, keys: () => any, draft: () => string, setDraft: (value: string) => void,
 *   canEdit: (file: string) => boolean, nameOf: (file: string) => string, order: () => string[],
 *   writesHost: () => HTMLElement | null,
 *   autoSave: () => boolean, unsavedCount: () => number, canSave: () => boolean, syncSaveButtons: () => void,
 * }} ctx
 */
export function strokeTool(toolsBar, ctx) {
  let tipTimer = 0;
  const tipReq = latest();

  /** The outline toolbar, for an existing outline of the word. */
  function draw() {
    const word = ctx.word();
    const target = ctx.target();
    if (!word || !target || target.kind !== "outline") return;
    const file = target.file;
    const editable = ctx.canEdit(file);
    const o = word.outlines.find((x) => x.file === file && x.outline === target.outline);
    const manual = !ctx.autoSave();
    const n = ctx.unsavedCount();
    toolsBar.classList.remove("adv-tools-bar--idle");
    toolsBar.dataset.focusMode = "outline";
    toolsBar.innerHTML = `
      <div class="adv-tools-bar__where">
        <span class="adv-tools-bar__label">in</span>
        <button type="button" class="search-source search-source--edit${dictionaries.isModule(file) ? " is-module" : ""}" data-open-file="${esc(file)}"
          data-open-outline="${esc(o?.outline ?? "")}" title="Open ${esc(ctx.nameOf(file))} in Dictionaries">${icon("book", { size: 11 })}${esc(ctx.nameOf(file))}</button>
        ${o?.shadowedBy ? `<span class="adv-tools__off" title="Shadowed by ${esc(o.shadowedBy)}">off</span>` : ""}
      </div>
      <div class="adv-tools-bar__field">
        <input type="text" class="input steno word-stroke" data-stroke value="${esc(ctx.draft())}" placeholder="Strokes (e.g. KPWH-D) or write on machine"
          aria-label="Strokes" spellcheck="false" autocomplete="off" ${editable ? "" : "readonly"} />
      </div>
      <div class="adv-tools-bar__actions">
        ${!editable
          ? `<span class="adv-editor__hint">Read-only</span>`
          : `<button type="button" class="btn btn--ghost btn--sm adv-tools__delete" data-delete title="Delete outline">${icon("trash", { size: 14 })}<span>Delete</span></button>`}
        ${manual ? `
          <button type="button" class="btn btn--ghost btn--sm" data-discard-all ${n === 0 ? "disabled" : ""}>Discard</button>
          <button type="button" class="btn btn--primary btn--sm" data-save-all ${ctx.canSave() ? "" : "disabled"} title="Save changes (Ctrl+S)">${icon("check", { size: 14 })}<span>${n > 0 ? `Save (${n})` : "Save"}</span></button>` : ""}
        <button type="button" class="icon-btn icon-btn--sm" data-close-tool aria-label="Close outline bar" title="Close (Esc)">${icon("close", { size: 14 })}</button>
      </div>
      <p class="cell-note is-error adv-tools-bar__error" data-stroke-error role="status" hidden></p>`;
    sync();
  }

  /** Validation, Save button state, and live stroke lookup after the strokes change. */
  function sync() {
    const target = ctx.target();
    if (!target || target.kind !== "outline") return;
    const stroke = strokeOf(ctx.draft());
    const problem = strokeProblem(stroke, ctx.keys());
    const err = /** @type {HTMLElement | null} */ (toolsBar.querySelector("[data-stroke-error]"));
    if (err) {
      const show = !problem.quiet && Boolean(problem.message);
      err.hidden = !show;
      err.textContent = show ? problem.message : "";
    }
    ctx.syncSaveButtons();
    writes();
  }

  /**
   * What the strokes write now, in every dictionary that has them (the top
   * one wins), and the duplicate tip for the dictionary they go in.
   * Rendered into the right-hand Translate Output pane (`ctx.writesHost()`).
   */
  function writes() {
    window.clearTimeout(tipTimer);
    const current = tipReq.next();
    const panel = ctx.writesHost();
    const host = /** @type {HTMLElement | null} */ (panel?.querySelector("[data-writes]") ?? null);
    const note = /** @type {HTMLElement | null} */ (panel?.querySelector("[data-stroke-note]") ?? null);
    const target = ctx.target();
    if (!host || !note || !target || target.kind !== "outline") return;
    const stroke = strokeOf(ctx.draft());
    const file = target.file;
    const same = target.outline;
    const problem = strokeProblem(stroke, ctx.keys());
    if (!stroke) {
      host.innerHTML = `<p class="adv-editor__hint">Type or stroke an outline above to see what it writes across your dictionaries.</p>`;
      showNote(note, "");
      return;
    }
    if (!inTauri || problem.message) {
      host.innerHTML = problem.message && !problem.quiet ? `<p class="adv-editor__hint">${esc(problem.message)}</p>` : "";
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
      host.innerHTML = `<span class="adv-field__label"><span class="steno">${esc(stroke)}</span> writes</span>${found.length
        ? `<ul class="adv-writes__list">${found.map((f, n) => `
            <li class="${n === 0 ? "is-winner" : "is-off"}"><span class="adv-writes__text">${esc(f.translation)}</span>
              <span class="search-source${dictionaries.isModule(f.dictionary) ? " is-module" : ""}">${esc(ctx.nameOf(f.dictionary))}</span>
              <span class="adv-writes__state">${n === 0 ? "wins" : "off"}</span></li>`).join("")}</ul>`
        : `<p class="adv-editor__hint">Nothing yet: this stroke is free.</p>`}`;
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
    stop: () => window.clearTimeout(tipTimer),
  };
}
