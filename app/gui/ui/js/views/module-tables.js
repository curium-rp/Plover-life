// @ts-check
// A built-in module's tables (search-engine.md §7.3): its settings (Emily's
// starter and ender, Abby's cancel stroke) and its tables (symbols, keys,
// modifier strokes, Jeff's phrase parts), edited in place. Each change is a
// table edit (an overlay commit keyed by the place in the tables), so it has
// Undo, Reset and Restore like any entry, and the rules write from the new
// tables at once.
//
// No locks (§6): a symbol or command in Emily's symbols is edited as text,
// and its row can move to other keys; a key there takes the Key Combo
// Recorder. Strokes take raw strokes from the machine while focused.

import * as dictionaries from "../core/dictionaries.js";
import { esc } from "../core/dom.js";
import { icon } from "../core/icons.js";
import { toastError as report } from "../core/toast.js";
import { parseShortcut, shortcutHtml } from "../core/keycaps.js";
import { recordShortcut } from "../core/recorders.js";
import { captureStrokes } from "../core/stroke-capture.js";

/** @typedef {import("../core/dictionaries.js").Tables} Tables */
/** @typedef {import("../core/dictionaries.js").TableSpec} TableSpec */
/** @typedef {(string | number)[]} Path */

/** The value at a path, or undefined. @param {any} root @param {Path} path */
const at = (root, path) => path.reduce((v, step) => (v == null ? undefined : v[step]), root);

/** Every text, flag or null under a value, with its path below it. @param {any} value @param {Path} [below] @returns {[Path, any][]} */
function leaves(value, below = []) {
  if (Array.isArray(value)) return value.flatMap((v, i) => leaves(v, [...below, i]));
  if (value && typeof value === "object") return Object.entries(value).flatMap(([k, v]) => leaves(v, [...below, k]));
  return [[below, value]];
}


/**
 * Draws the tables of `file` into `box`, and redraws after each change.
 * @param {HTMLElement} box
 * @param {{ theory: string, file: string, changed: () => void }} options
 * @returns {(() => void) & { reload: () => Promise<void> }} stops it; `reload` reads the tables again (after Undo or a change elsewhere)
 */
export function mountTables(box, { theory, file, changed }) {
  /** @type {Tables | null} */
  let data = null;
  let gone = false;
  /** Tables the user opened, kept open across redraws. */
  const open = new Set();
  const stopCapture = captureStrokes(box, "input[data-stroke]");

  async function load() {
    try {
      const fresh = await dictionaries.tables(theory, file);
      if (gone) return;
      data = fresh;
      draw();
    } catch (error) {
      if (!gone) box.innerHTML = `<p class="pane__meta">${esc(error)}</p>`;
    }
  }

  /** The commit in force for a path: its own, or a row's above it. @param {Path} path */
  function editOf(path) {
    if (!data) return null;
    for (let n = path.length; n > 0; n--) {
      const key = dictionaries.tableKey(path.slice(0, n));
      if (data.edits.includes(key)) return key;
    }
    return null;
  }

  /** "edited", "added" or "" for a place. @param {Path} path */
  function markOf(path) {
    if (!data) return "";
    const base = at(data.base, path);
    const now = at(data.now, path);
    if (base === undefined) return now === undefined ? "" : "added";
    return JSON.stringify(base) === JSON.stringify(now) ? "" : "changed";
  }

  /** @param {Path} path @param {string} mark */
  function markHtml(path, mark) {
    if (!mark) return "";
    const key = editOf(path);
    return `<span class="entry-mark entry-mark--${mark}">${mark === "changed" ? "edited" : "added"}</span>${key ? `<button type="button" class="icon-btn icon-btn--sm" data-reset-key="${esc(key)}" aria-label="Reset to the built-in value" title="Back to the built-in value">${icon("undo", { size: 13 })}</button>` : ""}`;
  }

  /**
   * One value in place: a text field, a keycaps button or a flag.
   * @param {Path} path @param {any} value @param {TableSpec} spec @param {string} label
   */
  function leaf(path, value, spec, label) {
    const p = esc(JSON.stringify(path));
    const named = label ? `<span class="mod-leaf__label">${esc(label)}</span>` : "";
    if (value === null || value === undefined) return `<span class="mod-leaf">${named}<span class="pane__meta">—</span></span>`;
    if (typeof value === "boolean") {
      return `<label class="mod-leaf">${named}<input type="checkbox" class="check" data-path="${p}" ${value ? "checked" : ""} /></label>`;
    }
    const text = String(value);
    if (spec.values === "symbol") {
      const shortcut = parseShortcut(text);
      if (shortcut) return `<span class="mod-leaf">${named}<button type="button" class="keycaps-btn" data-keys="${p}" data-text="${esc(text)}" aria-label="Keys, press to record others">${shortcutHtml(shortcut)}</button></span>`;
    }
    const steno = spec.values === "stroke" || spec.values === "letters";
    return `<span class="mod-leaf">${named}<input class="cell${steno ? " steno" : ""}" data-path="${p}" ${steno ? `data-stroke="${spec.values}"` : ""} value="${esc(text)}" spellcheck="false" aria-label="${esc(label || String(path.at(-1)))}" /></span>`;
  }

  /** A row's values, with its label and marks. @param {string} table @param {string | number} rowKey @param {any} value @param {TableSpec} spec */
  function row(table, rowKey, value, spec) {
    const path = [table, rowKey];
    const columns = spec.columns ?? [];
    const rowMark = markOf(path);
    // A row added (or moved here) has one mark; otherwise each value has its own.
    const cells = leaves(value).map(([below, v]) => {
      const label = below.length === 1 && typeof below[0] === "number" ? columns[below[0]] ?? "" : below.join(" · ");
      const full = [...path, ...below];
      return `<span class="mod-cell">${leaf(full, v, spec, label)}${rowMark === "added" ? "" : markHtml(full, markOf(full))}</span>`;
    }).join("");
    const name = typeof rowKey === "number"
      ? `<span class="mod-row__key pane__meta">${esc(spec.labels?.[rowKey] ?? String(rowKey + 1))}</span>`
      : spec.keys === "stroke" || spec.keys === "letters"
        ? `<input class="cell steno mod-row__key" data-rename="${esc(JSON.stringify(path))}" data-stroke="${spec.keys}" value="${esc(rowKey)}" spellcheck="false" aria-label="Keys for this row" title="The keys for this row: change them to move it" />`
        : `<span class="mod-row__key">${esc(rowKey || "(none)")}</span>`;
    return `<li class="mod-row">${name}<span class="mod-row__cells">${cells}</span>${rowMark === "added" ? markHtml(path, "added") : ""}</li>`;
  }

  /** Rows of the built-in tables taken out (moved to other keys). @param {string} table */
  function removed(table) {
    if (!data) return "";
    const base = data.base[table];
    if (!base || Array.isArray(base) || typeof base !== "object") return "";
    return Object.keys(base).filter((k) => !(k in (data?.now[table] ?? {}))).map((k) => {
      const key = dictionaries.tableKey([table, k]);
      return `<li class="mod-row is-removed"><span class="mod-row__key steno">${esc(k || "(none)")}</span><span class="mod-row__cells pane__meta">moved or removed</span>
        ${data?.edits.includes(key) ? `<button type="button" class="btn btn--ghost btn--sm" data-reset-key="${esc(key)}">Put back</button>` : ""}</li>`;
    }).join("");
  }

  function draw() {
    if (!data) return;
    const { editor, now, about } = data;
    const settings = Object.entries(editor.settings ?? {});
    const tablesHtml = Object.entries(editor.tables ?? {}).map(([name, spec]) => {
      const value = now[name];
      const n = Array.isArray(value) ? value.length : Object.keys(value ?? {}).length;
      const edited = data?.edits.filter((k) => k.startsWith(`@["${name}"`)).length ?? 0;
      return `<details class="mod-table" data-table="${esc(name)}" ${open.has(name) ? "open" : ""}>
        <summary><strong>${esc(spec.label ?? name)}</strong> <span class="pane__meta">${n} ${n === 1 ? "row" : "rows"}${edited ? ` · ${edited} edited` : ""}</span></summary>
        ${open.has(name) ? body(name, spec) : ""}
      </details>`;
    }).join("");
    box.innerHTML = `
      <div class="mod-tables">
        <p class="pane__meta mod-tables__about">${esc(about)}</p>
        ${settings.length ? `<section class="mod-settings" aria-label="Settings">${settings.map(([name, setting]) => `
          <label class="mod-setting"><span>${esc(setting.label)}</span>
            <span class="mod-cell"><input class="cell steno" data-path="${esc(JSON.stringify([name]))}" data-stroke="${esc(setting.values)}" value="${esc(now[name] ?? "")}" spellcheck="false" />${markHtml([name], markOf([name]))}</span>
          </label>`).join("")}</section>` : ""}
        ${tablesHtml}
      </div>`;
  }

  /** @param {string} name @param {TableSpec} spec */
  function body(name, spec) {
    const value = data?.now[name];
    const rows = Array.isArray(value)
      ? value.map((v, i) => row(name, i, v, spec)).join("")
      : Object.entries(value ?? {}).map(([k, v]) => row(name, k, v, spec)).join("");
    return `<ol class="mod-rows">${rows}${removed(name)}</ol>`;
  }

  /** @param {Parameters<typeof dictionaries.setTables>[2]} edits */
  async function save(edits) {
    try {
      await dictionaries.setTables(theory, file, edits);
      changed();
    } catch (error) {
      report(error);
    }
    await load();
  }

  /** Steno as the tables keep it: letters have no hyphen (`-FR` is `FR`). @param {HTMLInputElement} input */
  const steno = (input) => {
    const text = input.value.trim().toUpperCase().replace(/\s+/g, "/");
    return input.dataset.stroke === "letters" ? text.replace(/-/g, "") : text;
  };

  /** @param {HTMLInputElement} input */
  function commitField(input) {
    if (!data) return;
    if (input.dataset.rename) {
      const path = /** @type {Path} */ (JSON.parse(input.dataset.rename));
      const [table, from] = path;
      const to = steno(input);
      if (to === from) return;
      if (to in (data.now[table] ?? {})) {
        report(`${to} already has a row in this table.`);
        input.value = String(from);
        return;
      }
      save([{ path: [table, from], remove: true }, { path: [table, to], value: data.now[table][from] }]);
      return;
    }
    const path = /** @type {Path} */ (JSON.parse(input.dataset.path ?? "[]"));
    const value = input.type === "checkbox" ? input.checked : input.dataset.stroke ? steno(input) : input.value;
    if (JSON.stringify(value) === JSON.stringify(at(data.now, path))) return;
    save([{ path, value }]);
  }

  const onChange = (/** @type {Event} */ event) => {
    const input = /** @type {HTMLInputElement} */ (event.target);
    if (input.matches("[data-path], [data-rename]")) commitField(input);
  };
  const onKey = (/** @type {KeyboardEvent} */ event) => {
    const input = /** @type {HTMLInputElement} */ (event.target);
    if (event.key === "Enter" && input.matches("input.cell")) input.blur();
  };
  const onClick = async (/** @type {MouseEvent} */ event) => {
    const target = /** @type {HTMLElement} */ (event.target);
    const reset = /** @type {HTMLElement | null} */ (target.closest("[data-reset-key]"));
    if (reset) {
      try {
        await dictionaries.resetEntry(theory, file, reset.dataset.resetKey ?? "");
        changed();
      } catch (error) {
        report(error);
      }
      return void load();
    }
    const keys = /** @type {HTMLElement | null} */ (target.closest("[data-keys]"));
    if (keys) {
      // Emily's symbols add their own spacing and repeats: only the keys.
      const next = await recordShortcut(keys, keys.dataset.text ?? "", { bare: true });
      if (next !== null && next !== keys.dataset.text) save([{ path: JSON.parse(keys.dataset.keys ?? "[]"), value: next }]);
    }
  };
  const onToggle = (/** @type {Event} */ event) => {
    const details = /** @type {HTMLDetailsElement} */ (event.target);
    const name = details.dataset?.table;
    if (!name || !data) return;
    if (details.open) {
      open.add(name);
      if (!details.querySelector(".mod-rows")) details.insertAdjacentHTML("beforeend", body(name, data.editor.tables[name]));
    } else {
      open.delete(name);
    }
  };
  box.addEventListener("change", onChange);
  box.addEventListener("keydown", onKey);
  box.addEventListener("click", onClick);
  box.addEventListener("toggle", onToggle, true);
  load();
  return Object.assign(() => {
    gone = true;
    stopCapture();
    box.removeEventListener("change", onChange);
    box.removeEventListener("keydown", onKey);
    box.removeEventListener("click", onClick);
    box.removeEventListener("toggle", onToggle, true);
  }, { reload: load });
}
