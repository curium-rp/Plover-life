// @ts-check
// Dictionary manager bridge (gui/src/library.rs). In a browser preview a few
// sample dictionaries in memory stand in, so the screen can be tried.

import { invoke, inTauri } from "./tauri.js";

/**
 * `role` (search-engine.md §6.1): what the dictionary is for. `kind` and
 * `label` of a row: what the entry is (backend::search::describe).
 * @typedef {{ file: string, name: string, kind: "json" | "py" | "modal", role?: "words" | "commands" | "module", enabled: boolean,
 *   path: string, editable: boolean, own: boolean, count: number | null, error: string }} Item
 * @typedef {{ theory: string, folder: string, custom: boolean, items: Item[], available: string[], defaults: string[],
 *   commands?: { translation: string, label: string }[] }} Stack
 * @typedef {"word" | "prefix" | "suffix" | "infix" | "fingerspelling" | "punctuation" | "shortcut" | "command"} EntryKind
 * @typedef {{ key: string, translation: string, valid: boolean, shadowedBy: string, status?: "" | "changed" | "added",
 *   kind?: EntryKind, label?: string, note?: string }} Row
 * `before` / `after`: the entry then (null: not there). `group`: the sitting, a new one after 10 minutes with no edit.
 * A line is one of (git-history.md §6.1): `live` (counts now: Revert), `undone` (reverted), `dropped` (by a
 * Restore file still in force), or an undo / revert line (`undoes`), which `redoable` says can be done again.
 * `batch`: the commits of one edit (a changed stroke is two).
 * `file`: the dictionary, in the theory-wide history (`historyAll`).
 * @typedef {{ file?: string, id: number, batch: number, group: number, key: string, op: "set" | "delete" | "reset" | "reset_dict",
 *   translation: string | null, before: string | null, after: string | null, baseBefore: string | null, at: number,
 *   note: string, undoes: number | null, undone: boolean, live: boolean, dropped: boolean, redoable: boolean }} Commit
 * Each sitting shown, counted over the whole history (rows may be cut by the limit).
 * @typedef {{ group: number, edits: number, files: number, live: number }} Sitting
 * `files`: each dictionary's count, in the theory-wide history only.
 * A stock update (git-history.md §7.5): one per pack and version. `decision`: the one waiting, else the newest.
 * `file` of each file: its path under dicts/ (`lapwing/lapwing-base.json`).
 * @typedef {"offered" | "accepted" | "rejected" | "rolled_back"} StockDecision
 * @typedef {{ file: string, from: string | null, decision: StockDecision, added: number, changed: number, removed: number, handEdited: boolean }} StockFile
 * @typedef {{ pack: string, from: string | null, to: string, decision: StockDecision, added: number, changed: number, removed: number,
 *   handEdited: boolean, at: number, files: StockFile[] }} StockNotice
 * `stock`: the theory's stock updates, in the theory-wide history only.
 * `removed`: how many removed dictionaries still have history (theory-wide only).
 * @typedef {{ file?: string, total: number, rows: Commit[], groups: Sitting[], files?: { file: string, total: number }[], stock?: StockNotice[],
 *   removed?: number }} History
 * @typedef {{ file: string, key: string, baseBefore: string | null, baseNow: string | null, mine: string | null }} Update
 * @typedef {{ total: number, matched: number, rows: Row[] }} Page
 * @typedef {{ file: string, list: Stack }} Changed
 * @typedef {{ key?: string, expected?: string, stroke?: string, translation?: string }} EntryEdit
 * A dictionary's batch from a change made in several at once: reverting it takes that part back.
 * @typedef {{ file: string, batch: number }} Batch
 */

/** A built-in rule module (`emily-symbols.py`), told apart from a dictionary by color. @param {string} name */
export const isModule = (name) => /\.py$/.test(name);

/** @param {string} command @param {Record<string, unknown>} args */
async function call(command, args) {
  if (!inTauri) return preview(command, args);
  const result = await invoke(command, args);
  return result == null ? null : JSON.parse(String(result));
}

/** @returns {Promise<Stack>} */
export const list = (/** @type {string} */ theory) => call("dict_list", { theory });

/** @param {{ file: string, enabled: boolean }[]} items */
const stackText = (items) => JSON.stringify(items.map(({ file, enabled }) => ({ file, enabled })));

/**
 * Refused if the saved stack is no longer `expected`: the console changes it too.
 * @param {string} theory
 * @param {{ file: string, enabled: boolean }[]} items
 * @param {{ file: string, enabled: boolean }[]} expected what `items` was made from
 * @returns {Promise<Stack>}
 */
export const setStack = (theory, items, expected) =>
  call("dict_set_stack", { theory, items: stackText(items), expected: stackText(expected) });

/** The native file dialog. Null if cancelled. @param {string} theory @returns {Promise<Changed | null>} */
export const addFile = (theory) => call("dict_add_file", { theory });

/** @param {string} theory @returns {Promise<Changed>} */
export const create = (theory) => call("dict_create", { theory });

/** @param {string} theory @param {string} file @returns {Promise<Changed>} */
export const duplicate = (theory, file) => call("dict_duplicate", { theory, file });

/** @param {string} theory @param {string} file @param {string} name @returns {Promise<Changed>} */
export const rename = (theory, file, name) => call("dict_rename", { theory, file, name });

/** @param {string} theory @param {string} file @returns {Promise<null>} */
export const reveal = (theory, file) => call("dict_reveal", { theory, file });

/** @param {string} theory @param {string} file @param {string} query @param {number} offset @param {number} limit @returns {Promise<Page>} */
export const entries = (theory, file, query, offset, limit) => call("dict_entries", { theory, file, query, offset, limit });

/** Releases the cached entry list when leaving the Dictionaries screen. */
export const clearCache = () => { if (inTauri) invoke("dict_clear_cache").catch(() => {}); };

/**
 * No key: add. No stroke: delete. Both: change. `status` is the entry's mark
 * now: "" when it is as the file says again (absent in the preview). `batch`:
 * the edit's own, for `takeBack` (0 or absent: nothing to take back).
 * @param {string} theory @param {string} file @param {EntryEdit} change
 * @returns {Promise<{ key: string, shadowedBy: string, status?: "" | "changed" | "added", batch?: number }>}
 */
export const edit = (theory, file, change) => call("dict_edit", { theory, file, ...change });

/**
 * Every dictionary on the stack that has `outline`, top first, rule modules
 * included: the first one writes it (search-engine.md §7.4).
 * `dictionary` is its name, `file` the stack item's (a file added from
 * another folder is its whole path).
 * @param {string} outline
 * @returns {Promise<{ outline: string, translation: string, dictionary: string, file?: string }[]>}
 */
export async function writers(outline) {
  if (!inTauri) return [];
  return JSON.parse(String(await invoke("engine_writes", { outline })));
}

/**
 * The Advanced editor: every outline of `translation` (exactly as written) in
 * the enabled dictionaries, by dictionary in stack order, then fewest
 * strokes. Shadowed ones too: `shadowedBy` is the higher dictionary with
 * the same outline (it writes `shadowText` there). `file` is the stack
 * file edits go by; `status` "changed" or "added" for one you edited.
 * @typedef {{ outline: string, strokes: number, dictionary: string, file: string, status: "" | "changed" | "added",
 *   shadowedBy: string, shadowText: string }} WordOutline
 * @typedef {{ translation: string, text: string, kind: string, outlines: WordOutline[] }} Word
 * @param {string} theory @param {string} translation
 * @returns {Promise<Word>}
 */
export async function word(theory, translation) {
  if (inTauri) return JSON.parse(String(await invoke("engine_word", { translation })));
  const stack = (samples[theory] ?? []).filter((d) => d.enabled);
  /** @type {WordOutline[]} */
  const outlines = [];
  stack.forEach((d, n) => {
    for (const [key, text] of d.entries) {
      if (text !== translation) continue;
      const over = stack.slice(0, n).find((h) => h.entries.some(([k]) => k === key));
      outlines.push({ outline: key, strokes: key.split("/").length, dictionary: d.file, file: d.file, status: "",
        shadowedBy: over?.file ?? "", shadowText: over?.entries.find(([k]) => k === key)?.[1] ?? "" });
    }
  });
  return { translation, text: translation, kind: previewKind(translation), outlines };
}

/**
 * The duplicate tip (search-engine.md §7.4): what it means for an entry in
 * `file` that other dictionaries have its outline (`found`, from
 * `writers`). The same file is an error (saving refuses it); a higher one
 * wins over the entry (`higher`); a lower one is hidden while it wins.
 * Null when no other dictionary has it.
 * @param {{ outline: string, translation: string, dictionary: string, file?: string }[]} found
 * @param {string} file @param {string[]} order the stack's files, top first
 * @returns {{ text: string, error: boolean, higher: boolean } | null}
 */
export function duplicateTip(found, file, order) {
  const at = order.indexOf(file);
  const quote = (/** @type {{ translation: string }} */ f) => `“${f.translation}”`;
  // By the stack's file: names clash for a file added from another folder.
  const fileOf = (/** @type {{ dictionary: string, file?: string }} */ f) => f.file ?? f.dictionary;
  const same = found.find((f) => fileOf(f) === file);
  const higher = found.filter((f) => fileOf(f) !== file && order.indexOf(fileOf(f)) < at);
  const lower = found.filter((f) => fileOf(f) !== file && order.indexOf(fileOf(f)) > at);
  if (same) return { text: `${same.outline} already writes ${quote(same)} in this dictionary: edit that entry instead.`, error: true, higher: false };
  if (higher.length) {
    return { text: `You can still add it, but ${higher[0].dictionary} is higher: its ${higher[0].outline} (${quote(higher[0])}) wins, so this one stays off.`, error: false, higher: true };
  }
  if (lower.length) {
    const names = lower.map((f) => `${f.dictionary} (${quote(f)})`).join(", ");
    return { text: `You can still add it: the same outline in ${names} will be off (shadowed) while this entry wins.`, error: false, higher: false };
  }
  return null;
}

// ---------- a built-in module's tables (search-engine.md §7.3) ----------

/**
 * `editor`: how to draw them (backend lapwing::editor_json). `base`: the
 * tables as built in; `now`: with the table edits; `edits`: their commit keys.
 * @typedef {{ label?: string, keys?: "stroke" | "letters" | "text", values?: "symbol" | "key" | "stroke" | "letters" | "text", columns?: string[], labels?: string[] }} TableSpec
 * @typedef {{ file: string, about: string, editor: { settings: Record<string, { label: string, values: string }>, tables: Record<string, TableSpec> },
 *   base: any, now: any, edits: string[] }} Tables
 */

/** @param {string} theory @param {string} file @returns {Promise<Tables>} */
export const tables = (theory, file) => call("dict_tables", { theory, file });

/**
 * One undo step of table changes: `{ path, value }` sets, `{ path, remove: true }` takes a row out.
 * @param {string} theory @param {string} file @param {({ path: (string | number)[], value: unknown } | { path: (string | number)[], remove: true })[]} edits
 */
export const setTables = (theory, file, edits) => call("dict_set_tables", { theory, file, edits: JSON.stringify(edits) });

/** The commit key of a table edit, as Rust writes it (`@["symbols","FR",1]`). @param {(string | number)[]} path */
export const tableKey = (path) => `@${JSON.stringify(path)}`;

/** Whether a commit key is a table edit. @param {string} key */
export const isTableKey = (key) => key.startsWith("@[");

// ---------- edit history (search-engine.md §3): edits are commits, files stay as they are ----------

/** Newest first. @param {string} theory @param {string} file @returns {Promise<History>} */
export const history = (theory, file) => call("dict_history", { theory, file, limit: 200 });

/** Every dictionary of the theory on one timeline, newest first. @param {string} theory @returns {Promise<History>} */
export const historyAll = (theory) => call("dict_history_all", { theory, limit: 300 });

// ---------- stock updates (git-history.md §7.5): a theory pack's new version ----------

/** Accept, reject or roll back a pack's update. @param {string} pack @param {"accept" | "reject" | "rollback"} decision
 *  @returns {Promise<{ pack: string, decision: string, files: number }>} */
export const stockDecide = (pack, decision) => call("stock_decide", { pack, decision });

/** One stock file's update, entry by entry. @param {string} file its path under dicts/
 *  @returns {Promise<{ file: string, total: number, rows: { key: string, before: string | null, after: string | null }[] }>} */
export const stockDiff = (file) => call("stock_diff", { file, limit: 200 });

/** One entry back to its file's value. @param {string} theory @param {string} file @param {string} stroke
 *  @returns {Promise<{ key: string, now: string | null, batch?: number }>} */
export const resetEntry = (theory, file, stroke) => call("dict_reset_entry", { theory, file, stroke });

/**
 * Several entries back to their files' values, one batch per dictionary;
 * all are checked before any is written. @param {string} theory @param {{ file: string, stroke: string }[]} list
 * @returns {Promise<{ reset: number, files: Batch[] }>}
 */
export const resetEntries = (theory, list) => call("dict_reset_entries", { theory, entries: list.map((e) => [e.file, e.stroke]) });

/**
 * Change everywhere: every outline that writes `from` writes `to`, in each
 * dictionary that can be edited; all are checked before any is written.
 * @param {string} theory @param {string} from @param {string} to @returns {Promise<{ changed: number, files: Batch[] }>}
 */
export const changeEverywhere = (theory, from, to) => call("dict_change_everywhere", { theory, from, to });

/** Undoes the newest edit not undone yet. @param {string} theory @param {string} file
 *  @returns {Promise<{ key: string, op: string }>} */
export const undo = (theory, file) => call("dict_undo", { theory, file });

/** Takes back any edits (their batches), not only the newest. Refused when an entry was edited again since.
 *  @param {string} theory @param {string} file @param {number[]} batches @returns {Promise<{ reverted: number, batch: number }>} */
export const revert = (theory, file, batches) => call("dict_revert", { theory, file, batches });

/**
 * Takes back edits in several dictionaries at once; all are checked before
 * any is written. @param {string} theory @param {{ file: string, batches: number[] }[]} list
 * @returns {Promise<{ reverted: number, files: Batch[] }>}
 */
export const revertMany = (theory, list) => call("dict_revert_many", { theory, files: list.map((f) => [f.file, f.batches]) });

/**
 * A toast's Undo for a change made in several dictionaries (`files` as the
 * change gave them): takes back exactly those, all or none.
 * @param {string} theory @param {Batch[]} files
 */
export const takeBackAll = (theory, files) => (files.length ? revertMany(theory, files.map((f) => ({ file: f.file, batches: [f.batch] }))) : Promise.resolve(null));

/**
 * A toast's Undo: takes back that one edit (the batch `edit`, `resetEntry` or
 * `restore` gave), never whatever is newest. Refused, with why, when the
 * entry was edited again since. No batch: nothing to take back.
 * @param {string} theory @param {string} file @param {number | undefined} batch
 */
export const takeBack = (theory, file, batch) => (batch ? revert(theory, file, [batch]) : Promise.resolve(null));

/** Reverts a sitting over the whole history, not only the rows shown. `file` null: every dictionary.
 *  @param {string} theory @param {string | null} file @param {number} group
 *  @returns {Promise<{ reverted: number, files: { file: string, batch: number }[] }>} */
export const revertGroup = (theory, file, group) => call("dict_revert_group", { theory, file, group });

/** Go back to here: every edit after line `id` reverted, as one revert. @param {string} theory @param {string} file @param {number} id
 *  @returns {Promise<{ reverted: number, batch: number }>} */
export const goBack = (theory, file, id) => call("dict_go_back", { theory, file, id });

/** Clean up: deletes the lines that no longer change anything (`dry`: only counts them). `file` null: every dictionary.
 *  @param {string} theory @param {string | null} file @param {boolean} dry
 *  @returns {Promise<{ lines: number, files: { file: string, lines: number }[], backup: string, problems: string[] }>} */
export const cleanup = (theory, file, dry) => call("dict_cleanup", { theory, file, dry });

/** Squash before here: the lines up to `id` become one per entry. @param {string} theory @param {string} file @param {number} id
 *  @returns {Promise<{ lines: number, kept: number, backup: string }>} */
export const squash = (theory, file, id) => call("dict_squash", { theory, file, id });

/** Removed dictionaries that still have history. @param {string} theory @returns {Promise<{ file: string, lines: number }[]>} */
export const removed = (theory) => call("dict_removed", { theory });

/** Forget a removed dictionary's history. @param {string} theory @param {string} file
 *  @returns {Promise<{ file: string, lines: number, backup: string }>} */
export const forget = (theory, file) => call("dict_forget", { theory, file });

/** The edit history's backups, newest first. @returns {Promise<{ file: string, size: number, at: number }[]>} */
export const backups = () => call("dict_backups", {});

/** Puts a backup's edits back (the history as it is now is backed up first). @param {string} file
 *  @returns {Promise<{ file: string, lines: number }>} */
export const restoreBackup = (file) => call("dict_backup_restore", { file });

/** Every edit dropped; undo brings them back. @param {string} theory @param {string} file
 *  @returns {Promise<{ file: string, dropped: number, batch?: number }>} */
export const restore = (theory, file) => call("dict_restore", { theory, file });

/** "Keep mine" after the file changed under an edit. @param {string} theory @param {string} file @param {string} stroke */
export const keepMine = (theory, file, stroke) => call("dict_keep", { theory, file, stroke });

/** Edits whose file entry changed since. @param {string} theory @returns {Promise<{ rows: Update[], redundant: number }>} */
export const updates = (theory) => call("dict_updates", { theory });

/** Writes the dictionary with its edits to userdata/exports and shows it. @param {string} theory @param {string} file
 *  @returns {Promise<{ path: string, entries: number }>} */
export const exportFile = (theory, file) => call("dict_export", { theory, file });

// ---------- browser preview ----------

const DEFAULTS = /** @type {Record<string, string[]>} */ ({
  plover: ["user.json", "commands.json", "main.json"],
  lapwing: ["user.json", "jeff-phrasing.py", "emily-modifiers.py", "lapwing-movement.modal", "lapwing-base.json"],
});

const SAMPLE = /** @type {Record<string, [string, string][]>} */ ({
  "user.json": [["TAUR/KWREU", "Tauri"], ["R-FT", "Rust"], ["K-FG", "configuration"], ["PHRO*EFR", "Plover"], ["TKEUBGS", "dictionary"]],
  "main.json": [["PWOUT", "about"], ["SHO", "should"], ["KAT", "cat"], ["KPA", "{-|}"], ["TP-PL", "{.}"], ["KW-BG", "{,}"]],
  "commands.json": [["PHROLG", "{PLOVER:TOGGLE}"], ["R-R", "{^}{#Return}{^}"], ["KR-FLGTS", "{^}{#Control_L(c)}{^}"], ["TA*B", "{^}{#Tab}{^}"]],
});
SAMPLE["lapwing-base.json"] = SAMPLE["main.json"];

const samples = /** @type {Record<string, { file: string, enabled: boolean, entries: [string, string][] }[]>} */ (
  Object.fromEntries(Object.entries(DEFAULTS).map(([theory, files]) => [
    theory,
    files.map((file) => ({ file, enabled: true, entries: [...(SAMPLE[file] ?? [])] })),
  ]))
);

/** The preview's dictionaries, for the Search preview. */
export const previewStack = (/** @type {string} */ theory) => samples[theory] ?? [];

/** A rough `describe` for the preview's rows. @param {string} t @returns {EntryKind} */
function previewKind(t) {
  if (/^(\{\^\})?(\{#[^}]*\}(\{\^\})?)+$/.test(t)) return "shortcut";
  if (/^\{(PLOVER:|MODE:|-\||\^ \^)|^=\w/.test(t)) return "command";
  if (/^\{[.,?!:;]\}$/.test(t)) return "punctuation";
  return "word";
}

/** @param {string} command @param {any} a */
async function preview(command, a) {
  const stack = samples[a.theory];
  const listed = () => ({
    theory: a.theory,
    folder: "Preview",
    custom: stack.map((d) => `${d.file}${d.enabled}`).join() !== DEFAULTS[a.theory].map((f) => `${f}true`).join(),
    defaults: DEFAULTS[a.theory],
    available: DEFAULTS[a.theory].filter((f) => !stack.some((d) => d.file === f)),
    commands: [{ translation: "{PLOVER:TOGGLE}", label: "Toggle steno output" }, { translation: "{^ ^}", label: "Insert a space" },
      { translation: "{^\n}{^}{-|}", label: "Enter (capitalize next word)" }, { translation: "=undo", label: "Undo last stroke" }],
    items: stack.map((d) => {
      const kind = d.file.split(".").pop();
      const role = kind === "py" ? "module" : /commands/.test(d.file) ? "commands" : "words";
      return { file: d.file, name: d.file, kind, role, enabled: d.enabled, path: `Preview/${d.file}`, editable: kind === "json" || kind === "py", own: kind !== "py", count: kind === "json" ? d.entries.length : null, error: "" };
    }),
  });
  const found = stack?.find((d) => d.file === a.file);
  switch (command) {
    case "dict_list":
      return listed();
    case "dict_set_stack": {
      const next = JSON.parse(a.items).map((/** @type {any} */ i) => ({
        file: i.file, enabled: i.enabled, entries: stack.find((d) => d.file === i.file)?.entries ?? [...(SAMPLE[i.file] ?? [])],
      }));
      stack.splice(0, stack.length, ...next);
      return listed();
    }
    case "dict_create": {
      let file = "new-dictionary.json";
      for (let n = 2; stack.some((d) => d.file === file); n++) file = `new-dictionary-${n}.json`;
      stack.unshift({ file, enabled: true, entries: [] });
      return { file, list: listed() };
    }
    case "dict_rename": {
      if (!found) break;
      found.file = a.name.endsWith(".json") ? a.name : `${a.name}.json`;
      return { file: found.file, list: listed() };
    }
    case "dict_entries": {
      const q = a.query.trim().toLowerCase();
      const rows = (found?.entries ?? []).filter(([key, text]) => `${key} ${text}`.toLowerCase().includes(q));
      return {
        total: found?.entries.length ?? 0,
        matched: rows.length,
        rows: rows.slice(a.offset, a.offset + a.limit).map(([key, translation]) => ({ key, translation, valid: true, shadowedBy: "", kind: previewKind(translation) })),
      };
    }
    case "dict_edit": {
      if (!found) break;
      const at = found.entries.findIndex(([key]) => key === a.key);
      if (a.stroke == null) found.entries.splice(at, 1);
      else if (a.key == null) found.entries.unshift([a.stroke, a.translation]);
      else found.entries[at] = [a.stroke, a.translation];
      return { key: a.stroke ?? "", shadowedBy: "" };
    }
    case "dict_history":
    case "dict_history_all": {
      // A sample, to try the History view; reverting needs the app.
      const t = Date.now();
      /** @param {number} id @param {number} ago minutes @param {Partial<Commit>} c @returns {Commit} */
      const row = (id, ago, c) => ({ id, batch: id, group: 0, key: "", op: "set", translation: null, before: null, after: null,
        baseBefore: null, at: t - ago * 60000, note: "", undoes: null, undone: false, live: true, dropped: false, redoable: false, ...c });
      const rows = [
        row(7, 1, { group: 1, file: "lapwing-base.json", key: "TPHAOEU", translation: "knee", before: "nigh", after: "knee" }),
        row(6, 2, { group: 1, key: "PWAOEUBG", op: "set", translation: "bicycle", before: "bike", after: "bicycle" }),
        row(5, 3, { group: 1, key: "KAT/KAT", translation: "catcat", after: "catcat" }),
        row(4, 4, { group: 1, key: "TKOG", op: "reset", note: "undo", undoes: 3, before: "hound", after: "dog", live: false, redoable: true }),
        row(3, 5, { group: 1, key: "TKOG", translation: "hound", before: "dog", after: "hound", undone: true, live: false }),
        row(2, 90, { key: "HAOEU", translation: "hi", after: "hi" }),
        row(1, 95, { key: "TKPWAOD", op: "delete", before: "good", baseBefore: "good" }),
      ];
      const all = rows.map((r) => ({ ...r, file: r.file ?? "user.json" }));
      /** @param {Commit[]} list */
      const sittings = (list) => [...new Set(list.map((r) => r.group))].map((group) => {
        const g = list.filter((r) => r.group === group);
        return { group, edits: new Set(g.map((r) => `${r.file}\n${r.batch}`)).size, files: new Set(g.map((r) => r.file)).size, live: g.filter((r) => r.live).length };
      });
      if (command === "dict_history") {
        const mine = all.filter((r) => r.file === a.file);
        return { file: a.file, total: mine.length, rows: mine.map(({ file: _, ...r }) => r), groups: sittings(mine) };
      }
      const files = [...new Set(all.map((r) => r.file))].map((file) => ({ file, total: all.filter((r) => r.file === file).length }));
      const stock = [{ pack: "lapwing", from: "1.4.5", to: "1.5.0", decision: "offered", added: 2, changed: 1, removed: 1, handEdited: false, at: t - 30 * 60000,
        files: [{ file: "lapwing/lapwing-base.json", from: "1.4.5", decision: "offered", added: 2, changed: 1, removed: 1, handEdited: false }] }];
      return { total: all.length, rows: all, groups: sittings(all), files, stock, removed: 0 };
    }
    case "stock_diff":
      return { file: a.file, total: 4, rows: [{ key: "KAT", before: "cat", after: "cats" }, { key: "TKOG", before: "dog", after: null },
        { key: "PWHRAOU", before: null, after: "blue" }, { key: "HROFT", before: null, after: "loft" }] };
    case "dict_tables": {
      // A few of Emily's symbols, to try the Tables view; edits need the app.
      const base = { starter: "SKWH", symbols: { FR: ["!", "¬", "↦", "¡"], FG: ["{#Tab}", "{#Backspace}", "{#Delete}", "{#Escape}"], FL: ["{*-|}", "{*<}", "{<}", "{*>}"] } };
      return {
        file: a.file, about: "Preview: a few of Emily's symbols. Changes work in the app.", edits: [], base, now: JSON.parse(JSON.stringify(base)),
        editor: { settings: { starter: { label: "Starter: the left-hand keys that begin every symbol stroke", values: "letters" } },
          tables: { symbols: { label: "Symbols by right-hand keys (-FRPBLG)", keys: "letters", values: "symbol", columns: ["", "-E", "-U", "-EU"] } } },
      };
    }
    case "dict_change_everywhere": {
      let changed = 0;
      for (const d of (samples[a.theory] ?? []).filter((d) => d.enabled)) {
        for (const e of d.entries) if (e[1] === a.from) { e[1] = a.to; changed++; }
      }
      return { changed, files: [] };
    }
    case "dict_updates":
      return { rows: [], redundant: 0 };
    case "dict_cleanup":
      // The History menu's counts; cleaning up needs the app.
      if (a.dry) return { lines: 2, files: [{ file: "user.json", lines: 2 }], backup: "", problems: [] };
      break;
    case "dict_removed":
      return [{ file: "old.json", lines: 3 }];
    case "dict_backups":
      return [];
  }
  throw new Error("This works in the app, not in the browser preview.");
}
