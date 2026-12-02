// @ts-check
// The saved half of the store. Settings live in SQLite on the Rust side
// (backend/src/settings.rs has the schema and the defaults); this file only
// says where each one sits in the UI state. In a browser preview there is no
// Rust side, so nothing is saved and state.js's own defaults are used.

import { invoke, inTauri } from "./tauri.js";
import { toast } from "./toast.js";

/** Where the UI kept everything before SQLite. Read once, never written. */
const LEGACY_KEY = "ploverrs.ui.v1";

/** zone, key, path in the UI state. @type {[string, string, string][]} */
const FIELDS = [
  ["app.startup", "launch_at_login", "settings.startup.launchAtLogin"],
  ["app.startup", "engine_on_launch", "settings.startup.engineOnLaunch"],
  ["app.startup", "startup_behavior", "settings.startup.startupBehavior"],
  ["app.startup", "landing", "settings.startup.landing"],
  ["app.startup", "app_mode", "settings.startup.appMode"],
  ["app.startup", "close_action", "settings.startup.closeAction"],
  ["app.startup", "tray_click", "settings.startup.trayClick"],
  ["app.startup", "console_exit", "settings.startup.consoleExit"],
  ["app.steno_input", "protocol", "settings.machine.protocol"],
  ["app.steno_input", "serial_port", "settings.machine.port"],
  ["app.steno_input", "baud", "settings.machine.baud"],
  ["app.steno_input", "arpeggiate", "settings.machine.arpeggiate"],
  ["app.steno_input", "physical_layout", "settings.input.physicalLayout"],
  ["app.steno_input", "hold_layer", "settings.engine.holdLayer"],
  ["app.steno_input", "hold_repeat_delay", "settings.engine.holdRepeatDelay"],
  ["app.steno_engine", "space_placement", "settings.engine.spacePlacement"],
  ["app.steno_engine", "undo_levels", "settings.engine.undoLevels"],
  ["app.steno_engine", "start_attached", "settings.engine.startAttached"],
  ["app.steno_engine", "start_capitalized", "settings.engine.startCapitalized"],
  ["app.steno_theory", "theory", "theory"],
  .../** @type {[string, string, string][]} */ (["plover", "lapwing"].flatMap((id) => [
    [`app.keys_${id}`, "has_number_bar", `keymaps.${id}.hasNumberBar`],
    [`app.keys_${id}`, "hide_left_star", `keymaps.${id}.hideLeftStar`],
    [`app.keys_${id}`, "hide_right_star", `keymaps.${id}.hideRightStar`],
    [`app.keys_${id}`, "idle_labels", `keymaps.${id}.idleLabels`],
    [`app.keys_${id}`, "key_map", `keymaps.${id}.keyMap`],
  ])),
  ["app.theme", "theme", "settings.appearance.theme"],
  ["app.theme", "accent", "settings.appearance.accent"],
  ["app.theme", "scale", "settings.appearance.scale"],
  ["app.theme", "compact", "settings.appearance.compact"],
  ["app.view", "rail_order", "settings.appearance.railOrder"],
  ["app.view", "last_view", "view"],
  ["app.view", "pinned", "pinned"],
  ["app.view", "home_tiles", "shortcuts"],
  ["app.view", "split", "split"],
  ["app.view", "search_mode", "searchMode"],
  ["app.view", "search_exact_case", "searchExactCase"],
  ["app.shortcuts", "toggle_engine", "settings.shortcuts.toggleEngine"],
  ["app.shortcuts", "quick_search", "settings.shortcuts.quickSearch"],
  ["app.shortcuts", "quick_add", "settings.shortcuts.quickAdd"],
  ["app.tape", "show_output", "settings.tape.showOutput"],
  ["app.tape", "colors", "settings.tape.colors"],
  ["app.tape", "gaps", "settings.tape.gaps"],
  ["app.tape", "idle_keys", "settings.tape.idleKeys"],
  ["app.tape", "text_size", "settings.tape.textSize"],
  ["app.tape", "font", "settings.tape.font"],
  ["app.tape", "key_colors", "settings.tape.keyColors"],
  ["app.log", "enabled", "settings.logging.enabled"],
  ["app.log", "path", "settings.logging.path"],
  ["app.log", "retention", "settings.logging.retention"],
  ["app.view", "editor_auto_save", "settings.logging.editorAutoSave"],
  ["app.view", "editor_require_both", "settings.logging.editorRequireBoth"],
];

/** @typedef {Record<string, Record<string, any>>} Zones */
/** @typedef {{ values: Zones, defaults: Zones, error: string, notes: string[] }} Saved */

/** @param {any} object @param {string} path */
const read = (object, path) => path.split(".").reduce((value, part) => value?.[part], object);

/**
 * Copies saved values onto a UI state (or any object of the same shape).
 * Paths the target doesn't have are skipped.
 * @param {any} target
 * @param {Zones} zones
 */
export function apply(target, zones) {
  for (const [zone, key, path] of FIELDS) {
    const value = zones[zone]?.[key];
    const parts = path.split(".");
    const last = /** @type {string} */ (parts.pop());
    const parent = read({ root: target }, ["root", ...parts].join("."));
    if (value !== undefined && parent && last in parent) parent[last] = JSON.parse(JSON.stringify(value));
  }
}

/**
 * Reads the settings at start-up, first moving over what localStorage held
 * if that hasn't happened yet. Null in a browser preview.
 * @returns {Promise<Saved | null>}
 */
export async function loadSaved() {
  if (!inTauri) return null;
  try {
    /** @type {Saved} */
    let saved = JSON.parse(String(await invoke("settings_get_all")));
    const legacy = !saved.error && saved.values["app.meta"]?.imported_ui !== true ? legacyPatch() : null;
    // None at this page address is not "none": see Store::import_ui.
    if (legacy) {
      try {
        saved = { ...JSON.parse(String(await invoke("settings_import", { patch: JSON.stringify(legacy) }))), notes: saved.notes };
      } catch (error) {
        toast(`Could not move your earlier settings over: ${error}`, { tone: "error", ms: 10000 });
      }
    }
    if (saved.error) toast(saved.error, { tone: "error", ms: 12000 });
    for (const note of saved.notes) toast(note, { ms: 8000 });
    return saved;
  } catch (error) {
    toast(`Could not load settings: ${error}`, { tone: "error", ms: 12000 });
    return null;
  }
}

function legacyPatch() {
  /** @type {any} */
  let old;
  try {
    old = JSON.parse(localStorage.getItem(LEGACY_KEY) ?? "null");
  } catch {
    return null; // unreadable: there is nothing to move
  }
  if (!old || typeof old !== "object") return null;
  const patch = /** @type {Zones} */ ({});
  for (const [zone, key, path] of FIELDS) {
    const value = read(old, path);
    if (value !== undefined) (patch[zone] ??= {})[key] = value;
  }
  return patch;
}

/**
 * Saves what differs between two states, as one transaction.
 * @param {any} before
 * @param {any} after
 */
export function saveChanges(before, after) {
  if (!inTauri) return;
  const patch = /** @type {Zones} */ ({});
  let any = false;
  for (const [zone, key, path] of FIELDS) {
    const value = read(after, path);
    if (value === undefined || JSON.stringify(value) === JSON.stringify(read(before, path))) continue;
    (patch[zone] ??= {})[key] = value;
    any = true;
  }
  if (!any) return;
  invoke("settings_save", { patch: JSON.stringify(patch) }).catch((error) => toast(`Not saved: ${error}`, { tone: "error", ms: 8000 }));
}
