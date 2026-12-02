// @ts-check
// Theories: list on the left, the chosen theory's details on the right in
// three tabs (Keys, Rules, Dictionaries). Keys shows the theory's board; a
// key on it opens the keymap editor (Settings) at that key.

import * as store from "../core/state.js";
import * as actions from "../core/actions.js";
import { esc, el } from "../core/dom.js";
import { icon } from "../core/icons.js";
import { toast } from "../core/toast.js";
import { splitView, backButton } from "../core/split.js";
import * as km from "../keymap/profiles.js";
import * as dictionaries from "../core/dictionaries.js";

const TABS = [
  { id: "keys", label: "Keys & order" },
  { id: "rules", label: "Rules" },
  { id: "dicts", label: "Dictionaries" },
];

/**
 * @param {HTMLElement} root
 */
export function mount(root) {
  let selected = store.get().theory;
  let tab = "keys";

  root.innerHTML = `
    <header class="view-head">
      <h1 tabindex="-1">Theories</h1>
      <div class="view-head__actions">
        <button type="button" class="btn" data-action="new" aria-label="New theory" title="New theory">${icon("plus", { size: 16 })}<span>New theory</span></button>
      </div>
    </header>`;
  const listPane = el(`<section class="pane"><div class="pane__head"><h2 class="eyebrow">Installed</h2></div><ul class="nav-list"></ul></section>`);
  const detailPane = el(`<section class="pane pane--detail"></section>`);
  const split = splitView({ id: "theories", list: listPane, detail: detailPane, listLabel: "Theory list", defaultWidth: 220, min: 170, max: 340 });
  const body = el(`<div class="view-body view-body--split"></div>`);
  body.append(split.root);
  root.append(body);

  function renderList() {
    const s = store.get();
    /** @type {HTMLElement} */ (listPane.querySelector(".nav-list")).innerHTML = s.theories.map((t) => `
      <li><button type="button" class="nav-item${t.id === selected ? " is-selected" : ""}" data-id="${esc(t.id)}" aria-current="${t.id === selected}">
        <span class="nav-item__text"><span>${esc(t.name)}</span><small>${esc(t.description)}</small></span>
        ${t.id === s.theory ? `<span class="pill pill--accent">Active</span>` : ""}
        ${icon("chevronRight", { size: 14, className: "nav-item__chev" })}
      </button></li>`).join("");
  }

  function renderDetail() {
    const s = store.get();
    const t = s.theories.find((x) => x.id === selected);
    if (!t) return;
    const isActive = t.id === s.theory;
    detailPane.innerHTML = `
      <div class="pane__head pane__head--detail">
        ${backButton("Theories")}
        <h2 class="pane__title">${esc(t.name)}</h2>
        <div class="pane__actions">
          ${isActive
            ? `<span class="pill pill--accent">${icon("check", { size: 12 })}Active</span>`
            : `<button type="button" class="btn btn--primary btn--sm" data-action="activate">Use this theory</button>`}
          <button type="button" class="btn btn--sm" data-action="export">${icon("download", { size: 14 })}<span>Export</span></button>
        </div>
      </div>
      <div class="tabs" role="tablist" aria-label="${esc(t.name)} details">
        ${TABS.map((x) => `<button type="button" role="tab" class="tab" id="tab-${x.id}" aria-controls="tabpanel" aria-selected="${x.id === tab}" tabindex="${x.id === tab ? 0 : -1}" data-tab="${x.id}">${x.label}</button>`).join("")}
      </div>
      <div class="pane__scroll" role="tabpanel" id="tabpanel" aria-labelledby="tab-${tab}">${renderTab(t)}</div>`;
    if (tab === "dicts") fillDefaults(t.id);
  }

  /** @param {string} id */
  async function fillDefaults(id) {
    const host = () => /** @type {HTMLElement | null} */ (detailPane.querySelector(`.preset[data-theory="${CSS.escape(id)}"]`));
    try {
      const { defaults } = await dictionaries.list(id);
      const ol = host();
      if (ol) ol.innerHTML = defaults.map((name) => `<li><span class="truncate">${esc(name)}</span></li>`).join("");
    } catch (error) {
      const ol = host();
      if (ol) ol.innerHTML = `<li>${esc(error)}</li>`;
    }
  }

  /** @param {import("../core/state.js").Theory} t */
  function renderTab(t) {
    if (tab === "keys") {
      const profile = km.getProfile(/** @type {km.ProfileId} */ (t.id));
      return `
        <div class="field-block">
          <h3 class="field-block__label">Steno key order</h3>
          <p class="field-block__help">The order keys are written in a stroke.</p>
          <div class="chips">${t.keys.map((k) => `<span class="chip steno">${esc(k)}</span>`).join("")}</div>
        </div>
        <div class="field-block">
          <h3 class="field-block__label">Implicit hyphen keys</h3>
          <p class="field-block__help">Strokes with these keys don't need a hyphen to show which side they're on.</p>
          <div class="chips">${t.implicitHyphen.map((k) => `<span class="chip chip--accent steno">${esc(k)}</span>`).join("")}</div>
        </div>
        <div class="field-block">
          <h3 class="field-block__label">Number key</h3>
          <div class="chips"><span class="chip steno">${esc(t.numberKey)}</span></div>
        </div>
        <div class="field-block">
          <div class="field-block__row">
            <h3 class="field-block__label">Keymap</h3>
            <button type="button" class="btn btn--sm" data-action="edit-keymap">${icon("edit", { size: 14 })}<span>Edit keymap</span></button>
          </div>
          <p class="field-block__help">${km.numberKeyText(profile)} Click a key to change it.</p>
          <div class="board-preview">${km.boardSvg(profile)}</div>
        </div>`;
    }
    if (tab === "rules") {
      return `
        <label class="row-setting">
          <span class="row-setting__text"><span>Suffix folding</span><small>Let suffix keys like -S and -G attach to a stroke.</small></span>
          <input type="checkbox" class="switch" ${t.suffixFolding ? "checked" : ""} disabled />
        </label>
        <div class="field-block">
          <h3 class="field-block__label">Orthography rules</h3>
          <p class="field-block__help">Applied in order when a suffix joins a word. These are built in; a few are shown as examples.</p>
          <ul class="rules">
            ${t.rules.map((r) => `
              <li class="rule">
                <input type="checkbox" class="check" ${r.enabled ? "checked" : ""} disabled aria-label="Rule ${esc(r.pattern)}" />
                <code class="rule__pattern">${esc(r.pattern)}</code>
                <span class="rule__arrow" aria-hidden="true">→</span>
                <code class="rule__replace">${esc(r.replace)}</code>
              </li>`).join("")}
          </ul>
        </div>`;
    }
    return `
      <div class="field-block">
        <h3 class="field-block__label">Default dictionaries</h3>
        <p class="field-block__help">The built-in order. Change the order in use, or go back to this one, in Dictionaries.</p>
        <ol class="preset" data-theory="${esc(t.id)}"></ol>
        <div class="btn-row">
          <button type="button" class="btn btn--ghost btn--sm" data-action="open-dicts">${icon("book", { size: 14 })}<span>Open Dictionaries</span></button>
        </div>
      </div>`;
  }

  listPane.addEventListener("click", (event) => {
    const item = /** @type {HTMLElement | null} */ (/** @type {HTMLElement} */ (event.target).closest("[data-id]"));
    if (!item?.dataset.id) return;
    selected = item.dataset.id;
    renderList();
    renderDetail();
    split.showDetail();
  });

  detailPane.addEventListener("click", (event) => {
    const target = /** @type {HTMLElement} */ (event.target);
    const key = /** @type {HTMLElement | null} */ (target.closest("[data-key-id]"))?.dataset.keyId;
    if (key) return actions.navigate("settings", { category: "input", profile: selected, key });
    const tabBtn = /** @type {HTMLElement | null} */ (target.closest("[data-tab]"));
    if (tabBtn?.dataset.tab) {
      tab = tabBtn.dataset.tab;
      renderDetail();
      /** @type {HTMLElement | null} */ (detailPane.querySelector(`[data-tab="${tab}"]`))?.focus();
      return;
    }
    switch (/** @type {HTMLElement | null} */ (target.closest("[data-action]"))?.dataset.action) {
      case "back": split.showList(); break;
      case "activate": actions.setTheory(selected); break;
      case "export": toast("Exporting needs the backend. Coming soon."); break;
      case "open-dicts": actions.navigate("dictionaries"); break;
      case "edit-keymap": actions.navigate("settings", { category: "input", profile: selected }); break;
    }
  });

  // Arrow keys move between tabs (WAI-ARIA tabs pattern).
  detailPane.addEventListener("keydown", (event) => {
    const tabBtn = /** @type {HTMLElement} */ (event.target);
    if (!tabBtn.matches("[role='tab']") || !["ArrowLeft", "ArrowRight", "Home", "End"].includes(event.key)) return;
    event.preventDefault();
    const i = TABS.findIndex((x) => x.id === tab);
    const next = event.key === "Home" ? 0 : event.key === "End" ? TABS.length - 1 : (i + (event.key === "ArrowRight" ? 1 : -1) + TABS.length) % TABS.length;
    tab = TABS[next].id;
    renderDetail();
    /** @type {HTMLElement | null} */ (detailPane.querySelector(`[data-tab="${tab}"]`))?.focus();
  });

  root.querySelector("[data-action='new']")?.addEventListener("click", () => toast("Custom theories come later. Plover and Lapwing are built in."));

  renderList();
  renderDetail();
  return store.subscribe((changed) => {
    if (changed.includes("theory")) { renderList(); renderDetail(); }
    else if (changed.includes("keymaps")) renderDetail();
  });
}
