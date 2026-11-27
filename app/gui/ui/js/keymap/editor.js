// @ts-check
// Keymap editor: one board, the one for the machine in use. Keyboard shows
// the QWERTY keyboard, steno machines show the split steno board. Pick a key,
// then pick the steno key it sends in the ribbon under the board. The other way
// works too: with no key picked, a steno key in the ribbon picks the key that sends it.
// "Test keys" lights keys as they are pressed.

import * as store from "../core/state.js";
import * as actions from "../core/actions.js";
import { esc } from "../core/dom.js";
import { icon } from "../core/icons.js";
import { toast } from "../core/toast.js";
import { formatKeys } from "../steno/keys.js";
import { LAYOUTS, legendAt } from "./board.js";
import * as km from "./profiles.js";

/** @typedef {import("./profiles.js").ProfileId} ProfileId */

const MACHINES = /** @type {Record<string, string>} */ ({ "plover-hid": "Plover HID", "gemini-pr": "Gemini PR", keyboard: "Keyboard" });

/** Keys that move on the board: arrows and hjkl, as [dx, dy]. */
const MOVES = /** @type {Record<string, number[]>} */ ({
  ArrowLeft: [-1, 0], h: [-1, 0],
  ArrowRight: [1, 0], l: [1, 0],
  ArrowUp: [0, -1], k: [0, -1],
  ArrowDown: [0, 1], j: [0, 1],
});

/** Attributes that find a control again after a re-render. */
const FOCUSABLE = ["data-switch", "data-palette", "data-profile", "data-number", "data-layout", "data-action"];

/**
 * @param {HTMLElement} host
 * @param {{ profile?: string, key?: string }} [options]
 * @returns {() => void} cleanup
 */
export function mountKeymapEditor(host, options = {}) {
  /** @type {ProfileId} */
  let profileId = options.profile === "plover" || options.profile === "lapwing"
    ? options.profile
    : store.get().theory === "plover" ? "plover" : "lapwing";
  let selected = options.key && km.POSITIONS.has(options.key) ? options.key : "";
  /** The switch that holds the board's one tab stop. */
  let cursor = "";
  let protocol = store.get().settings.machine.protocol;
  let testing = false;
  /** Physical keys held now, and every position pressed in this chord. */
  const held = new Set();
  const chord = new Set();
  /** Positions the running machine reports held (keyboard hook, Gemini PR, Plover HID). */
  let machineHeld = new Set();
  let lastChord = "";

  const onKeyboard = () => protocol === "keyboard";
  const switches = () => /** @type {SVGGElement[]} */ ([...host.querySelectorAll("[data-board] [data-key-id]")]);

  function render() {
    const profile = km.getProfile(profileId);
    const s = store.get();
    const layout = s.settings.input.physicalLayout;
    const keyboard = onKeyboard();
    const machine = MACHINES[protocol] ?? protocol;
    const name = km.PROFILE_NAMES[profileId];
    const numberMode = km.numberKeyMode(profile);
    const remaps = km.remapCount(profile);

    /** @param {"bar" | "s1"} mode @param {string} label */
    const numberOption = (mode, label) => {
      const tabStop = numberMode === mode || (mode === "bar" && numberMode !== "s1");
      return `<button type="button" role="radio" class="segmented__opt" data-number="${mode}" aria-checked="${numberMode === mode}" tabindex="${tabStop ? 0 : -1}">${label}</button>`;
    };

    // Keyboard mode shows the system layout picker; steno machines need no extra bar.
    const toolbar = keyboard
      ? `<div class="keymap__toolbar"><label class="keymap__label" for="km-layout">Key labels</label>
          <div class="select-wrap">
            <select id="km-layout" class="select" data-layout aria-describedby="km-layout-help">
              ${Object.entries(LAYOUTS).map(([id, l]) => `<option value="${id}" ${id === layout ? "selected" : ""}>${esc(l.name)}</option>`).join("")}
            </select>${icon("chevronDown", { size: 14, className: "select-wrap__chev" })}
          </div>
          <small id="km-layout-help" class="keymap__caption">Match your system's layout. Steno follows key positions.</small></div>`
      : "";

    host.innerHTML = `
      <div class="keymap">
        <div class="keymap__machine">
          ${icon(keyboard ? "keyboard" : "machine", { size: 18 })}
          <div class="keymap__machine-text"><strong>${esc(machine)}</strong>
            <small>${keyboard ? "Your keyboard types steno." : "A steno machine types steno."}</small></div>
          <button type="button" class="btn btn--ghost btn--sm" data-action="machine">Change machine</button>
        </div>

        <div class="keymap__profiles">
          <div class="segmented" role="radiogroup" aria-label="Keymap profile">
            ${["plover", "lapwing"].map((id) => `
              <button type="button" role="radio" class="segmented__opt" data-profile="${id}" aria-checked="${id === profileId}" tabindex="${id === profileId ? 0 : -1}">
                ${km.PROFILE_NAMES[/** @type {ProfileId} */ (id)]}${id === s.theory ? `<span class="segmented__dot" title="Active theory" aria-label="(active theory)"></span>` : ""}
              </button>`).join("")}
          </div>
          <span class="keymap__caption">${profileId === s.theory ? "Used now, by the active theory." : `Used when ${name} is the active theory.`}</span>
          <button type="button" class="btn btn--ghost btn--sm keymap__reset" data-action="reset" title="Restore the ${name} defaults">${icon("undo", { size: 14 })}<span>Reset keymap</span></button>
        </div>

        <div class="setting setting--stack keymap__number">
          <div class="setting__text"><span id="km-num-label">Number key (#)</span><small>${km.numberKeyText(profile)}</small></div>
          <div class="segmented" role="radiogroup" aria-labelledby="km-num-label">
            ${numberOption("bar", "Number row")}${numberOption("s1", "Upper S key")}
          </div>
        </div>

        ${toolbar}

        <div class="keymap__board-frame${testing ? " is-testing" : ""}">
          <div class="keymap__frame-head">
            <span class="eyebrow">${name} ${keyboard ? "keyboard" : "board"}</span>
            ${remaps ? `<span class="pill pill--warn">${remaps} remapped</span>` : ""}
            <button type="button" class="btn btn--sm keymap__test-btn${testing ? " btn--primary" : ""}" data-action="test" aria-pressed="${testing}">
              ${icon("keyboard", { size: 14 })}<span>${testing ? "Stop testing" : "Test keys"}</span></button>
          </div>
          <div class="keymap__board" data-board>${keyboard
            ? km.keyboardSvg(profile, layout, selected)
            : km.boardSvg(profile, { interactive: true, selected })}</div>
          <div class="keymap__assign">${renderAssign(profile, keyboard, layout, machine)}</div>
        </div>
      </div>`;

    // One tab stop on the board. Arrows and hjkl move it.
    const keys = switches();
    let stop = keys.find((g) => g.dataset.switch === cursor && (!selected || g.dataset.keyId === selected));
    stop ??= keys.find((g) => g.dataset.keyId === selected) ?? keys[0];
    cursor = stop?.dataset.switch ?? "";
    stop?.setAttribute("tabindex", "0");
    paintPressed();
  }

  /**
   * The line under the board: the hint, the ribbon, or the test's stroke.
   * @param {import("./profiles.js").KeymapProfile} profile
   * @param {boolean} keyboard
   * @param {string} layout
   * @param {string} machine
   */
  function renderAssign(profile, keyboard, layout, machine) {
    if (testing) {
      const waiting = keyboard ? "Press keys together, then release. Esc stops." : `Press keys on your ${esc(machine)} machine. Esc stops.`;
      return `<p class="keymap__test" aria-live="polite">${lastChord ? strokeHtml() : waiting}</p>`;
    }
    if (!selected) {
      return `<p class="keymap__hint" aria-live="polite">Select a key on the ${keyboard ? "keyboard" : "board"}, or a steno key here to find the key that sends it.</p>
      <div class="palette" role="toolbar" aria-label="Find the key that sends">
        ${km.STENO_KEYS.map((key, i) => {
          const found = senders(profile, key).length > 0;
          return `<button type="button" class="palette-key${found ? "" : " is-unused"}" data-palette="${esc(key)}"
            title="${found ? `Find the key that sends ${esc(key)}` : `No key sends ${esc(key)}`}" tabindex="${i ? -1 : 0}">${esc(key)}</button>`;
        }).join("")}
      </div>`;
    }
    const sent = km.pressedKey(profile, selected);
    const own = km.ownKey(/** @type {km.Position} */ (km.POSITIONS.get(selected)));
    const choices = km.choicesFor(selected);
    const tabStop = choices.includes(sent) ? sent : choices[0];
    const printed = keyboard ? legendAt(layout, selected) : "";
    const row = selected === "numberBar";
    const none = keyboard && row ? "Send nothing. The number keys type as usual." : "Send nothing";
    return `<p class="keymap__hint" aria-live="polite">
        ${printed ? `<kbd>${esc(printed)}</kbd> ` : ""}<strong>${esc(km.positionName(selected))}</strong> sends <strong>${esc(sent || "nothing")}</strong>${keyboard && row ? ". The whole row is one key." : ""}</p>
      <div class="palette${row ? " palette--short" : ""}" role="toolbar" aria-label="Steno key to send">
        ${choices.map((key) => `<button type="button" class="palette-key${key === sent ? " is-on" : ""}${key === own ? " is-own" : ""}" data-palette="${esc(key)}"
          title="${key === "" ? none : key === own ? "This key's default" : `Send ${esc(key)}`}"
          aria-pressed="${key === sent}" tabindex="${key === tabStop ? 0 : -1}">${key === "" ? "None" : esc(key)}</button>`).join("")}
      </div>`;
  }

  /**
   * The positions that send a steno key, shown ones first.
   * @param {import("./profiles.js").KeymapProfile} profile @param {string} key
   */
  const senders = (profile, key) => [...km.POSITIONS.keys()]
    .filter((id) => km.pressedKey(profile, id) === key)
    .sort((a, b) => Number(km.isHidden(profile, a)) - Number(km.isHidden(profile, b)));

  const strokeHtml = () => `Stroke: <code class="keymap__chord">${esc(lastChord)}</code>`;

  /** Re-render, then put focus and the ribbon's scroll back. */
  function rerender() {
    const active = /** @type {HTMLElement | null} */ (document.activeElement);
    const sel = active && host.contains(active) ? selectorFor(active) : "";
    const scrolled = host.querySelector(".palette")?.scrollLeft ?? 0;
    render();
    if (sel) focusOn(sel);
    const ribbon = /** @type {HTMLElement | null} */ (host.querySelector(".palette"));
    const on = /** @type {HTMLElement | null} */ (ribbon?.querySelector(".is-on"));
    if (!ribbon) return;
    ribbon.scrollLeft = scrolled;
    if (on && (on.offsetLeft < ribbon.scrollLeft || on.offsetLeft + on.offsetWidth > ribbon.scrollLeft + ribbon.clientWidth)) {
      ribbon.scrollLeft = on.offsetLeft - ribbon.clientWidth / 2;
    }
  }

  /** @param {string} sel */
  const focusOn = (sel) => /** @type {HTMLElement | SVGElement | null} */ (host.querySelector(sel))?.focus();
  const focusBoard = () => focusOn(`[data-switch="${CSS.escape(cursor)}"]`);

  /** @param {Element} el */
  function selectorFor(el) {
    for (const a of FOCUSABLE) {
      const v = el.getAttribute(a);
      if (v !== null) return `[${a}="${CSS.escape(v)}"]`;
    }
    return "";
  }

  function deselect() {
    selected = "";
    rerender();
    focusBoard();
  }

  /** @param {HTMLElement | SVGElement} key */
  function moveTo(key) {
    cursor = key.dataset.switch ?? "";
    for (const g of switches()) g.setAttribute("tabindex", g === key ? "0" : "-1");
    key.focus();
    // With the ribbon open, it follows the key.
    if (selected && selected !== key.dataset.keyId) {
      selected = key.dataset.keyId ?? "";
      rerender();
    }
  }

  /**
   * The closest key in a direction: along the row, or in the next row.
   * @param {Element} from @param {number} dx @param {number} dy
   */
  function neighbour(from, dx, dy) {
    const centre = (/** @type {Element} */ g) => {
      const cap = /** @type {SVGGraphicsElement | null} */ (g.querySelector("rect, path"));
      if (!cap) return { x: 0, y: 0 };
      if (typeof cap.getBBox === "function") {
        const b = cap.getBBox();
        return { x: b.x + b.width / 2, y: b.y + b.height / 2 };
      }
      const num = (/** @type {string} */ a) => Number(cap.getAttribute(a));
      return { x: num("x") + num("width") / 2, y: num("y") + num("height") / 2 };
    };
    const at = centre(from);
    let best = null;
    let bestScore = Infinity;
    for (const g of switches()) {
      const to = centre(g);
      const ahead = (to.x - at.x) * dx + (to.y - at.y) * dy;
      const aside = dx ? Math.abs(to.y - at.y) : Math.abs(to.x - at.x);
      if (ahead <= 1 || (dx && aside > 4)) continue;
      const score = ahead * 1000 + aside;
      if (score < bestScore) {
        best = g;
        bestScore = score;
      }
    }
    return best;
  }

  host.addEventListener("click", (event) => {
    const t = /** @type {HTMLElement} */ (event.target);
    // Only look inside the editor: the app canvas has data-* attributes too.
    const within = (/** @type {string} */ sel) => {
      const found = /** @type {HTMLElement | null} */ (t.closest(sel));
      return found && host.contains(found) ? found : null;
    };
    const key = within("[data-key-id]");
    if (key) {
      if (testing) setTesting(false);
      cursor = key.dataset.switch ?? "";
      const id = key.dataset.keyId ?? "";
      selected = selected === id ? "" : id;
      rerender();
      return focusBoard();
    }
    const pal = within("[data-palette]");
    if (pal && selected) {
      km.assignKey(profileId, selected, pal.dataset.palette ?? "");
      // Picked with Enter: back to the board, ready for the next key.
      if (event.detail === 0) focusBoard();
      return;
    }
    // No key picked: the steno key picks the key that sends it.
    if (pal) {
      const key = pal.dataset.palette ?? "";
      const id = senders(km.getProfile(profileId), key)[0];
      if (!id) return toast(`No key sends ${key}. Select a key on the board to give it ${key}.`);
      selected = id;
      cursor = "";
      rerender();
      return focusBoard();
    }
    const prof = within("[data-profile]");
    if (prof?.dataset.profile) {
      profileId = /** @type {ProfileId} */ (prof.dataset.profile);
      selected = "";
      lastChord = "";
      return rerender();
    }
    const num = within("[data-number]");
    if (num?.dataset.number) return km.setNumberKey(profileId, /** @type {"bar" | "s1"} */ (num.dataset.number));
    switch (within("[data-action]")?.dataset.action) {
      case "reset": {
        const id = profileId;
        const before = km.getProfile(id);
        selected = "";
        km.replaceProfile(id, km.PROFILE_DEFAULTS[id]);
        rerender();
        toast(`${km.PROFILE_NAMES[id]} keymap reset`, { action: { label: "Undo", run: () => km.replaceProfile(id, before) } });
        break;
      }
      case "machine":
        actions.navigate("settings", { category: "machine" });
        break;
      case "test":
        setTesting(!testing);
        break;
    }
  });

  host.addEventListener("change", (event) => {
    const t = /** @type {HTMLSelectElement} */ (event.target);
    if (t.matches?.("[data-layout]")) store.update((s) => { s.settings.input.physicalLayout = t.value; });
  });

  host.addEventListener("keydown", (event) => {
    if (event.ctrlKey || event.metaKey || event.altKey) return;
    const t = /** @type {HTMLElement} */ (event.target);
    if (event.key === "Escape" && selected && !t.matches?.("select")) {
      event.preventDefault();
      event.stopPropagation();
      return deselect();
    }
    if (t.matches?.("[data-key-id]")) {
      if (event.key === "Enter" || event.key === " ") {
        event.preventDefault();
        cursor = t.dataset.switch ?? "";
        selected = t.dataset.keyId ?? "";
        rerender();
        return focusOn('.palette-key[tabindex="0"]');
      }
      const move = MOVES[event.key];
      if (move) {
        event.preventDefault();
        const next = neighbour(t, move[0], move[1]);
        if (next) moveTo(next);
      }
      return;
    }
    if (t.matches?.("[data-palette]")) {
      const keys = /** @type {HTMLElement[]} */ ([...host.querySelectorAll("[data-palette]")]);
      const at = keys.indexOf(t);
      const dx = MOVES[event.key]?.[0];
      const to = event.key === "Home" ? 0 : event.key === "End" ? keys.length - 1 : dx ? (at + dx + keys.length) % keys.length : -1;
      if (to < 0) return;
      event.preventDefault();
      keys.forEach((k, i) => k.setAttribute("tabindex", i === to ? "0" : "-1"));
      keys[to].focus();
      return;
    }
    // Radio groups: arrows change the choice.
    if (t.matches?.("[role='radio']") && ["ArrowLeft", "ArrowRight", "ArrowUp", "ArrowDown"].includes(event.key)) {
      event.preventDefault();
      const group = /** @type {HTMLElement[]} */ ([...(t.parentElement?.querySelectorAll("[role='radio']") ?? [])]);
      const dir = event.key === "ArrowLeft" || event.key === "ArrowUp" ? -1 : 1;
      const next = group[(group.indexOf(t) + dir + group.length) % group.length];
      const sel = selectorFor(next);
      next.click();
      focusOn(sel);
    }
  });

  // ---------- test mode ----------

  /** @param {boolean} on */
  function setTesting(on) {
    testing = on;
    held.clear();
    chord.clear();
    machineHeld = new Set();
    lastChord = "";
    if (on) {
      selected = "";
      document.addEventListener("keydown", onTestKey, true);
      document.addEventListener("keyup", onTestKey, true);
      window.addEventListener("blur", stopTesting);
      window.addEventListener("steno-input-keys", onMachineKeys);
      window.addEventListener("steno-input-stroke", onMachineStroke);
    } else {
      document.removeEventListener("keydown", onTestKey, true);
      document.removeEventListener("keyup", onTestKey, true);
      window.removeEventListener("blur", stopTesting);
      window.removeEventListener("steno-input-keys", onMachineKeys);
      window.removeEventListener("steno-input-stroke", onMachineStroke);
    }
    rerender();
  }
  const stopTesting = () => { if (testing) setTesting(false); };

  /** @param {KeyboardEvent} event */
  function onTestKey(event) {
    if (event.key === "Escape") {
      event.preventDefault();
      event.stopPropagation();
      if (event.type === "keydown") setTesting(false);
      return;
    }
    // Let Tab and modifier shortcuts through so the user is never trapped.
    if (event.key === "Tab" || event.ctrlKey || event.metaKey || event.altKey) return;
    // Swallowed for both machines: typed output (a space) would press "Stop testing".
    event.preventDefault();
    event.stopPropagation();
    if (!onKeyboard()) return;
    const code = event.code;
    if (event.type === "keydown") {
      if (event.repeat) return;
      held.add(code);
      const pos = km.positionForCode(code);
      if (pos) chord.add(pos);
    } else {
      held.delete(code);
      if (held.size === 0 && chord.size) {
        showChord([...chord]);
        chord.clear();
      }
    }
    paintPressed();
  }

  /** @param {string[]} positions */
  function showChord(positions) {
    const profile = km.getProfile(profileId);
    const keys = new Set(positions.map((id) => km.pressedKey(profile, id)).filter(Boolean));
    lastChord = keys.size ? formatKeys(keys) : "(nothing)";
    const out = host.querySelector(".keymap__test");
    if (out) out.innerHTML = strokeHtml();
  }

  // The machine's own events: a running keyboard hook swallows keys before
  // this page sees them, and a hardware machine never reaches the page at all.
  // The stroke is shown with the keymap on screen, which may not be the active one.
  /** @param {Event} event */
  function onMachineKeys(event) {
    machineHeld = new Set(/** @type {CustomEvent} */ (event).detail?.positions ?? []);
    paintPressed();
  }
  /** @param {Event} event */
  function onMachineStroke(event) {
    machineHeld = new Set();
    showChord(/** @type {CustomEvent} */ (event).detail?.positions ?? []);
    paintPressed();
  }

  /** Light the held keys without re-rendering. */
  function paintPressed() {
    for (const g of switches()) {
      g.classList.toggle("is-pressed", held.has(g.dataset.switch) || machineHeld.has(g.dataset.keyId));
    }
  }

  render();
  const unsubscribe = store.subscribe((changed) => {
    if (!changed.some((k) => k === "theory" || k === "keymaps" || k === "settings")) return;
    const now = store.get().settings.machine.protocol;
    if (now !== protocol) {
      protocol = now;
      stopTesting();
    }
    rerender();
  });
  return () => {
    unsubscribe();
    stopTesting();
  };
}
