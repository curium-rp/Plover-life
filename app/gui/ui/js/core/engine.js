// @ts-check
// Translator bridge. Turns the Rust engine's events into store updates and
// window events (which theory and options it runs is the control center's
// job, see control.js):
//   steno-engine-translated  { id, outline, english, output: [...], error }
// Plover commands from dictionaries (`{PLOVER:LOOKUP}`...) open the matching
// view. In a plain browser preview there is no engine: nothing here runs.

import * as store from "./state.js";
import { invoke, inTauri, listen } from "./tauri.js";
import { toast } from "./toast.js";

/**
 * @typedef {{ theory: string, state: "idle" | "loading" | "ready" | "failed", running: boolean,
 *   entries: number, dictionaries: string[], problems: string[], error: string, folder: string, loadMs: number, revision: number }} EngineStatus
 * @typedef {{ type: "text", text: string } | { type: "backspace", count: number }
 *   | { type: "combo", combo: string } | { type: "command", command: string }} EngineOutput
 * @typedef {{ id: number, outline: string, english: string | null, output: EngineOutput[], error: string, running: boolean }} Translated
 */

/** @type {Translated | null} */
let last = null;
let started = false;
/** Set by a reload, so the next ready status confirms it. */
let reloading = false;
let lastError = "";

/** What the last stroke wrote, or null. */
export const getLastTranslation = () => last;

/** @param {unknown} payload */
const parse = (payload) => {
  try { return JSON.parse(String(payload)); } catch { return null; }
};

/** @param {EngineStatus | null} status */
function applyStatus(status) {
  if (!status) return;
  const info = {
    state: status.state, entries: status.entries, dictionaries: status.dictionaries,
    problems: status.problems, error: status.error, loadMs: status.loadMs, revision: status.revision,
  };
  const s = store.get();
  const changed = JSON.stringify(s.engineInfo) !== JSON.stringify(info);
  // The switch follows Rust and never sends back what it heard: an echo of
  // an on and an off would chase each other for good.
  const runningChanged = s.engineOn !== status.running;
  if (changed || runningChanged) {
    store.update((draft) => {
      draft.engineInfo = info;
      if (runningChanged) draft.engineOn = status.running;
    });
  }
  if (status.state === "failed" && status.error && status.error !== lastError) {
    toast(status.error, { tone: "error", ms: 8000 });
  }
  lastError = status.state === "failed" ? status.error : "";
  if (reloading && status.state !== "loading") {
    reloading = false;
    if (status.state === "ready") toast(`Reloaded ${status.dictionaries.length} dictionaries`, { tone: "success" });
  }
}

/** Plover commands that need the window. @param {string} command */
function runCommand(command) {
  const name = command.split(":")[0].toUpperCase();
  const go = (/** @type {string} */ view) => window.dispatchEvent(new CustomEvent("steno-engine-navigate", { detail: view }));
  switch (name) {
    case "LOOKUP": case "SUGGESTIONS": go("search"); break;
    case "CONFIGURE": go("settings"); break;
    case "ADD_TRANSLATION": go("dictionaries"); break;
  }
}

/** Loads the active theory's dictionaries again. Resolves false outside the app. */
export function reloadEngine() {
  if (!inTauri) return Promise.resolve(false);
  reloading = true;
  return invoke("engine_reload")
    .then((s) => { applyStatus(parse(s)); return true; })
    .catch((error) => { reloading = false; toast(String(error), { tone: "error" }); return true; });
}

/** Called once by app.js. Resolves when it hears the engine. */
export async function startEngine() {
  if (!inTauri || started) return;
  started = true;
  await Promise.all([
    listen("engine:status", (payload) => applyStatus(parse(payload))),
    listen("engine:translated", (payload) => {
      last = parse(payload);
      window.dispatchEvent(new CustomEvent("steno-engine-translated", { detail: last }));
    }),
    listen("engine:command", (payload) => runCommand(String(payload))),
  ]);
  // A page loaded again finds the engine already running.
  const now = /** @type {EngineStatus | null} */ (parse(await invoke("engine_status")));
  if (now && now.state !== "idle") applyStatus(now);
}

/** While the dictionaries load in the app, screens say so instead of asking. */
export const LOADING_MESSAGE = "Dictionaries are loading…";
export const dictionariesLoading = () => inTauri && store.get().engineInfo.state === "loading";

/**
 * Calls `fn` when the dictionaries change (an edit anywhere, a load) or the
 * theory does: what a screen that shows entries reads again on.
 * @param {() => void} fn @returns {() => void} unsubscribe
 */
export function onDictionariesChange(fn) {
  const key = () => {
    const s = store.get();
    return `${s.theory}|${s.engineInfo.state}|${s.engineInfo.revision}`;
  };
  let seen = key();
  return store.subscribe(() => {
    const now = key();
    if (now === seen) return;
    seen = now;
    fn();
  });
}
