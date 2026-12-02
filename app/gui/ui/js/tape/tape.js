// @ts-check
// Paper tape window (tape.html). One line per stroke: the keys in steno-order
// columns, then the raw output (the dictionary entry as written, or the steno
// itself when nothing matched). An undo strikes out the lines of the strokes
// it took back, as Rust reports them (`undid`). Settings > Paper tape (the
// Paper Tape screen) picks key colours, gaps and whether the output shows.

import * as store from "../core/state.js";
import { apply as applySaved } from "../core/settings-store.js";
import { apply as applyAppearance, firstScreenDrawn } from "../shell/appearance.js";
import { icon } from "../core/icons.js";
import { inTauri, invoke, listen } from "../core/tauri.js";
import { KEYS, SIZES, applyText, describeStroke, drawKeys } from "./keys.js";
import { shortcutHtml } from "../core/keycaps.js";
import { openMenu } from "../core/popover.js";
import { toast } from "../core/toast.js";

/** @typedef {{ type: string, count?: number, text?: string, combo?: string }} Output */
/** @typedef {{ id: number, outline: string, tape?: string, english: string | null, undid: number[] | null, output: Output[], error: string, running: boolean }} Translated */

const MAX_LINES = 1000;

const list = /** @type {HTMLOListElement} */ (document.querySelector(".tape-lines"));
const head = /** @type {HTMLElement} */ (document.querySelector(".tape-head"));
const pin = /** @type {HTMLButtonElement} */ (document.querySelector("[data-action='pin']"));
let look = store.get().settings.tape;

/** Draws the header and every line's keys again, and shows or hides the output. */
function restyle() {
  document.body.classList.toggle("is-keys-only", !look.showOutput);
  applyText(document.body, look);
  head.title = look.showOutput ? "" : "Right-click for tape settings";
  drawKeys(head, KEYS, { ...look, idleKeys: "blank" });
  for (const keys of list.querySelectorAll(".tape-cols")) drawKeys(/** @type {HTMLElement} */ (keys), /** @type {HTMLElement} */ (keys).dataset.tape ?? "", look);
  fit();
}

/** Whether the window was last fitted to the keys; null before the first time. @type {boolean | null} */
let fitted = null;

/**
 * Output off: the window is only as wide as the keys and the pin (Rust's
 * tape_fit holds it there). Output back on: the usual width, once; after
 * that the user's own size stays.
 */
function fit() {
  const keysOnly = !look.showOutput;
  if (!inTauri || (!keysOnly && fitted !== true)) {
    fitted = keysOnly;
    return;
  }
  fitted = keysOnly;
  if (!keysOnly) {
    lastFit = Date.now();
    invoke("tape_fit", { keysOnly, width: 0 }).catch((e) => console.warn("[tape] could not fit the window:", e));
    return;
  }
  checks = 0;
  askWidth();
}

/** How wide the page must be: the header's keys with --tape-edge each side, or the top bar if wider. */
function neededWidth() {
  const top = /** @type {HTMLElement} */ (document.querySelector(".tape-top"));
  const topWidth = [...top.children].reduce((sum, b) => sum + /** @type {HTMLElement} */ (b).offsetWidth, 0) + 48; // room to drag by
  return Math.ceil(Math.max(head.getBoundingClientRect().width, topWidth));
}

/**
 * What the window takes from the width asked for: the page comes out that
 * much narrower (the frameless window's edges, display scaling), which cut
 * off Z. Learned by measuring the page, not guessed.
 */
let loss = 0;
/** The width last asked for. */
let asked = 0;
/** Corrections since the last fit, so a window that never settles stops. */
let checks = 0;

function askWidth() {
  lastFit = Date.now();
  asked = neededWidth() + loss;
  invoke("tape_fit", { keysOnly: true, width: asked })
    .then(() => setTimeout(check, 150)) // also when the size did not change, so no resize came
    .catch((e) => console.warn("[tape] could not fit the window:", e));
}

/**
 * Compares the page with the header: too narrow cuts keys off, too wide
 * leaves room. Then learns what the window took and asks again.
 */
function check() {
  if (fitted !== true || look.showOutput || checks >= 6) return;
  const page = document.documentElement.clientWidth;
  const off = neededWidth() - page;
  if (off <= 0 && off >= -1) return; // fits; a pixel spare beats a cut-off Z at odd scalings
  checks += 1;
  loss = Math.min(64, Math.max(0, asked - page));
  askWidth();
}
/** When the tape last resized itself, so that is not kept as the user's size. */
let lastFit = 0;
let keepTimer = 0;
window.addEventListener("resize", () => {
  setTimeout(check, 50);
  // The user's own resize: keep the size for next time, once they stop.
  window.clearTimeout(keepTimer);
  keepTimer = window.setTimeout(() => {
    if (!inTauri || Date.now() - lastFit < 1500) return;
    invoke("tape_keep_size", { keysOnly: !look.showOutput }).catch((e) => console.warn("[tape] could not keep the size:", e));
  }, 700);
});

// The header changed size (text size, font, gaps, a font that loaded late):
// fit to it. This fires after layout, so it measures the new size.
new ResizeObserver(() => {
  if (fitted !== true || look.showOutput) return;
  checks = 0;
  askWidth();
}).observe(head);
/** @type {HTMLElement} */ (document.querySelector("[data-action='clear']")).innerHTML = icon("trash", { size: 14 });
const lookButton = /** @type {HTMLButtonElement} */ (document.querySelector("[data-action='look']"));
lookButton.innerHTML = icon("settings", { size: 14 });

/** Saved names of the tape settings this menu changes. */
const SAVED = /** @type {const} */ ({ showOutput: "show_output", colors: "colors", gaps: "gaps", idleKeys: "idle_keys", textSize: "text_size", font: "font" });

/** The next text size up (1) or down (-1), or "" at the end. @param {number} step */
function nextSize(step) {
  return SIZES[SIZES.indexOf(look.textSize ?? store.SETTINGS_DEFAULTS.tape.textSize) + step] ?? "";
}
/** @param {number} step */
function stepSize(step) {
  const size = nextSize(step);
  if (size) setLook({ textSize: size });
}
// Ctrl+= / Ctrl+- / Ctrl+0: text size, as in a browser.
document.addEventListener("keydown", (event) => {
  if (!(event.ctrlKey || event.metaKey) || event.altKey) return;
  const step = { "=": 1, "+": 1, "-": -1, "_": -1 }[event.key];
  if (step) stepSize(step);
  else if (event.key === "0") setLook({ textSize: store.SETTINGS_DEFAULTS.tape.textSize });
  else return;
  event.preventDefault();
});

/**
 * Shows a change at once and saves it; the main window follows (settings_save).
 * @param {Partial<Record<keyof typeof SAVED, any>>} change
 */
function setLook(change) {
  const before = look;
  look = { ...look, ...change };
  restyle();
  const zone = Object.fromEntries(Object.entries(change).map(([k, v]) => [SAVED[/** @type {keyof typeof SAVED} */ (k)], v]));
  invoke("settings_save", { patch: JSON.stringify({ "app.tape": zone }) }).catch((e) => {
    console.warn("[tape] not saved:", e);
    look = before;
    restyle();
  });
}

/**
 * The tape's display settings, close at hand: from ⚙, or a right-click
 * anywhere (keys only has no ⚙). The rest are on the Paper Tape screen.
 * @param {HTMLElement} anchor
 */
function openLook(anchor) {
  if (anchor.getAttribute("aria-expanded") === "true") return;
  openMenu(anchor, [
    { label: "Show output", toggle: true, checked: look.showOutput, run: () => setLook({ showOutput: !look.showOutput }) },
    "separator",
    { label: "No key colours", checked: look.colors === "off", run: () => setLook({ colors: "off" }) },
    { label: "Colour by bank", checked: look.colors === "bank", run: () => setLook({ colors: "bank" }) },
    { label: "Custom colours", checked: look.colors === "custom", run: () => setLook({ colors: "custom" }) },
    "separator",
    { label: "Gaps between banks", toggle: true, checked: look.gaps, run: () => setLook({ gaps: !look.gaps }) },
    { label: `Larger text (${look.textSize}%)`, hint: "Ctrl+=", disabled: !nextSize(1), run: () => stepSize(1) },
    { label: "Smaller text", hint: "Ctrl+-", disabled: !nextSize(-1), run: () => stepSize(-1) },
    "separator",
    { label: "Faint unpressed keys", toggle: true, checked: look.idleKeys === "faint", run: () => setLook({ idleKeys: look.idleKeys === "faint" ? "blank" : "faint" }) },
    "separator",
    { label: "More tape settings…", icon: "external", run: () => { invoke("tape_settings").catch((e) => console.warn("[tape] could not open settings:", e)); } },
    "separator",
    { label: "Clear tape", icon: "trash", disabled: !list.childElementCount, run: clearTape },
  ], { label: "Tape settings", placement: anchor === lookButton ? "bottom-end" : "bottom-start" });
}
lookButton.addEventListener("click", () => openLook(lookButton));
document.addEventListener("contextmenu", (event) => {
  event.preventDefault();
  openLook(head);
});
pin.innerHTML = icon("pin", { size: 14 });
const closeButton = /** @type {HTMLButtonElement} */ (document.querySelector("[data-action='close']"));
closeButton.innerHTML = icon("close", { size: 14 });
closeButton.addEventListener("click", () => {
  if (inTauri) invoke("tape_hide").catch((e) => console.warn("[tape] could not hide:", e));
  else window.close();
});
restyle(); // after the icons: fit() measures the buttons

const BLINK_MIN_GAP_MS = 90;

/**
 * Briefly flashes a repeated command line's output (or keys when keys-only).
 * Throttled so a 30 Hz held repeat pulses visibly instead of freezing at frame 0.
 * @param {HTMLElement} line
 */
function blink(line) {
  const now = performance.now();
  const prev = Number(line.dataset.blinkAt ?? 0);
  if (now - prev < BLINK_MIN_GAP_MS) return;
  line.dataset.blinkAt = String(now);
  line.classList.remove("is-blink");
  void line.offsetWidth;
  line.classList.add("is-blink");
}

/** Strikes out those strokes' lines, newest first. @param {Set<string>} ids */
function strike(ids) {
  for (let line = list.lastElementChild; line && ids.size; line = line.previousElementSibling) {
    if (ids.delete(/** @type {HTMLElement} */ (line).dataset.id ?? "")) line.classList.add("is-undone");
  }
}

/** @param {Translated} t */
function add(t) {
  const desc = describeStroke(t);
  if (t.undid?.length) strike(new Set(t.undid.map(String)));
  const stuck = list.scrollHeight - list.scrollTop - list.clientHeight < 8;
  const last = /** @type {HTMLElement | null} */ (list.lastElementChild);
  if (desc.repeatKey && last && !last.classList.contains("is-undone") && last.dataset.repeatKey === desc.repeatKey) {
    last.dataset.id = String(t.id);
    blink(last);
    if (stuck) list.scrollTop = list.scrollHeight;
    return;
  }
  const line = document.createElement("li");
  line.className = `tape-line ${desc.kind}`.trim();
  line.dataset.id = String(t.id);
  if (desc.repeatKey) line.dataset.repeatKey = desc.repeatKey;
  line.title = desc.title;
  const keys = document.createElement("pre");
  keys.className = "tape-cols";
  keys.dataset.tape = t.tape ?? "";
  drawKeys(keys, keys.dataset.tape, look);
  const out = document.createElement("span");
  out.className = "tape-out";
  if (desc.shortcut) out.innerHTML = shortcutHtml(desc.shortcut);
  else out.textContent = desc.text;
  line.append(keys, out);
  list.append(line);
  while (list.childElementCount > MAX_LINES) list.firstElementChild?.remove();
  // Follow new strokes unless the user scrolled up to read.
  if (stuck) list.scrollTop = list.scrollHeight;
}

// Clear, with Undo: the cleared lines go back above any written since.
document.querySelector("[data-action='clear']")?.addEventListener("click", clearTape);
function clearTape() {
  const gone = [...list.children];
  if (!gone.length) return;
  list.replaceChildren();
  toast(`Cleared ${gone.length} line${gone.length === 1 ? "" : "s"}`, {
    action: {
      label: "Undo",
      run: () => {
        list.prepend(...gone);
        while (list.childElementCount > MAX_LINES) list.firstElementChild?.remove();
        restyle(); // the look may have changed meanwhile
        list.scrollTop = list.scrollHeight;
      },
    },
  });
}
pin.addEventListener("click", async () => {
  const on = pin.getAttribute("aria-pressed") !== "true";
  try {
    await invoke("tape_set_on_top", { on });
    pin.setAttribute("aria-pressed", String(on));
    pin.title = on ? "Tape stays on top. Click to unpin." : "Keep tape on top";
  } catch (e) {
    console.warn("[tape] pin failed:", e);
  }
});

// Same look as the main window. This window only reads settings, never writes.
applyAppearance();
firstScreenDrawn();
listen("settings:changed", (payload) => {
  try {
    /** @type {any} */
    const next = { settings: { appearance: { ...store.SETTINGS_DEFAULTS.appearance }, tape: { ...store.SETTINGS_DEFAULTS.tape } } };
    applySaved(next, JSON.parse(String(payload)).values);
    applyAppearance(next.settings.appearance);
    look = next.settings.tape;
    restyle();
  } catch (e) {
    console.warn("[tape] bad settings event:", e);
  }
});

listen("engine:translated", (payload) => {
  try {
    add(JSON.parse(String(payload)));
  } catch (e) {
    console.warn("[tape] bad stroke event:", e);
  }
});

// Browser preview: no engine, so show a few sample strokes.
if (!inTauri) {
  const tape = (/** @type {number[]} */ keys) => [...KEYS].map((k, i) => keys.includes(i) ? k : " ").join("");
  /** @type {[string, number[], string | null, Output[]][]} */
  const samples = [
    ["KAT", [3, 8, 19], "cat", [{ type: "text", text: " cat" }]],
    ["-S", [20], "{^s}", [{ type: "text", text: "s" }]],
    ["TP-PL", [2, 4, 15, 17], "{.}", [{ type: "text", text: "." }]],
    ["STKPWHR", [1, 2, 3, 4, 5, 6, 7], null, [{ type: "text", text: " STKPWHR" }]],
    ["*", [10], null, [{ type: "backspace", count: 8 }]],
    ["KPA*L", [3, 4, 8, 10, 17], "{-|}", []],
    ["HRAOBG", [6, 7, 8, 9, 16, 18], "look", [{ type: "text", text: " Look" }]],
    ["#TPH-RB", [0, 2, 4, 6, 14, 16], "{#Control_L(Left)}{^}", [{ type: "combo", combo: "Control_L(Left)" }]],
  ];
  samples.forEach(([outline, keys, english, output], i) =>
    add({ id: i + 1, outline, tape: tape(keys), english, undid: outline === "*" ? [i] : null, output, error: "", running: true }));
}
