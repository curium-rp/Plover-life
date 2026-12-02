// @ts-check
// Dictionaries: the theory's real priority stack on the left (top wins), the
// selected file's entries on the right. A change is saved when you leave the
// row and the next stroke uses it. Removals offer Undo instead of asking.
// A stroke another dictionary has gets a tip (!), never a block: which one
// it hides (lower) or which hides it (higher). A row's note (a tip, an
// error, its state) is a line of its own right under it, the width of the
// table, so the stroke cell keeps its size.
//
// Edits never write the file (search-engine.md §3): each is a commit. Rows show a
// line number and an "edited" or "added" mark with a Reset button; History
// (its own screen, history.js) lists the commits, with Revert, Restore and Export. A notice lists edits
// whose file entry changed since (an update).
// No edit locks (search-engine.md §6): any entry's stroke and text can
// change, since every edit is a commit History can undo. Add entry is always
// shown; Shortcut mode (the editor mode, in every editable dictionary) shows
// shortcuts as keycaps that take keys from the Key Combo Recorder, adds Add
// shortcut and Add command, and puts a stroke recorder on every row; with it
// off, the raw text is edited.
// Only the rows in view are drawn (search-engine.md §7.5), fetched from Rust
// a page at a time, so a 144,000-entry dictionary scrolls and jumps at once.
// New rows sit above the list until saved. Translations show exactly as
// written with each `{…}` highlighted, and quick-insert chips under the
// field. While a stroke field has the focus, strokes are written into it
// as raw steno. A built-in module also has a Tables view (module-tables.js):
// its settings and tables, edited as table edits.
// The stack pane is dictionary-stack.js, the entries pane dictionary-entries.js;
// this is the screen around them: the header, the update notice, the start.
// Params: `file` and `find` open a dictionary at an entry (from Search);
// `add` opens a new row, with `text` as its translation.

import * as store from "../core/state.js";
import * as dictionaries from "../core/dictionaries.js";
import { esc, el } from "../core/dom.js";
import { icon } from "../core/icons.js";
import { toastError as report } from "../core/toast.js";
import { splitView } from "../core/split.js";
import { setLeaveGuard } from "../core/unsaved.js";
import { mountStack } from "./dictionary-stack.js";
import { mountEntries } from "./dictionary-entries.js";

/**
 * @param {HTMLElement} root
 * @param {Record<string, string>} params
 */
export function mount(root, params) {
  let theory = store.get().theory;
  let gone = false;

  root.innerHTML = `
    <header class="view-head">
      <h1 tabindex="-1">Dictionaries <span class="view-head__sub"></span></h1>
      <div class="view-head__actions">
        <button type="button" class="btn" data-action="add" title="Add a dictionary to the stack" aria-label="Add dictionary" aria-haspopup="menu">${icon("folder", { size: 16 })}<span>Add…</span></button>
        <button type="button" class="btn btn--primary" data-action="new" title="Create an empty JSON dictionary" aria-label="New dictionary">${icon("filePlus", { size: 16 })}<span>New dictionary</span></button>
      </div>
    </header>`;

  const listPane = el(`
    <section class="pane">
      <div class="pane__head">
        <h2 class="eyebrow">Priority</h2>
        <span class="pane__hint">Top wins · drag ${icon("grip", { size: 12 })} to reorder</span>
      </div>
      <ul class="stack" aria-label="Dictionary priority, highest first"></ul>
      <div class="pane__foot">
        <button type="button" class="btn btn--ghost btn--sm" data-action="undo-order" disabled>${icon("undo", { size: 14 })}<span>Undo order</span></button>
        <span class="pane__meta" data-active-count></span>
      </div>
    </section>`);
  const detailPane = el(`<section class="pane pane--detail" aria-live="off"></section>`);
  const split = splitView({ id: "dictionaries", list: listPane, detail: detailPane, listLabel: "Dictionary stack", defaultWidth: 290, min: 220, max: 420 });
  const body = el(`<div class="view-body view-body--split"></div>`);
  body.append(split.root);
  root.append(body);

  const stack = mountStack(listPane, {
    theory,
    sub: /** @type {HTMLElement} */ (root.querySelector(".view-head__sub")),
    selected: () => entries.selected(),
    showFile: (file) => entries.showFile(file),
    commitAll: () => entries.guardUnsaved(),
    showDetail: () => split.showDetail(),
  });
  const entries = mountEntries(detailPane, {
    theory,
    params,
    items: () => stack.items(),
    commands: () => stack.data()?.commands ?? [],
    markSelected: () => stack.markSelected(),
    showDetail: () => split.showDetail(),
    showList: () => split.showList(),
  });

  // ---------- updates: the file changed under one of your edits ----------

  async function showUpdates() {
    const asked = theory;
    let found;
    try {
      found = await dictionaries.updates(asked);
    } catch {
      return;
    }
    root.querySelector(".dict-updates")?.remove();
    if (gone || asked !== theory || !found.rows.length) return;
    const shown = (/** @type {string | null} */ v) => (v === null ? "<em>none</em>" : `“${esc(v)}”`);
    const banner = el(`
      <div class="notice dict-updates" role="status">${icon("info", { size: 16 })}
        <div>
          <strong>${found.rows.length === 1 ? "A dictionary was updated under one of your edits" : `Dictionaries were updated under ${found.rows.length} of your edits`}</strong>
          <p>Your edit still wins. Use the update, or keep yours (asked again only after the next update).</p>
          <ul class="dict-updates__list">${found.rows.map((u, i) => `
            <li><code>${esc(u.key)}</code> in ${esc(u.file)}: the file had ${shown(u.baseBefore)}, now ${shown(u.baseNow)}; yours is ${shown(u.mine)}
              <button type="button" class="btn btn--sm" data-update="${i}" data-use="file">Use update</button>
              <button type="button" class="btn btn--ghost btn--sm" data-update="${i}" data-use="mine">Keep mine</button></li>`).join("")}</ul>
        </div>
      </div>`);
    banner.addEventListener("click", async (event) => {
      const button = /** @type {HTMLElement | null} */ (/** @type {HTMLElement} */ (event.target).closest("[data-update]"));
      if (!button) return;
      const u = found.rows[Number(button.dataset.update)];
      try {
        if (button.dataset.use === "file") await dictionaries.resetEntry(asked, u.file, u.key);
        else await dictionaries.keepMine(asked, u.file, u.key);
        if (u.file === entries.selected()) {
          entries.stale();
        }
        showUpdates();
      } catch (error) {
        report(error);
      }
    });
    body.before(banner);
  }

  root.querySelector(".view-head")?.addEventListener("click", (event) => {
    const button = /** @type {HTMLElement | null} */ (/** @type {HTMLElement} */ (event.target).closest("[data-action]"));
    if (button?.dataset.action === "add") stack.openAddMenu(button);
    if (button?.dataset.action === "new") stack.changeFiles((t) => dictionaries.create(t), true);
  });

  // ---------- start ----------

  async function open() {
    stack.reset();
    entries.clear();
    const seenRevision = revision;
    await stack.queue(); // a list read before a save lands would be stale
    await stack.refresh();
    if (gone || !stack.data()) return;
    // Your own dictionary is on top: the first one that can be edited.
    const first = stack.items().find((d) => d.editable && d.enabled) ?? stack.items()[0];
    entries.showFile(first?.file ?? null);
    if (revision !== seenRevision) stack.refresh();
  }

  let revision = store.get().engineInfo.revision;
  open().then(async () => {
    if (gone) return;
    showUpdates();
    await entries.openAt(params);
    if (params.pick) stack.addPicked();
  });

  setLeaveGuard({
    hasUnsaved: () => !store.get().settings.logging.editorAutoSave && entries.hasUnsaved(),
    description: () => entries.unsavedDescription(),
    save: () => entries.commitAll(),
    discard: () => entries.discardAll(),
  });

  const unsubscribe = store.subscribe(() => {
    const s = store.get();
    entries.syncAutoSave();
    if (s.theory !== theory) {
      // Each row remembers its theory, so edits land where they were typed when auto-save is on.
      if (s.settings.logging.editorAutoSave) entries.commitDirty();
      theory = s.theory;
      stack.setTheory(theory);
      entries.setTheory(theory);
      revision = s.engineInfo.revision;
      // The update banner was the other theory's.
      root.querySelector(".dict-updates")?.remove();
      open().then(() => { if (!gone) showUpdates(); });
    } else if (s.engineInfo.revision !== revision) {
      revision = s.engineInfo.revision;
      if (stack.data()) stack.refresh(); // while opening, open() looks again itself
    }
  });

  // A console edit doesn't show in the open entries through the revision
  // alone, which the screen's own edits bump too.
  const onRemote = (/** @type {Event} */ event) => {
    if (!stack.data() || /** @type {CustomEvent} */ (event).detail !== theory) return;
    stack.refresh();
    // Rows with unsaved typing stay; saving one still checks what is in the file.
    if (entries.selected() && entries.hasList() && !entries.hasUnsaved()) entries.stale();
    showUpdates();
  };
  const onFocus = () => {
    if (stack.data()) stack.refresh();
  };
  window.addEventListener("steno-dictionaries-remote", onRemote);
  window.addEventListener("focus", onFocus);

  return () => {
    setLeaveGuard(null);
    window.removeEventListener("steno-dictionaries-remote", onRemote);
    window.removeEventListener("focus", onFocus);
    entries.stop();
    stack.stop();
    dictionaries.clearCache();
    gone = true;
    unsubscribe();
  };
}
