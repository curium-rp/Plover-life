// @ts-check
// Translation fields as written (search-engine.md §7.5): the text shows
// exactly as stored (`{^}`, `{&a}`, `{-|}`, `{#…}`, `{PLOVER:…}`), with each
// `{…}` lightly highlighted by a mirror drawn under the input, and a row of
// quick-insert chips under the field while it has the focus.

import { esc } from "./dom.js";

/** The mirror's HTML for a text: `{…}` in a highlight. @param {string} text */
export function braceHtml(text) {
  return text.replace(/\{[^{}]*\}|[^{]+|\{/g, (part) => (part.startsWith("{") && part.endsWith("}") ? `<span class="brace">${esc(part)}</span>` : esc(part)));
}

/** A translation input with its highlight mirror. @param {string} attrs the input's attributes */
export const braceInput = (attrs) => `<span class="cell-hl"><span class="cell-hl__mirror" aria-hidden="true"></span><input class="cell" ${attrs} /></span>`;

/** Redraws a field's mirror, after its value changed. @param {HTMLInputElement} input */
export function syncMirror(input) {
  const mirror = /** @type {HTMLElement | null} */ (input.previousElementSibling);
  if (!mirror?.classList.contains("cell-hl__mirror")) return;
  // A trailing space keeps the last character's width.
  mirror.innerHTML = `${braceHtml(input.value)} `;
  mirror.scrollLeft = input.scrollLeft;
}

/**
 * Chips that insert at the caret. `$` is where the caret goes; text that
 * was selected goes there too (`{^$}` around "ing" is `{^ing}`).
 * @typedef {{ label: string, insert: string, title: string }} Chip
 */

/** @type {Chip[]} */
const WORD_CHIPS = [
  { label: "{^}", insert: "{^}$", title: "Attach: no space" },
  { label: "{-|}", insert: "{-|}$", title: "Capitalize the next word" },
  { label: "{>}", insert: "{>}$", title: "Lowercase the next word" },
  { label: "{^ ^}", insert: "{^ ^}$", title: "A space" },
  { label: "{^…}", insert: "{^$}", title: "Suffix: attached on the left" },
  { label: "{…^}", insert: "{$^}", title: "Prefix: attached on the right" },
  { label: "{&…}", insert: "{&$}", title: "Fingerspelled letter" },
];

/** @type {Chip[]} */
const COMMAND_CHIPS = [
  { label: "{#…}", insert: "{#$}", title: "Keys to press, like {#Control_L(c)}" },
  { label: "{PLOVER:…}", insert: "{PLOVER:$}", title: "A Plover command" },
  { label: "{MODE:…}", insert: "{MODE:$}", title: "A case or spacing mode" },
];

const ALL_CHIPS = [...WORD_CHIPS, ...COMMAND_CHIPS];

/** Quick-insert chips for any translation field (words, formatting, shortcuts and commands). */
export const chipsFor = () => ALL_CHIPS;

/** @type {Chip[]} */
const WORD_CONTEXT_CHIPS = [
  { label: "{^…}", insert: "{^$}", title: "Suffix: attach to previous word (front)" },
  { label: "{…^}", insert: "{$^}", title: "Prefix: attach to next word (end)" },
  { label: "{^…^}", insert: "{^$^}", title: "Infix: attach on both sides" },
  { label: "{&…}", insert: "{&$}", title: "Glue / fingerspell (front)" },
];

/** @type {Chip[]} */
const EMPTY_CONTEXT_CHIPS = [
  { label: "{^}", insert: "{^}$", title: "Attach: no space" },
  { label: "{^ ^}", insert: "{^ ^}$", title: "A space" },
  { label: "{-|}", insert: "{-|}$", title: "Capitalize the next word" },
  { label: "{>}", insert: "{>}$", title: "Lowercase the next word" },
  { label: "{<}", insert: "{<}$", title: "Uppercase the next word" },
  { label: "{#…}", insert: "{#$}", title: "Keys to press, like {#Control_L(c)}" },
];

/** Focused formatting chips based on whether the translation already has text. @param {boolean} hasText */
export const wordChipsFor = (hasText) => (hasText ? WORD_CONTEXT_CHIPS : EMPTY_CONTEXT_CHIPS);

/**
 * Inserts a chip's text into the field at the caret, around any selection.
 * @param {HTMLInputElement | HTMLTextAreaElement} input
 * @param {string} insert
 */
export function insertAt(input, insert) {
  const start = input.selectionStart ?? input.value.length;
  const end = input.selectionEnd ?? start;
  const selected = input.value.slice(start, end);
  const [before, after = ""] = insert.split("$");
  input.value = input.value.slice(0, start) + before + selected + after + input.value.slice(end);
  const caret = start + before.length + selected.length;
  input.setSelectionRange(caret, caret);
  input.dispatchEvent(new Event("input", { bubbles: true }));
}

/**
 * Smart word-affix placement: wraps/toggles a plain word at the front or end
 * when no text is selected, and appends trailing case modifiers at the end.
 * @param {HTMLInputElement | HTMLTextAreaElement} input
 * @param {string} insert
 */
export function smartInsert(input, insert) {
  const start = input.selectionStart ?? input.value.length;
  const end = input.selectionEnd ?? start;
  const val = input.value;
  if (start !== end || !val.trim()) return insertAt(input, insert);
  /** @param {string} next */
  const apply = (next) => {
    input.value = next;
    input.setSelectionRange(next.length, next.length);
    input.dispatchEvent(new Event("input", { bubbles: true }));
  };
  const plain = !/[{}]/.test(val);
  if (insert === "{^$}") {
    const m = /^\{\^([^{}]+)\}$/.exec(val);
    if (m) return apply(m[1]);
    if (plain) return apply(`{^${val}}`);
  } else if (insert === "{$^}") {
    const m = /^\{([^{}]+)\^\}$/.exec(val);
    if (m) return apply(m[1]);
    if (plain) return apply(`{${val}^}`);
  } else if (insert === "{^$^}") {
    const m = /^\{\^([^{}]+)\^\}$/.exec(val);
    if (m) return apply(m[1]);
    if (plain) return apply(`{^${val}^}`);
  } else if (insert === "{&$}") {
    const m = /^\{&([^{}]+)\}$/.exec(val);
    if (m) return apply(m[1]);
    if (plain) return apply(`{&${val}}`);
  } else if (insert === "{-|}$" || insert === "{>}$" || insert === "{<}$") {
    return apply(val + insert.replace("$", ""));
  }
  insertAt(input, insert);
}

/**
 * Builds scrollable, grouped menu items for standalone commands:
 * hides `{PLOVER:...}` app commands and `=...` macros for v0.1, groups into
 * Spacing & Attach, Case & Retro, and Modes, and shows raw `{…}` code hints.
 * @param {{ translation: string, label: string }[]} commands
 * @param {(c: { translation: string, label: string }) => void} onPick
 * @returns {import("./popover.js").MenuItem[]}
 */
export function commandMenuItems(commands, onPick) {
  const visible = commands.filter((c) => !/^\{PLOVER:/i.test(c.translation) && !c.translation.startsWith("="));
  const spacing = [];
  const caseRetro = [];
  const modes = [];
  for (const c of visible) {
    if (c.translation === "{}" || /^\{\^/.test(c.translation)) spacing.push(c);
    else if (/^\{MODE:/i.test(c.translation)) modes.push(c);
    else caseRetro.push(c);
  }
  const toItem = (/** @type {{ translation: string, label: string }} */ c) => ({
    label: c.label,
    icon: "command",
    hint: c.translation.replace(/\r?\n/g, "↵"),
    code: true,
    run: () => onPick(c),
  });
  /** @type {import("./popover.js").MenuItem[]} */
  const items = [];
  for (const group of [spacing, caseRetro, modes]) {
    if (!group.length) continue;
    if (items.length) items.push("separator");
    for (const c of group) items.push(toItem(c));
  }
  return items;
}

/**
 * Builds the word-editing Command menu: live `{^word}` / `{word^}` / `{^word^}` /
 * `{&word}` wrappers on top, with `Standalone commands…` at the bottom.
 * @param {string} text the current word in the translation box
 * @param {{ translation: string, label: string }[]} commands
 * @param {(insert: string) => void} onWrap
 * @param {() => void} [onStandalone]
 * @returns {import("./popover.js").MenuItem[]}
 */
export function wordCommandMenuItems(text, commands, onWrap, onStandalone) {
  const raw = text.trim().replace(/^\{(\^|&)?([^{}]+?)(\^)?\}$/, "$2");
  const base = raw && !/[{}]/.test(raw) && raw.length <= 16 ? raw : "…";
  /** @type {import("./popover.js").MenuItem[]} */
  const items = [
    { label: "Suffix (attach front)", icon: "command", hint: `{^${base}}`, code: true, run: () => onWrap("{^$}") },
    { label: "Prefix (attach end)", icon: "command", hint: `{${base}^}`, code: true, run: () => onWrap("{$^}") },
    { label: "Infix (attach both)", icon: "command", hint: `{^${base}^}`, code: true, run: () => onWrap("{^$^}") },
    { label: "Glue (fingerspell)", icon: "command", hint: `{&${base}}`, code: true, run: () => onWrap("{&$}") },
  ];
  if (onStandalone && commandMenuItems(commands, () => {}).length) {
    items.push("separator", { label: "Standalone commands…", icon: "chevronDown", run: onStandalone });
  }
  return items;
}

/**
 * Shows the quick-insert chips under a translation field while it has the
 * focus. Chips don't take the focus, so the row doesn't save meanwhile.
 * @param {HTMLElement} root where the fields are
 * @param {string} selector the fields
 * @param {(input: HTMLElement) => Chip[] | null} chips null: none for this field
 * @returns {() => void} stops it
 */
export function insertChips(root, selector, chips) {
  const bar = document.createElement("div");
  bar.className = "insert-chips";
  bar.setAttribute("role", "toolbar");
  bar.setAttribute("aria-label", "Insert");
  bar.hidden = true;
  document.body.append(bar);
  /** @type {HTMLInputElement | null} */
  let field = null;

  const place = () => {
    if (!field?.isConnected) return hide();
    // Below the field, or above it near the bottom; kept inside the window.
    const r = field.getBoundingClientRect();
    const { offsetWidth: w, offsetHeight: h } = bar;
    const below = r.bottom + 4 + h <= window.innerHeight;
    bar.style.left = `${Math.round(Math.max(4, Math.min(r.left, window.innerWidth - w - 4)))}px`;
    bar.style.top = `${Math.round(below ? r.bottom + 4 : Math.max(4, r.top - h - 4))}px`;
  };
  const hide = () => {
    bar.hidden = true;
    field = null;
  };
  /** @param {FocusEvent} event */
  const onIn = (event) => {
    const target = /** @type {HTMLInputElement} */ (event.target);
    if (!target.matches?.(selector) || target.readOnly) return;
    const list = chips(target);
    if (!list?.length) return hide();
    field = target;
    bar.innerHTML = list.map((c, i) => `<button type="button" class="chip steno" tabindex="-1" data-chip="${i}" title="${esc(c.title)}">${esc(c.label)}</button>`).join("");
    bar.hidden = false;
    place();
    bar.onmousedown = (e) => e.preventDefault(); // keep the focus in the field
    bar.onclick = (e) => {
      const chip = /** @type {HTMLElement | null} */ (/** @type {HTMLElement} */ (e.target).closest("[data-chip]"));
      if (chip && field) smartInsert(field, list[Number(chip.dataset.chip)].insert);
    };
  };
  /** @param {FocusEvent} event */
  const onOut = (event) => {
    if (event.target === field) hide();
  };
  const onScroll = () => { if (field) place(); };
  root.addEventListener("focusin", onIn);
  root.addEventListener("focusout", onOut);
  root.addEventListener("scroll", onScroll, true);
  window.addEventListener("resize", onScroll);
  return () => {
    root.removeEventListener("focusin", onIn);
    root.removeEventListener("focusout", onOut);
    root.removeEventListener("scroll", onScroll, true);
    window.removeEventListener("resize", onScroll);
    bar.remove();
  };
}
