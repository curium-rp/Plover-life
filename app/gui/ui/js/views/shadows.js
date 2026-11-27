// @ts-check
// Hidden outlines: the shadow report, off the rail (the Dictionaries
// screen's foot opens it). One scan of the stack in priority order lists
// every entry a higher dictionary hides with the same outline (Rust
// `engine_shadows`, `Translator::shadow_report`). Overlaps are how a stack
// is meant to work (the higher entry wins), so nothing here is an error:
// it only says what each dictionary hides below it.
//
//   user.json hides 12 in lapwing-base.json · 3 repeat it        ▾
//   KPWH      it  →  can                                   ✎  ⧉
//
// One block per pair (the winner's place first), closed until opened; its
// rows look like Search's. A repeat writes what the winner writes, so it
// changes nothing: repeats are counted, and listed only on request. Edit
// opens the hidden word in the Advanced editor; the file opens Dictionaries
// at the outline. The scan runs when the page opens and when the
// dictionaries change, never in the background otherwise, and one at a time
// (it holds up strokes while it reads). The filter and Copy see every row
// Rust sends (LIMIT a pair); an open block draws DRAW of them until Show all.

import * as store from "../core/state.js";
import { invoke, inTauri } from "../core/tauri.js";
import { isModule, previewStack } from "../core/dictionaries.js";
import { entryText } from "../core/translation.js";
import { esc } from "../core/dom.js";
import { icon } from "../core/icons.js";
import { copyText } from "../core/toast.js";
import { navigate } from "../core/actions.js";
import { dictionariesLoading, LOADING_MESSAGE, onDictionariesChange } from "../core/engine.js";

/**
 * @typedef {{ outline: string, text: string, kind?: string, label?: string, byText: string, byKind?: string, byLabel?: string, repeat: boolean }} ShadowRow
 * @typedef {{ by: string, byFile: string, dictionary: string, file: string, hidden: number, repeats: number, more: number, rows: ShadowRow[] }} Pair
 * @typedef {{ theory: string, hidden: number, repeats: number, skipped: string[], pairs: Pair[] }} Report
 */

/** Rows asked for per pair (Rust's most): what the filter and Copy see. */
const LIMIT = 5000;
/** Rows an open block draws until Show all. */
const DRAW = 200;
/** Plover's mark for an entry a higher dictionary deletes. */
const DELETED = /^\{plover:deleted\}$/i;

/** Kept between visits: the pairs left open, and whether repeats show. */
const opened = new Set();
let showRepeats = false;

/**
 * @param {HTMLElement} root
 * @returns {() => void}
 */
export function mount(root) {
  /** @type {Report | null} */
  let report = null;
  let filter = "";
  let gone = false;
  /** A scan is on (they go one at a time); another was asked for meanwhile. */
  let running = false;
  let again = false;
  /** Open blocks that draw every row, not DRAW. */
  const full = new Set();

  root.innerHTML = `
    <header class="view-head">
      <h1 tabindex="-1">Hidden outlines <span class="view-head__sub"></span></h1>
    </header>
    <div class="view-body view-body--flush search-view shadow-view">
      <div class="toolbar">
        <button type="button" class="btn btn--ghost" data-back title="Back to Dictionaries">${icon("back", { size: 15 })}<span>Dictionaries</span></button>
        <div class="search-field">
          ${icon("search", { size: 15 })}
          <input type="search" class="input" data-filter placeholder="Filter by outline or text" aria-label="Filter hidden outlines"
            spellcheck="false" autocomplete="off" />
        </div>
        <button type="button" class="btn" data-repeats aria-pressed="${showRepeats}" title="Repeats write what the winner writes: they change nothing">${icon("swap", { size: 15 })}<span>Repeats</span></button>
        <button type="button" class="btn" data-copy disabled title="Copy every row the filter keeps, open or closed: outline, hidden text, its file, the winning text, its file">${icon("copy", { size: 15 })}<span>Copy</span></button>
        <button type="button" class="btn" data-scan title="Check the stack again">${icon("refresh", { size: 15 })}<span>Check again</span></button>
      </div>
      <div class="search-summary" aria-live="polite"></div>
      <div class="search-scroll"><ol class="search-results shadow-results" aria-label="Hidden outlines"></ol><div class="entries-empty" hidden></div></div>
    </div>`;
  const sub = /** @type {HTMLElement} */ (root.querySelector(".view-head__sub"));
  const summary = /** @type {HTMLElement} */ (root.querySelector(".search-summary"));
  const list = /** @type {HTMLOListElement} */ (root.querySelector(".shadow-results"));
  const empty = /** @type {HTMLElement} */ (root.querySelector(".entries-empty"));
  const copyButton = /** @type {HTMLButtonElement} */ (root.querySelector("[data-copy]"));
  const repeatsButton = /** @type {HTMLButtonElement} */ (root.querySelector("[data-repeats]"));
  const scanButton = /** @type {HTMLButtonElement} */ (root.querySelector("[data-scan]"));
  const filterField = /** @type {HTMLInputElement} */ (root.querySelector("[data-filter]"));

  /** @param {Pair} p */
  const keyOf = (p) => `${p.byFile}>${p.file}`;

  /** The blocks shown now (the head's `data-pair` is a place in this list). */
  const visible = () => (report?.pairs ?? []).filter((p) => (p.hidden || showRepeats) && (!filter.trim() || rowsOf(p).length));

  // One at a time: each scan holds up strokes while it reads, so a click or
  // an edit during one asks for one more after it, not one more alongside.
  async function scan() {
    if (running) {
      again = true;
      return;
    }
    sub.textContent = `· ${store.activeTheory().name}`;
    if (dictionariesLoading()) return message(LOADING_MESSAGE);
    if (!report) message("Checking every entry against the dictionaries above it…");
    running = true;
    again = false;
    scanButton.disabled = true;
    try {
      const found = inTauri ? /** @type {Report} */ (JSON.parse(String(await invoke("engine_shadows", { limit: LIMIT })))) : previewReport();
      if (gone) return;
      report = found;
      draw();
    } catch (error) {
      if (gone) return;
      report = null;
      message(String(error), true);
    } finally {
      running = false;
      scanButton.disabled = false;
      if (again && !gone) void scan();
    }
  }

  /** @param {string} text @param {boolean} [isError] */
  function message(text, isError = false) {
    list.replaceChildren();
    summary.textContent = "";
    copyButton.disabled = true;
    empty.hidden = false;
    empty.classList.toggle("is-error", isError);
    empty.innerHTML = `<p>${esc(text)}</p>`;
  }

  /** The rows a pair lists now: repeats only on request, then the filter. @param {Pair} p */
  function rowsOf(p) {
    const q = filter.trim().toLowerCase();
    return p.rows.filter((r) => (showRepeats || !r.repeat)
      && (!q || r.outline.toLowerCase().includes(q) || r.text.toLowerCase().includes(q) || r.byText.toLowerCase().includes(q)));
  }

  function draw() {
    if (!report) return;
    const { hidden, repeats, skipped, pairs } = report;
    const files = new Set(pairs.filter((p) => p.hidden).map((p) => p.file)).size;
    summary.textContent = [
      hidden ? `${hidden.toLocaleString()} ${hidden === 1 ? "outline" : "outlines"} hidden in ${files} ${files === 1 ? "dictionary" : "dictionaries"}` : "Nothing hidden",
      repeats ? `${repeats.toLocaleString()} ${repeats === 1 ? "repeats" : "repeat"} what is above ${repeats === 1 ? "it" : "them"}` : "",
      skipped.length ? `not checked: ${skipped.join(", ")} (a modal dictionary has no table)` : "",
    ].filter(Boolean).join(" · ");
    const shown = visible();
    empty.hidden = shown.length > 0;
    empty.classList.remove("is-error");
    empty.innerHTML = filter.trim()
      ? `<p>Nothing listed matches “${esc(filter.trim())}”.</p>`
      : `<span class="empty__icon">${icon("book", { size: 28 })}</span>
         <p><strong>No outline is hidden</strong></p>
         <p>No dictionary has an outline of one below it${repeats && !showRepeats ? ", apart from repeats (Repeats lists them)" : ""}.</p>`;
    // A filter opens every block that has a match.
    list.innerHTML = shown.map((p, i) => pairBlock(p, i, Boolean(filter.trim()) || opened.has(keyOf(p)))).join("");
    copyButton.disabled = !shown.some((p) => rowsOf(p).length);
  }

  /** @param {Pair} p @param {number} index @param {boolean} open */
  function pairBlock(p, index, open) {
    const rows = rowsOf(p);
    const head = `
      <li class="shadow-pair">
        <button type="button" class="shadow-pair__head" data-pair="${index}" aria-expanded="${open}">
          ${icon(open ? "chevronDown" : "chevronRight", { size: 14 })}
          <span class="search-source${isModule(p.by) ? " is-module" : ""}">${esc(p.by)}</span>
          <span class="shadow-pair__verb">hides ${p.hidden.toLocaleString()} in</span>
          <span class="search-source${isModule(p.dictionary) ? " is-module" : ""}">${esc(p.dictionary)}</span>
          ${p.repeats ? `<span class="shadow-pair__meta">· ${p.repeats.toLocaleString()} ${p.repeats === 1 ? "repeats" : "repeat"} it</span>` : ""}
        </button>
      </li>`;
    if (!open) return head;
    const drawn = full.has(keyOf(p)) ? rows : rows.slice(0, DRAW);
    const rest = rows.length - drawn.length;
    const all = rest ? `<li class="shadow-more"><button type="button" class="btn btn--ghost btn--sm" data-all="${index}">Show all ${rows.length.toLocaleString()}</button></li>` : "";
    // Rust sends the ones that differ first, then repeats, LIMIT a pair.
    const sentDiffer = p.rows.filter((r) => !r.repeat).length;
    const unsent = showRepeats ? p.more : Math.max(0, p.hidden - sentDiffer);
    const cut = unsent && !filter.trim() ? `<li class="shadow-more">${unsent.toLocaleString()} more not listed: a pair lists its first ${LIMIT.toLocaleString()}.</li>` : "";
    return head + drawn.map((r) => row(p, r)).join("") + all + cut;
  }

  /**
   * Entry text as Search shows it (a shortcut as keycaps, `{#}` is "No key",
   * a command by what it does, a number by its digits); a deleted mark and nothing at all in words.
   * @param {string} text @param {string} [kind] @param {string} [label] Rust's `describe`
   */
  function textHtml(text, kind = "", label = "") {
    const t = text.trim();
    if (DELETED.test(t)) return `<em class="shadow-row__note">deleted</em>`;
    if (!t) return `<em class="shadow-row__note">nothing</em>`;
    // A number (`{^ ^}{&10}`): what it types, then as written, as a command is.
    if (kind === "fingerspelling" && label && t !== `{&${label}}`) return `${esc(label)} <code class="search-row__raw">${esc(t)}</code>`;
    return entryText({ translation: t, kind, text: label.trim() || t });
  }

  /** One hidden entry, as a Search row: the outline, what it would write and what wins, Edit. @param {Pair} p @param {ShadowRow} r */
  function row(p, r) {
    return `
      <li class="search-row shadow-row${r.repeat ? " is-repeat" : ""}">
        <ul class="search-row__outlines"><li><span class="chip steno search-outline">${esc(r.outline)}</span></li></ul>
        <div class="search-row__text">
          <span class="shadow-row__hidden" title="${esc(p.dictionary)} has it: hidden">${textHtml(r.text, r.kind, r.label)}</span>
          <span class="shadow-row__arrow" aria-label="hidden by">→</span>
          <span class="shadow-row__wins" title="${DELETED.test(r.byText.trim()) ? `${esc(p.by)} deletes it: the outline writes nothing` : `${esc(p.by)} wins`}">${textHtml(r.byText, r.byKind, r.byLabel)}</span>
        </div>
        <span class="search-row__acts">
          ${r.text.trim() ? `<button type="button" class="icon-btn icon-btn--sm search-row__copy" data-word="${esc(r.text)}"
            aria-label="Edit ${esc(r.text)} in the Advanced editor" title="Edit “${esc(r.text)}” in the Advanced editor">${icon("edit", { size: 14 })}</button>` : ""}
          <button type="button" class="icon-btn icon-btn--sm search-row__copy" data-open="${esc(p.file)}" data-outline="${esc(r.outline)}"
            aria-label="Open ${esc(r.outline)} in ${esc(p.dictionary)}" title="Open ${esc(r.outline)} in ${esc(p.dictionary)}">${icon("book", { size: 14 })}</button>
        </span>
      </li>`;
  }

  root.addEventListener("click", (event) => {
    const target = /** @type {HTMLElement} */ (event.target);
    /** @param {string} s */
    const hit = (s) => /** @type {HTMLElement | null} */ (target.closest(s));
    if (hit("[data-back]")) return navigate("dictionaries", {});
    if (hit("[data-scan]")) return void scan();
    const pair = hit("[data-pair]");
    if (pair && report) {
      const p = visible()[Number(pair.dataset.pair)];
      if (!p) return;
      if (!opened.delete(keyOf(p))) opened.add(keyOf(p));
      draw();
      /** @type {HTMLElement | null} */ (list.querySelector(`[data-pair="${pair.dataset.pair}"]`))?.focus();
      return;
    }
    const all = hit("[data-all]");
    if (all && report) {
      const p = visible()[Number(all.dataset.all)];
      if (!p) return;
      full.add(keyOf(p));
      draw();
      /** @type {HTMLElement | null} */ (list.querySelector(`[data-pair="${all.dataset.all}"]`))?.focus();
      return;
    }
    if (hit("[data-repeats]")) {
      showRepeats = !showRepeats;
      repeatsButton.setAttribute("aria-pressed", String(showRepeats));
      return draw();
    }
    const word = hit("[data-word]");
    if (word) return navigate("words", { text: word.dataset.word ?? "" });
    const open = hit("[data-open]");
    if (open) return navigate("dictionaries", { file: open.dataset.open ?? "", find: open.dataset.outline ?? "" });
    if (hit("[data-copy]") && report) {
      const lines = report.pairs.flatMap((p) => rowsOf(p).map((r) => [r.outline, r.text.trim(), p.dictionary, r.byText.trim(), p.by].join("\t")));
      if (!lines.length) return;
      copyText(`${lines.join("\n")}\n`, `Copied ${lines.length} ${lines.length === 1 ? "line" : "lines"}`);
    }
  });
  filterField.addEventListener("input", () => {
    filter = filterField.value;
    draw();
  });

  // Again when the dictionaries change (an edit, the order) or the theory does.
  const unsubscribe = onDictionariesChange(scan);

  scan();
  return () => {
    gone = true;
    unsubscribe();
  };
}

/**
 * Browser preview only: the same report over the placeholder dictionaries,
 * so the page can be tried without the app.
 * @returns {Report}
 */
function previewReport() {
  const stack = previewStack(store.get().theory).filter((d) => d.enabled);
  /** @type {Map<string, Pair>} */
  const pairs = new Map();
  stack.forEach((d, place) => {
    for (const [outline, text] of d.entries) {
      const by = stack.slice(0, place).find((h) => h.entries.some(([k]) => k === outline));
      if (!by) continue;
      const byText = by.entries.find(([k]) => k === outline)?.[1] ?? "";
      const key = `${by.file}>${d.file}`;
      const p = pairs.get(key) ?? { by: by.file, byFile: by.file, dictionary: d.file, file: d.file, hidden: 0, repeats: 0, more: 0, rows: [] };
      const repeat = byText.trim() === text.trim();
      if (repeat) p.repeats++;
      else p.hidden++;
      p.rows.push({ outline, text, byText, repeat });
      pairs.set(key, p);
    }
  });
  const all = [...pairs.values()];
  return { theory: store.get().theory, hidden: all.reduce((n, p) => n + p.hidden, 0), repeats: all.reduce((n, p) => n + p.repeats, 0), skipped: [], pairs: all };
}
