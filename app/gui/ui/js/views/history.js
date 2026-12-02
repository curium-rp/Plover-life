// @ts-check
// History: every edit of the theory's dictionaries (search-engine.md §3), its
// own screen. The dictionaries on the left (All first, each with its count);
// the timeline on the right, grouped by sitting (a new group after 10 minutes
// with no edit, worked out in Rust). Each line is git-style: + added,
// − removed, ~ changed, with Before and After side by side. Any line or group
// can be reverted; reverting an undo or a revert does its edits again.
// Every line is live, reverted, dropped (by a Restore file in force) or an
// undo line (git-history.md §6.1). Revert, Undo, Go back and Restore add
// lines; Clean up, Squash and Forget take lines out, after a backup, and the
// dictionaries answer as before (§6.2, §6.3). The files are never written.
// Holding the mouse on a dictionary peeks at its entries over the timeline,
// and on a stroke at that entry now (history-peek.js), without leaving.
// Params: `file` shows one dictionary's history; none, all of them.

import * as store from "../core/state.js";
import * as dictionaries from "../core/dictionaries.js";
import * as actions from "../core/actions.js";
import { esc, el } from "../core/dom.js";
import { icon } from "../core/icons.js";
import { toast, toastError as report } from "../core/toast.js";
import { openMenu } from "../core/popover.js";
import { splitView, backButton } from "../core/split.js";
import { peeker } from "./history-peek.js";
import { latest } from "../core/latest.js";

/** @typedef {import("../core/dictionaries.js").Commit} Commit */
/** @typedef {import("../core/dictionaries.js").StockNotice} StockNotice */

/** A table edit's place: `symbols › FR › 1`. @param {string} key */
function tablePlace(key) {
  try {
    return JSON.parse(key.slice(1)).join(" › ");
  } catch {
    return key;
  }
}

/** What a line did: `+` added, `−` removed, `~` changed. @param {Commit} c */
function lineMark(c) {
  if (c.op === "reset_dict") return { mark: "⟲", kind: "restore", label: c.undoes === null ? "Restored the file" : "Undid a restore" };
  const by = c.undoes === null ? "" : c.note.startsWith("revert") ? "revert: " : c.note.startsWith("undo") ? "undo: " : c.note === "go back" ? "go back: " : "";
  if (c.after === null) return { mark: "−", kind: "del", label: `${by}removed` };
  if (c.before === null) return { mark: "+", kind: "add", label: `${by}added` };
  return { mark: "~", kind: "change", label: `${by}changed` };
}

/** A pack's name as shown: `Lapwing`. @param {string} pack */
const packName = (pack) => pack.charAt(0).toUpperCase() + pack.slice(1);

/** `312 changed, 40 added, 5 removed`. @param {{ added: number, changed: number, removed: number }} n */
const countText = (n) => [n.changed && `${n.changed} changed`, n.added && `${n.added} added`, n.removed && `${n.removed} removed`].filter(Boolean).join(", ") || "the file changed";

const DECIDED = { offered: "New", rejected: "Rejected", accepted: "Accepted", rolled_back: "Rolled back" };

/** @param {string | null} text */
const cellText = (text) => text === null ? `<span class="dict-history__none">—</span>` : esc(text);
const day = (/** @type {number} */ ms) => new Date(ms).toLocaleDateString(undefined, { dateStyle: "medium" });
const time = (/** @type {number} */ ms) => new Date(ms).toLocaleTimeString(undefined, { timeStyle: "short" });
const plural = (/** @type {number} */ n, /** @type {string} */ one) => `${n} ${one}${n === 1 ? "" : "s"}`;

/** A line's state as History says it (git-history.md §6.1). @param {Commit} c */
function lineState(c) {
  if (c.undone) return "reverted";
  if (c.dropped) return "dropped by restore";
  if (c.undoes !== null) return c.note || "undo";
  if (c.note === "squash") return "squashed";
  return "";
}

/**
 * @param {HTMLElement} root
 * @param {Record<string, string>} params
 */
export function mount(root, params) {
  let theory = store.get().theory;
  let revision = store.get().engineInfo.revision;
  /** The dictionary shown, "" for all of them. */
  let file = params.file ?? "";
  let gone = false;
  /** The rows shown, for the revert buttons. @type {Commit[]} */
  let rows = [];
  /** The theory's editable dictionaries, in stack order, with their counts. @type {{ file: string, name: string, total: number }[]} */
  let dicts = [];
  let allTotal = 0;
  /** Removed dictionaries that still have history (Forget). */
  let removedCount = 0;
  /** The stock updates (git-history.md §7.5). @type {StockNotice[]} */
  let stock = [];

  root.innerHTML = `
    <header class="view-head">
      <h1 tabindex="-1">History</h1>
      <p class="view-head__sub pane__meta">Revert, Undo and Restore add lines and can be undone. Clean up, Squash and Forget remove lines; your dictionaries stay as they are. The files themselves are never changed.</p>
    </header>`;
  const listPane = el(`<section class="pane"><div class="pane__head"><h2 class="eyebrow">Dictionaries</h2></div><ul class="nav-list history-dicts"></ul></section>`);
  const detailPane = el(`<section class="pane pane--detail history-pane"></section>`);
  const split = splitView({ id: "history", list: listPane, detail: detailPane, listLabel: "Dictionaries", defaultWidth: 240, min: 180, max: 360 });
  const body = el(`<div class="view-body view-body--split"></div>`);
  body.append(split.root);
  root.append(body);
  const nameOf = (/** @type {string} */ f) => dicts.find((d) => d.file === f)?.name ?? f;
  const peek = peeker({ theory: () => theory, nameOf, baseOf: (f, key) => rows.find((c) => (c.file ?? file) === f && c.key === key)?.baseBefore ?? null });

  function renderList() {
    const item = (/** @type {string} */ f, /** @type {string} */ name, /** @type {number} */ total) => `
      <li><button type="button" class="nav-item${f === file ? " is-selected" : ""}" data-file="${esc(f)}" aria-current="${f === file}"
        ${f ? `data-peek="${esc(f)}" aria-describedby="history-peek-hint"` : ""}>
        <span class="nav-item__text"><span class="truncate">${esc(name)}</span></span>
        <span class="pill${total ? "" : " pill--muted"}">${total}</span>
      </button></li>`;
    /** @type {HTMLElement} */ (listPane.querySelector(".nav-list")).innerHTML =
      item("", "All dictionaries", allTotal) + dicts.map((d) => item(d.file, d.name, d.total)).join("") +
      `<li class="pane__meta history-dicts__hint" id="history-peek-hint">Hold the mouse on one, or press Space, to peek at its entries.</li>`;
  }

  /** @param {Commit} c */
  function line(c) {
    const { mark, kind, label } = lineMark(c);
    const f = c.file ?? file;
    const place = c.op === "reset_dict" ? `<span class="dict-history__place">${esc(label)}</span>`
      : dictionaries.isTableKey(c.key) ? `<span class="dict-history__place" title="A change to the module's tables">${esc(tablePlace(c.key))}</span>`
      : `<button type="button" class="chip steno" data-find="${esc(c.key)}" data-find-file="${esc(f)}" title="Open this entry">${esc(c.key)}</button>`;
    const tag = file ? "" : `<span class="dict-history__file" title="${esc(f)}">${esc(nameOf(f))}</span>`;
    // A live edit can be reverted; an undo or revert line redone, when it still can be.
    const action = c.live ? `<button type="button" class="btn btn--icon btn--sm" data-line="${c.id}" title="Revert: the entry goes back to what it was before. Adds a line; Redo takes it back.">${icon("undo", { size: 14 })}</button>`
      : c.redoable ? `<button type="button" class="btn btn--icon btn--sm" data-line="${c.id}" title="Redo: do the edit this took back again">${icon("redo", { size: 14 })}</button>` : "";
    const more = `<button type="button" class="btn btn--icon btn--sm" data-more="${c.id}" aria-haspopup="menu" aria-label="More for this line">${icon("more", { size: 14 })}</button>`;
    const said = lineState(c);
    const state = said ? `<span class="dict-history__state">${esc(said)}</span>` : "";
    return `
      <li class="dict-history__line dict-history__line--${kind}${c.undone ? " is-undone" : ""}${c.dropped ? " is-dropped" : ""}" title="${esc(said ? `${label} · ${said}` : label)}">
        <span class="dict-history__mark" aria-label="${esc(label)}">${mark}</span>
        <span class="dict-history__key">${tag}${place}</span>
        <span class="dict-history__before">${c.op === "reset_dict" ? "" : cellText(c.before)}</span>
        <span class="dict-history__after">${c.op === "reset_dict" ? "" : cellText(c.after)}</span>
        <span class="pane__meta dict-history__time">${time(c.at)}${state}</span>
        <span class="dict-history__act">${action}${more}</span>
      </li>`;
  }

  /** A stock update: the new version of a theory's pack, to accept or reject. @param {StockNotice} n */
  function stockCard(n) {
    const waiting = n.decision === "offered" || n.decision === "rejected";
    const pack = esc(n.pack);
    const buttons = waiting
      ? `<button type="button" class="btn btn--sm btn--primary" data-stock="accept" data-pack="${pack}" title="Write the new version. The files as they are now are kept, so Roll back can bring them back.">Accept</button>` +
        (n.decision === "offered" ? `<button type="button" class="btn btn--sm" data-stock="reject" data-pack="${pack}" title="Keep the files as they are. You can still accept it here later.">Reject</button>` : "")
      : n.decision === "accepted" ? `<button type="button" class="btn btn--sm" data-stock="rollback" data-pack="${pack}" title="Put back the files as they were before this update">${icon("undo", { size: 14 })}<span>Roll back</span></button>` : "";
    const files = n.files.map((f) => `
      <details class="stock-notice__file">
        <summary data-stock-file="${esc(f.file)}"><span class="truncate">${esc(f.file)}</span><span class="pane__meta">${esc(countText(f))}${f.handEdited ? " · edited outside the app" : ""}</span></summary>
        <ol class="dict-history__list" data-diff-for="${esc(f.file)}"><li class="pane__meta stock-notice__note">Loading…</li></ol>
      </details>`).join("");
    return `
      <section class="dict-history__group stock-notice stock-notice--${n.decision}">
        <header class="dict-history__group-head">
          <strong>${esc(packName(n.pack))} update ${esc(n.from ?? "")} → ${esc(n.to)}</strong>
          <span class="pane__meta">${esc(countText(n))} · ${esc(DECIDED[n.decision])}${waiting ? "" : ` ${esc(day(n.at))}`}</span>
          <span class="stock-notice__acts">${buttons}</span>
        </header>
        ${n.handEdited && waiting ? `<p class="pane__meta stock-notice__note">A file was edited outside the app. Accept keeps a copy of it, and Roll back brings it back.</p>` : ""}
        ${waiting ? `<p class="pane__meta stock-notice__note">Your own edits stay. Where the update changes an entry you edited, Dictionaries asks which to keep.</p>` : ""}
        ${files}
      </section>`;
  }

  /** The stock updates to show: this dictionary's, or all; waiting first, then the newest three decided. */
  function stockShown() {
    const mine = file ? stock.filter((n) => n.files.some((f) => f.file === `${theory}/${file}`)) : stock;
    const waiting = mine.filter((n) => n.decision === "offered" || n.decision === "rejected");
    return [...waiting, ...mine.filter((n) => !waiting.includes(n)).slice(0, 3)];
  }

  /** A stock file's changes, entry by entry, once it is opened. @param {HTMLElement} list */
  async function loadDiff(list) {
    if (list.dataset.loaded) return;
    list.dataset.loaded = "1";
    try {
      const d = await dictionaries.stockDiff(list.dataset.diffFor ?? "");
      const kind = (/** @type {{ before: string | null, after: string | null }} */ r) => r.after === null ? ["−", "del"] : r.before === null ? ["+", "add"] : ["~", "change"];
      list.innerHTML = d.rows.map((r) => `
        <li class="dict-history__line dict-history__line--${kind(r)[1]}">
          <span class="dict-history__mark">${kind(r)[0]}</span>
          <span class="dict-history__key"><span class="steno">${esc(r.key)}</span></span>
          <span class="dict-history__before">${cellText(r.before)}</span>
          <span class="dict-history__after">${cellText(r.after)}</span>
          <span></span><span></span>
        </li>`).join("") + (d.total > d.rows.length ? `<li class="pane__meta stock-notice__note">The first ${d.rows.length} of ${d.total} are shown.</li>` : "");
    } catch (error) {
      list.innerHTML = `<li class="pane__meta stock-notice__note">${esc(error)}</li>`;
    }
  }

  /** @param {import("../core/dictionaries.js").History} h */
  function renderTimeline(h) {
    /** @type {Map<number, Commit[]>} newest group first, rows newest first */
    const groups = new Map();
    for (const c of h.rows) groups.set(c.group, [...(groups.get(c.group) ?? []), c]);
    // Counted in Rust over the whole sitting, not only the rows shown.
    const sittings = new Map((h.groups ?? []).map((s) => [s.group, s]));
    const groupHtml = [...groups.values()].map((g) => {
      const [newest, oldest] = [g[0], g[g.length - 1]];
      const span = time(oldest.at) === time(newest.at) ? time(newest.at) : `${time(oldest.at)}–${time(newest.at)}`;
      const sitting = sittings.get(newest.group) ?? { edits: new Set(g.map((c) => `${c.file ?? ""}\n${c.batch}`)).size, files: new Set(g.map((c) => c.file ?? "")).size, live: g.filter((c) => c.live).length };
      return `
        <section class="dict-history__group">
          <header class="dict-history__group-head">
            <strong>${esc(day(newest.at))}</strong><span class="pane__meta">${esc(span)} · ${plural(sitting.edits, "edit")}${sitting.files > 1 ? ` in ${sitting.files} dictionaries` : ""}</span>
            <button type="button" class="btn btn--sm" data-group="${newest.group}" ${sitting.live ? "" : "disabled"}
              title="Revert every edit of this sitting that still counts. Adds lines; the toast's Undo takes them back.">${icon("undo", { size: 14 })}<span>Revert group</span></button>
          </header>
          <ol class="dict-history__list">${g.map(line).join("")}</ol>
        </section>`;
    }).join("");
    const one = file ? `
      <button type="button" class="btn btn--sm" data-action="undo" ${h.total ? "" : "disabled"} title="Undo last: the newest edit goes back. Adds a line.">${icon("undo", { size: 14 })}<span>Undo last</span></button>
      <button type="button" class="btn btn--sm" data-action="restore" ${h.total ? "" : "disabled"} title="Restore file: drop every edit, so the dictionary is as its file is. Adds one line; Undo brings them back.">Restore file</button>
      <button type="button" class="btn btn--sm" data-action="export" title="Write the dictionary with your edits as one plain .json in userdata/exports">${icon("download", { size: 14 })}<span>Export</span></button>
      <button type="button" class="btn btn--sm" data-action="open" title="Open this dictionary's entries">${icon("book", { size: 14 })}<span>Open</span></button>` : "";
    const notices = stockShown().map(stockCard).join("");
    detailPane.innerHTML = `
      <div class="pane__head pane__head--detail">
        ${backButton("Dictionaries")}
        <h2 class="pane__title"><span class="truncate">${esc(file ? nameOf(file) : "All dictionaries")}</span></h2>
        <span class="pane__meta">${h.total} ${h.total === 1 ? "change" : "changes"}</span>
        <div class="pane__actions">${one}
          <button type="button" class="btn btn--icon btn--sm" data-action="menu" aria-haspopup="menu" aria-label="History menu"
            title="Clean up, removed dictionaries, backups">${icon("more", { size: 14 })}${removedCount ? `<span class="pill">${removedCount}</span>` : ""}</button>
        </div>
      </div>
      <div class="pane__scroll dict-history">
        ${notices}
        ${h.rows.length ? `
          <div class="dict-history__cols pane__meta" aria-hidden="true"><span></span><span>${file ? "Stroke" : "Dictionary · stroke"}</span><span>Before</span><span>After</span><span>Time</span><span></span></div>
          ${groupHtml}
          ${h.total > h.rows.length ? `<p class="pane__meta">The newest ${h.rows.length} of ${h.total} are shown.</p>` : ""}`
        : `<div class="dict-history__empty"><p class="pane__meta">No edits. Your dictionaries are as their files are. Every change you make is kept here, and can be reverted.</p>
            <p><button type="button" class="btn btn--sm" data-action="dictionaries">${icon("book", { size: 14 })}<span>Dictionaries</span></button>
            <button type="button" class="btn btn--sm" data-action="search">${icon("search", { size: 14 })}<span>Search</span></button></p></div>`}
      </div>`;
  }

  /** Newest load wins: a slower older one (same file too) never draws over it. */
  const loads = latest();

  async function load() {
    const asked = { theory, file };
    const current = loads.next();
    try {
      const [list, all] = await Promise.all([dictionaries.list(asked.theory), dictionaries.historyAll(asked.theory)]);
      const h = asked.file ? await dictionaries.history(asked.theory, asked.file) : all;
      if (gone || !current()) return;
      const counts = new Map((all.files ?? []).map((f) => [f.file, f.total]));
      dicts = list.items.filter((d) => d.editable).map((d) => ({ file: d.file, name: d.name, total: counts.get(d.file) ?? 0 }));
      allTotal = all.total;
      if (file && !dicts.some((d) => d.file === file)) {
        file = "";
        actions.setParams({});
        return load();
      }
      rows = h.rows;
      stock = all.stock ?? [];
      removedCount = all.removed ?? 0;
      renderList();
      renderTimeline(h);
    } catch (error) {
      if (!gone && current()) detailPane.innerHTML = `<p class="pane__meta">${esc(error)}</p>`;
    }
  }

  /** @param {string} next */
  function choose(next) {
    if (next !== file) {
      file = next;
      actions.setParams(file ? { file } : {});
      load();
    }
    split.showDetail();
  }

  /** @param {() => Promise<unknown>} work @param {string} [done] */
  async function act(work, done) {
    try {
      await work();
      if (done) toast(done);
    } catch (error) {
      report(error);
    }
    load();
  }

  /** Reverts the edits of `chosen`, in every dictionary they are in; one Undo takes them all back. @param {Commit[]} chosen */
  function revertRows(chosen) {
    const forTheory = theory;
    /** @type {Map<string, Set<number>>} */
    const byFile = new Map();
    for (const c of chosen) {
      const f = c.file ?? file;
      if (f) byFile.set(f, (byFile.get(f) ?? new Set()).add(c.batch));
    }
    if (!byFile.size) return;
    // One revert in Rust: every dictionary checked first, all or none.
    act(async () => {
      const r = await dictionaries.revertMany(forTheory, [...byFile].map(([f, batches]) => ({ file: f, batches: [...batches] })));
      toast(`Reverted ${plural(r.reverted, "change")}${r.files.length > 1 ? ` in ${r.files.length} dictionaries` : ""}`, {
        action: { label: "Undo", run: () => act(() => dictionaries.takeBackAll(forTheory, r.files)) },
      });
    });
  }

  /** Reverts a sitting, found in Rust over the whole history. @param {number} group */
  function revertGroup(group) {
    const forTheory = theory;
    act(async () => {
      const r = await dictionaries.revertGroup(forTheory, file || null, group);
      toast(`Reverted ${plural(r.reverted, "change")}${r.files.length > 1 ? ` in ${r.files.length} dictionaries` : ""}`, {
        action: { label: "Undo", run: () => act(() => dictionaries.takeBackAll(forTheory, r.files)) },
      });
    });
  }

  /** After lines were taken out: the toast's Undo puts the backup made just before back. @param {string} message @param {string} backup */
  function tidied(message, backup) {
    toast(message, backup ? { action: { label: "Undo", run: () => act(() => dictionaries.restoreBackup(backup), "The lines are back") } } : {});
  }

  /** A line's menu: Revert, Go back to here, Squash before here. @param {HTMLElement} anchor @param {Commit} c */
  function lineMenu(anchor, c) {
    const f = c.file ?? file;
    const forTheory = theory;
    openMenu(anchor, [
      c.live
        ? { label: "Revert", icon: "undo", hint: "adds a line", run: () => revertRows([c]) }
        : { label: c.redoable ? "Redo" : "Revert", icon: c.redoable ? "redo" : "undo", disabled: !c.redoable, run: () => revertRows([c]) },
      { label: "Go back to here", icon: "history", hint: "adds lines", run: () => act(async () => {
        const r = await dictionaries.goBack(forTheory, f, c.id);
        toast(`${nameOf(f)} is back as it was at this line: ${plural(r.reverted, "change")} reverted`, {
          action: { label: "Undo", run: () => act(() => dictionaries.revert(forTheory, f, [r.batch])) },
        });
      }) },
      "separator",
      { label: "Squash before here", icon: "swap", hint: "removes lines", run: () => act(async () => {
        const r = await dictionaries.squash(forTheory, f, c.id);
        tidied(`${plural(r.lines, "line")} up to here became ${r.kept}, one per entry. ${nameOf(f)} is as it was.`, r.backup);
      }) },
    ], { label: "Line" });
  }

  /** The History menu: Clean up, Forget removed dictionaries, Restore backup. @param {HTMLElement} anchor */
  async function historyMenu(anchor) {
    const forTheory = theory;
    const forFile = file || null;
    try {
      const [clean, removedList, saved] = await Promise.all([dictionaries.cleanup(forTheory, forFile, true), dictionaries.removed(forTheory), dictionaries.backups()]);
      if (gone || !anchor.isConnected) return;
      /** @type {Parameters<typeof openMenu>[1]} */
      const items = [
        { label: forFile ? "Clean up this dictionary" : "Clean up", icon: "check", disabled: !clean.lines,
          hint: clean.lines ? `removes ${plural(clean.lines, "line")}` : "nothing to remove", run: () => act(async () => {
            const r = await dictionaries.cleanup(forTheory, forFile, false);
            tidied(`Removed ${plural(r.lines, "line")} that no longer changed anything. Your dictionaries are as they were.`, r.backup);
          }) },
      ];
      if (removedList.length) {
        items.push("separator");
        for (const g of removedList) {
          items.push({ label: `Forget ${g.file}`, icon: "trash", danger: true, hint: `removed · ${plural(g.lines, "line")}`, run: () => act(async () => {
            const r = await dictionaries.forget(forTheory, g.file);
            tidied(`Forgot ${plural(r.lines, "line")} of ${g.file}.`, r.backup);
          }) });
        }
      }
      if (saved.length) {
        items.push("separator");
        for (const b of saved) {
          items.push({ label: `Restore backup of ${day(b.at)} ${time(b.at)}`, icon: "refresh", hint: `${Math.ceil(b.size / 1024)} KB`, run: () => act(async () => {
            const r = await dictionaries.restoreBackup(b.file);
            toast(`Put back the backup's ${plural(r.lines, "line")}. The history as it was is backed up too.`);
          }) });
        }
      }
      openMenu(anchor, items, { label: "History" });
    } catch (error) {
      report(error);
    }
  }

  body.addEventListener("click", (event) => {
    const target = /** @type {HTMLElement} */ (event.target);
    const nav = /** @type {HTMLElement | null} */ (target.closest(".nav-item[data-file]"));
    if (nav) {
      peek.close();
      return choose(nav.dataset.file ?? "");
    }
    const stockButton = /** @type {HTMLElement | null} */ (target.closest("[data-stock]"));
    if (stockButton) {
      const pack = stockButton.dataset.pack ?? "";
      const decision = /** @type {"accept" | "reject" | "rollback"} */ (stockButton.dataset.stock);
      const done = { accept: "update taken in", reject: "update rejected: the files stay as they are", rollback: "update rolled back" }[decision];
      return act(() => dictionaries.stockDecide(pack, decision), `${packName(pack)} ${done}`);
    }
    const stockFile = /** @type {HTMLElement | null} */ (target.closest("[data-stock-file]"));
    if (stockFile) {
      const list = /** @type {HTMLElement | null} */ (stockFile.parentElement?.querySelector("[data-diff-for]"));
      if (list) loadDiff(list);
      return;
    }
    const lineButton = /** @type {HTMLElement | null} */ (target.closest("[data-line]"));
    if (lineButton) return revertRows(rows.filter((c) => c.id === Number(lineButton.dataset.line)));
    const moreButton = /** @type {HTMLElement | null} */ (target.closest("[data-more]"));
    if (moreButton) {
      const c = rows.find((r) => r.id === Number(moreButton.dataset.more));
      return c ? lineMenu(moreButton, c) : undefined;
    }
    const group = /** @type {HTMLElement | null} */ (target.closest("[data-group]"));
    if (group) return revertGroup(Number(group.dataset.group));
    const find = /** @type {HTMLElement | null} */ (target.closest("[data-find]"));
    if (find) {
      peek.close();
      return actions.navigate("dictionaries", { file: find.dataset.findFile ?? file, find: find.dataset.find ?? "" });
    }
    const forFile = { theory, file };
    const actionEl = /** @type {HTMLElement | null} */ (target.closest("[data-action]"));
    switch (actionEl?.dataset.action) {
      case "back": split.showList(); break;
      case "menu": if (actionEl) historyMenu(actionEl); break;
      case "dictionaries": actions.navigate("dictionaries", {}); break;
      case "search": actions.navigate("search", {}); break;
      case "undo":
        act(() => dictionaries.undo(forFile.theory, forFile.file), "Undid the last edit");
        break;
      case "restore":
        act(async () => {
          const done = await dictionaries.restore(forFile.theory, forFile.file);
          toast(`${done.dropped} ${done.dropped === 1 ? "edit" : "edits"} dropped: the dictionary is as its file`, {
            action: { label: "Undo", run: () => act(() => dictionaries.takeBack(forFile.theory, forFile.file, done.batch)) },
          });
        });
        break;
      case "export":
        dictionaries.exportFile(forFile.theory, forFile.file).then((done) => toast(`Exported ${done.entries} entries to ${done.path}`), report);
        break;
      case "open":
        actions.navigate("dictionaries", { file: forFile.file });
        break;
    }
  });

  // Peeks: a dictionary in the list, or a stroke in the timeline.
  body.addEventListener("pointerover", (event) => {
    const target = /** @type {HTMLElement} */ (event.target);
    const dict = /** @type {HTMLElement | null} */ (target.closest("[data-peek]"));
    if (dict) return void peek.hover(dict, { file: dict.dataset.peek ?? "" });
    const chip = /** @type {HTMLElement | null} */ (target.closest("[data-find]"));
    if (chip) peek.hover(chip, { file: chip.dataset.findFile ?? file, key: chip.dataset.find ?? "" });
  });
  body.addEventListener("pointerout", (event) => {
    const from = /** @type {HTMLElement} */ (event.target).closest("[data-peek], [data-find]");
    const to = /** @type {HTMLElement | null} */ (event.relatedTarget)?.closest?.("[data-peek], [data-find]");
    if (from && from !== to) peek.leave();
  });
  body.addEventListener("keydown", (event) => {
    const dict = /** @type {HTMLElement | null} */ (/** @type {HTMLElement} */ (event.target).closest("[data-peek]"));
    if (!dict || event.key !== " ") return;
    event.preventDefault(); // Space peeks; Enter opens
    peek.open(dict, { file: dict.dataset.peek ?? "" }, true);
  });
  body.addEventListener("keyup", (event) => {
    if (event.key === " " && /** @type {HTMLElement} */ (event.target).closest("[data-peek]")) event.preventDefault();
  });

  const unsubscribe = store.subscribe(() => {
    const s = store.get();
    if (s.theory !== theory) {
      theory = s.theory;
      file = "";
      actions.setParams({});
      peek.close();
      load();
    } else if (s.engineInfo.revision !== revision) {
      revision = s.engineInfo.revision;
      load();
    }
  });
  // A console edit: the screen's own edits bump the revision too.
  const onRemote = (/** @type {Event} */ event) => { if (/** @type {CustomEvent} */ (event).detail === theory) load(); };
  window.addEventListener("steno-dictionaries-remote", onRemote);

  if (file) split.showDetail();
  load();

  return () => {
    gone = true;
    peek.destroy();
    unsubscribe();
    window.removeEventListener("steno-dictionaries-remote", onRemote);
  };
}
