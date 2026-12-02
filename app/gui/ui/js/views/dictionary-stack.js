// @ts-check
// The Dictionaries screen's stack pane (views/dictionaries.js): the theory's
// real priority stack, top wins. Reorder by drag or Alt+arrows (Undo order),
// turn dictionaries on and off, rename, duplicate, remove (Undo in the
// toast), and add dictionaries. A change is drawn at once and saved behind,
// one save after another. The entries pane (dictionary-entries.js) owns
// which dictionary is shown; this asks it through `ctx`.

import * as store from "../core/state.js";
import * as dictionaries from "../core/dictionaries.js";
import { esc, el, isMac, keysLabel, REVEAL_LABEL } from "../core/dom.js";
import { icon } from "../core/icons.js";
import { openMenu } from "../core/popover.js";
import { toast, toastError as report } from "../core/toast.js";
import { latest } from "../core/latest.js";

/** @typedef {import("../core/dictionaries.js").Item} Item */
/** @typedef {import("../core/dictionaries.js").Stack} Stack */

const KIND_LABEL = { json: "JSON", py: "PY", modal: "MOD" };

/**
 * @param {HTMLElement} listPane the pane, with its `.stack` list
 * @param {{ theory: string, sub: HTMLElement, selected: () => string | null, showFile: (file: string | null) => void,
 *   commitAll: () => Promise<boolean>, showDetail: () => void }} ctx
 */
export function mountStack(listPane, ctx) {
  let theory = ctx.theory;
  /** @type {Stack | null} */
  let data = null;
  const items = () => data?.items ?? [];
  /** Previous orders for "Undo order", newest last. Per visit, per theory. */
  /** @type {string[][]} */
  let orderHistory = [];
  let gone = false;
  let dragging = false;
  let renaming = false;
  /** The newest request wins; older answers are not drawn. */
  const lists = latest();
  /** Stack saves run one after another, in the order they were made. */
  let stackQueue = Promise.resolve();
  let stackPending = 0;
  const list = /** @type {HTMLUListElement} */ (listPane.querySelector(".stack"));

  // ---------- stack ----------

  async function refresh() {
    const current = lists.next();
    const asked = theory;
    try {
      const fresh = await dictionaries.list(asked);
      if (gone || !current() || asked !== theory || stackPending) return;
      if (
        data &&
        JSON.stringify(fresh.items) === JSON.stringify(data.items) &&
        JSON.stringify(fresh.available) === JSON.stringify(data.available) &&
        fresh.custom === data.custom
      ) {
        data = fresh;
        return;
      }
      data = fresh;
      renderList();
    } catch (error) {
      if (!gone && current()) report(error);
    }
  }

  /**
   * Draws the change now, saves it behind.
   * @param {(next: Item[]) => void} change
   */
  function changeStack(change) {
    if (!data) return;
    const next = data.items.map((d) => ({ ...d }));
    change(next);
    const from = data.items;
    data = { ...data, items: next };
    renderList();
    saveStack(theory, next, from);
  }

  /**
   * @param {string} forTheory
   * @param {{ file: string, enabled: boolean }[]} next
   * @param {{ file: string, enabled: boolean }[]} from what it was before this change
   */
  function saveStack(forTheory, next, from) {
    stackPending++;
    stackQueue = stackQueue.then(async () => {
      /** @type {Stack | null} */
      let saved = null;
      try {
        saved = await dictionaries.setStack(forTheory, next, from);
      } catch (error) {
        report(error);
      }
      stackPending--;
      if (gone || stackPending || forTheory !== theory) return;
      if (!saved) return void refresh();
      lists.drop();
      data = saved;
      // The dictionary shown left the stack: the top one instead.
      const lost = ctx.selected() !== null && !items().some((d) => d.file === ctx.selected());
      renderList();
      if (lost || !ctx.selected()) {
        if (items().length) ctx.showFile(items()[0].file);
        else if (lost) ctx.showFile(null);
      }
    });
  }

  /** @param {string[]} order */
  const applyOrder = (order) => changeStack((next) => {
    next.sort((a, b) => order.indexOf(a.file) - order.indexOf(b.file));
  });

  /** @param {string[]} next */
  const commitOrder = (next) => {
    const before = items().map((d) => d.file);
    if (before.join("\n") === next.join("\n")) return;
    orderHistory.push(before);
    applyOrder(next);
  };

  /** @param {string} file @param {number} delta */
  const move = (file, delta) => {
    const order = items().map((d) => d.file);
    const i = order.indexOf(file);
    const j = i + delta;
    if (i < 0 || j < 0 || j >= order.length) return;
    order.splice(j, 0, ...order.splice(i, 1));
    commitOrder(order);
    focusRow(file);
  };

  /** @param {string} file */
  async function remove(file) {
    if (file === ctx.selected() && !(await ctx.commitAll())) return;
    const at = items().findIndex((d) => d.file === file);
    if (at < 0) return;
    const forTheory = theory;
    const removed = items()[at];
    changeStack((next) => { next.splice(at, 1); });
    if (ctx.selected() === file) ctx.showFile(items()[Math.min(at, items().length - 1)]?.file ?? null);
    toast(`Removed ${removed.name} from the stack. The file is untouched.`, {
      action: { label: "Undo", run: () => putBack(forTheory, removed, at) },
    });
  }

  /** @param {string} forTheory @param {Item} item @param {number} at */
  async function putBack(forTheory, item, at) {
    if (!gone && forTheory === theory) {
      changeStack((next) => { next.splice(at, 0, item); });
      return ctx.showFile(item.file);
    }
    // The screen moved on, so work from what is saved.
    try {
      const now = await dictionaries.list(forTheory);
      await dictionaries.setStack(forTheory, [...now.items.slice(0, at), item, ...now.items.slice(at)], now.items);
    } catch (error) {
      report(error);
    }
  }

  /**
   * Create, duplicate, rename, or add a picked file.
   * @param {(forTheory: string) => Promise<import("../core/dictionaries.js").Changed | null>} run
   * @param {boolean} [renameAfter]
   */
  async function changeFiles(run, renameAfter = false) {
    if (!(await ctx.commitAll())) return;
    await stackQueue;
    const forTheory = theory;
    try {
      const result = await run(forTheory);
      if (!result || gone || forTheory !== theory) return;
      lists.drop();
      data = result.list;
      renderList();
      ctx.showFile(result.file);
      if (renameAfter) startRename(result.file);
      else focusRow(result.file);
    } catch (error) {
      report(error);
      if (!gone) renderList();
    }
  }

  // ---------- list ----------

  function renderList() {
    if (dragging || renaming || !data) return;
    const focused = /** @type {HTMLElement} */ (document.activeElement);
    const focusFile = list.contains(focused) ? /** @type {HTMLElement | null} */ (focused.closest(".stack-row"))?.dataset.id : undefined;
    const focusPart = ["[data-toggle]", "[data-more]"].find((s) => focused?.matches?.(s)) ?? "[data-select]";
    const dicts = items();
    ctx.sub.textContent = `· ${store.activeTheory().name}`;
    list.innerHTML = dicts.length ? dicts.map((d, i) => `
      <li class="stack-row${d.file === ctx.selected() ? " is-selected" : ""}${d.enabled ? "" : " is-disabled"}" data-id="${esc(d.file)}">
        <span class="stack-row__grip" data-grip title="Drag to reorder" aria-hidden="true">${icon("grip", { size: 14 })}</span>
        <input type="checkbox" class="check" ${d.enabled ? "checked" : ""} aria-label="Use ${esc(d.name)}" data-toggle />
        <button type="button" class="stack-row__name" data-select aria-current="${d.file === ctx.selected()}" title="${esc(d.path)}"
          aria-keyshortcuts="Alt+ArrowUp Alt+ArrowDown" aria-describedby="stack-pos-${i}">
          <span class="truncate">${esc(d.name)}</span>
        </button>
        <span id="stack-pos-${i}" class="sr-only">Priority ${i + 1} of ${dicts.length}${d.editable ? "" : ", read-only"}${d.error ? `, ${esc(d.error)}` : ""}</span>
        ${d.error ? `<span class="stack-row__problem" title="${esc(d.error)}">${icon("info", { size: 13 })}</span>`
          : d.editable ? "" : `<span class="stack-row__lock" title="Read-only">${icon("lock", { size: 13 })}</span>`}
        <span class="badge badge--${esc(d.kind)}">${esc(KIND_LABEL[d.kind] ?? "")}</span>
        <button type="button" class="icon-btn icon-btn--sm stack-row__more" data-more aria-label="More actions for ${esc(d.name)}" aria-haspopup="menu" aria-expanded="false">${icon("more", { size: 15 })}</button>
      </li>`).join("")
      : `<li class="empty"><p><strong>No dictionaries</strong></p><p>Add a file or create a new dictionary to start translating.</p></li>`;
    /** @type {HTMLElement} */ (listPane.querySelector("[data-active-count]")).textContent = `${dicts.filter((d) => d.enabled).length} of ${dicts.length} on`;
    /** @type {HTMLButtonElement} */ (listPane.querySelector("[data-action='undo-order']")).disabled = orderHistory.length === 0;
    if (focusFile) {
      /** @type {HTMLElement | null} */ (list.querySelector(`[data-id="${CSS.escape(focusFile)}"] ${focusPart}`))?.focus();
    }
  }

  /** @param {string} file */
  function focusRow(file) {
    /** @type {HTMLElement | null} */ (list.querySelector(`[data-id="${CSS.escape(file)}"] [data-select]`))?.focus();
  }

  function markSelected() {
    for (const row of list.querySelectorAll(".stack-row")) {
      const on = /** @type {HTMLElement} */ (row).dataset.id === ctx.selected();
      row.classList.toggle("is-selected", on);
      row.querySelector("[data-select]")?.setAttribute("aria-current", String(on));
    }
  }

  /** @param {string} file */
  async function select(file) {
    if (file !== ctx.selected()) {
      if (!(await ctx.commitAll())) return;
      ctx.showFile(file);
    }
    ctx.showDetail();
  }

  /** @param {string} file */
  function startRename(file) {
    const row = list.querySelector(`[data-id="${CSS.escape(file)}"]`);
    const nameBtn = row?.querySelector("[data-select]");
    const dict = items().find((d) => d.file === file);
    if (!row || !nameBtn || !dict) return;
    const input = /** @type {HTMLInputElement} */ (el(`<input class="input input--sm stack-row__rename" value="${esc(dict.name)}" aria-label="Dictionary file name" spellcheck="false" />`));
    nameBtn.replaceWith(input);
    renaming = true;
    input.focus();
    input.setSelectionRange(0, dict.name.lastIndexOf(".") > 0 ? dict.name.lastIndexOf(".") : dict.name.length);
    const forTheory = theory;
    let done = false;
    const finish = (/** @type {boolean} */ commit) => {
      if (done) return;
      done = true;
      renaming = false;
      const name = input.value.trim();
      if (commit && name && name !== dict.name && forTheory === theory) {
        changeFiles((t) => dictionaries.rename(t, file, name));
      } else if (!gone) {
        renderList();
        focusRow(file);
      }
    };
    input.addEventListener("keydown", (e) => {
      if (e.key === "Enter") finish(true);
      if (e.key === "Escape") { e.stopPropagation(); finish(false); }
    });
    input.addEventListener("blur", () => finish(true));
  }

  listPane.addEventListener("click", (event) => {
    const target = /** @type {HTMLElement} */ (event.target);
    if (target.closest("[data-action='undo-order']")) {
      const previous = orderHistory.pop();
      if (previous) applyOrder(previous);
      return;
    }
    const file = /** @type {HTMLElement | null} */ (target.closest(".stack-row"))?.dataset.id;
    if (!file) return;
    if (target.closest("[data-select]")) select(file);
    else if (target.closest("[data-more]")) openRowMenu(/** @type {HTMLElement} */ (target.closest("[data-more]")), file);
    else if (!target.closest("input, button, [data-grip]")) select(file);
  });

  listPane.addEventListener("change", (event) => {
    const box = /** @type {HTMLInputElement} */ (event.target);
    const file = /** @type {HTMLElement | null} */ (box.closest(".stack-row"))?.dataset.id;
    if (!box.matches("[data-toggle]") || !file) return;
    changeStack((next) => {
      const d = next.find((x) => x.file === file);
      if (d) d.enabled = box.checked;
    });
  });

  listPane.addEventListener("keydown", (event) => {
    const target = /** @type {HTMLElement} */ (event.target);
    const file = /** @type {HTMLElement | null} */ (target.closest(".stack-row"))?.dataset.id;
    if (!file || !target.matches("[data-select]")) return;
    if (event.altKey && (event.key === "ArrowUp" || event.key === "ArrowDown")) {
      event.preventDefault();
      move(file, event.key === "ArrowUp" ? -1 : 1);
    } else if (event.key === "ArrowUp" || event.key === "ArrowDown") {
      event.preventDefault();
      const rows = [...list.querySelectorAll("[data-select]")];
      const i = rows.indexOf(target);
      /** @type {HTMLElement | undefined} */ (rows[i + (event.key === "ArrowUp" ? -1 : 1)])?.focus();
    } else if (event.key === "F2") {
      event.preventDefault();
      if (items().find((d) => d.file === file)?.own) startRename(file);
    } else if (event.key === "Delete" || (isMac && event.key === "Backspace")) {
      // A Mac's delete key is Backspace.
      event.preventDefault();
      remove(file);
    }
  });

  /** @param {HTMLElement} anchor @param {string} file */
  function openRowMenu(anchor, file) {
    const dicts = items();
    const i = dicts.findIndex((d) => d.file === file);
    const d = dicts[i];
    if (!d) return;
    openMenu(anchor, [
      { label: "Move up", icon: "chevronUp", hint: keysLabel("Alt+↑"), disabled: i === 0, run: () => move(file, -1) },
      { label: "Move down", icon: "chevronDown", hint: keysLabel("Alt+↓"), disabled: i === dicts.length - 1, run: () => move(file, 1) },
      "separator",
      ...(d.own ? [{ label: "Rename", icon: "edit", hint: "F2", run: () => startRename(file) }] : []),
      ...(d.kind === "py" ? [] : [
        { label: "Duplicate", icon: "copy", run: () => { changeFiles((t) => dictionaries.duplicate(t, file)); } },
        { label: REVEAL_LABEL, icon: "folder", run: () => { dictionaries.reveal(theory, file).catch(report); } },
        /** @type {const} */ ("separator"),
      ]),
      { label: "Remove from stack", icon: "trash", hint: keysLabel("Del"), danger: true, run: () => { remove(file); } },
    ], { placement: "bottom-end", label: `Actions for ${d.name}` });
  }

  // Drag to reorder with live preview. Pointer events (not HTML5 drag) so the
  // row follows the cursor and the others slide out of the way.
  list.addEventListener("pointerdown", (event) => {
    const grip = /** @type {HTMLElement} */ (event.target).closest("[data-grip]");
    const row = /** @type {HTMLElement | null} */ (grip?.closest(".stack-row") ?? null);
    if (!grip || !row || event.button !== 0) return;
    event.preventDefault();
    const pointerId = event.pointerId;
    list.setPointerCapture(pointerId);
    const grabOffset = event.clientY - row.getBoundingClientRect().top;
    dragging = true;
    row.classList.add("is-dragging");
    list.classList.add("is-sorting");

    /** @param {number} y */
    const follow = (y) => {
      row.style.transform = "";
      const natural = row.getBoundingClientRect().top;
      row.style.transform = `translateY(${y - grabOffset - natural}px)`;
    };

    const onMove = (/** @type {PointerEvent} */ e) => {
      const rows = /** @type {HTMLElement[]} */ ([...list.querySelectorAll(".stack-row:not(.is-dragging)")]);
      const before = rows.find((r) => {
        const rect = r.getBoundingClientRect();
        return e.clientY < rect.top + rect.height / 2;
      });
      const next = before ?? null;
      if (row.nextElementSibling !== next || (next === null && list.lastElementChild !== row)) {
        // FLIP: remember positions, move, then animate siblings from old spots.
        const first = new Map(rows.map((r) => [r, r.getBoundingClientRect().top]));
        list.insertBefore(row, next);
        for (const r of rows) {
          const dy = (first.get(r) ?? 0) - r.getBoundingClientRect().top;
          if (!dy) continue;
          r.animate([{ transform: `translateY(${dy}px)` }, { transform: "translateY(0)" }], { duration: 140, easing: "cubic-bezier(.2,.8,.2,1)" });
        }
      }
      follow(e.clientY);
    };
    const onUp = () => {
      list.releasePointerCapture(pointerId);
      list.removeEventListener("pointermove", onMove);
      list.removeEventListener("pointerup", onUp);
      list.removeEventListener("pointercancel", onUp);
      row.classList.remove("is-dragging");
      list.classList.remove("is-sorting");
      row.style.transform = "";
      dragging = false;
      const order = [...list.querySelectorAll(".stack-row")].map((r) => /** @type {HTMLElement} */ (r).dataset.id ?? "");
      commitOrder(order);
      renderList();
    };
    list.addEventListener("pointermove", onMove);
    list.addEventListener("pointerup", onUp);
    list.addEventListener("pointercancel", onUp);
  });

  // ---------- adding dictionaries (the screen's header) ----------

  const addPicked = () => changeFiles((t) => dictionaries.addFile(t));

  /** @param {HTMLElement} anchor */
  function openAddMenu(anchor) {
    if (!data) return;
    const { available, defaults, custom } = data;
    openMenu(anchor, [
      { label: "Choose a file…", icon: "folder", run: () => { addPicked(); } },
      ...(available.length ? [/** @type {const} */ ("separator")] : []),
      ...available.map((file) => ({
        label: file.endsWith(".py") ? `${file} (built-in module)` : file,
        icon: "book",
        run: () => changeStack((next) => {
          next.unshift({ file, name: file, kind: /** @type {any} */ (file.split(".").pop()), enabled: true, path: "", editable: false, own: false, count: null, error: "" });
        }),
      })),
      ...(custom ? [/** @type {const} */ ("separator"), { label: "Use the default stack", icon: "undo", run: () => { useDefaults(defaults); } }] : []),
    ], { placement: "bottom-end", label: "Add a dictionary" });
  }

  /** @param {string[]} defaults */
  async function useDefaults(defaults) {
    if (!(await ctx.commitAll())) return;
    const forTheory = theory;
    const before = items().map(({ file, enabled }) => ({ file, enabled }));
    const after = defaults.map((file) => ({ file, enabled: true }));
    saveStack(forTheory, after, before);
    toast("Back to the default stack", { action: { label: "Undo", run: () => saveStack(forTheory, before, after) } });
  }

  return {
    items,
    data: () => data,
    refresh,
    changeFiles,
    addPicked,
    openAddMenu,
    markSelected,
    /** Saves not landed yet: a list read before them would be stale. */
    queue: () => stackQueue,
    /** A new visit or theory: nothing listed, no order to undo. */
    reset() {
      orderHistory = [];
      data = null;
      list.replaceChildren();
    },
    setTheory: (/** @type {string} */ t) => { theory = t; },
    stop: () => { gone = true; },
  };
}
