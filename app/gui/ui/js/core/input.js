// @ts-check
// Steno input bridge. Sends what the user does with the engine switch, and
// turns Rust's events into store updates and window events (which machine
// and keymap it runs is the control center's job, see control.js):
//   steno-input-keys    { positions: string[], outline: string }  chord being held
//   steno-input-stroke  { id, outline, keys, positions, source, time }
// In a plain browser preview there is no Rust side: nothing here runs, and
// the status stays the placeholder one.

import * as store from "./state.js";
import { invoke, inTauri, listen } from "./tauri.js";
import { toast } from "./toast.js";

/**
 * @typedef {{ machine: string, connection: "connected" | "connecting" | "disconnected" | "stopped",
 *   detail: string, devices: string[], error: string, enabled: boolean }} InputStatus
 * @typedef {{ name: string, description: string }} SerialPort
 * @typedef {{ id: number, outline: string, keys: string[], positions: string[], source: string, time: number }} StrokeEvent
 */

/** @type {SerialPort[]} */
let ports = [];
/** @type {StrokeEvent | null} */
let lastStroke = null;
let started = false;

/** The serial ports found by the last scan. */
export const serialPorts = () => ports;

/** The last stroke any machine sent, or null. */
export const getLastStroke = () => lastStroke;

/** @param {unknown} payload */
const parse = (payload) => {
  try { return JSON.parse(String(payload)); } catch { return null; }
};

/** @param {InputStatus} status */
function applyStatus(status) {
  if (!status) return;
  const machineStatus = status.connection === "stopped" ? "disconnected" : status.connection;
  const info = { detail: status.detail, error: status.error, devices: status.devices };
  const s = store.get();
  if (s.machineStatus === machineStatus && JSON.stringify(s.machineInfo) === JSON.stringify(info)) return;
  store.update((draft) => { draft.machineStatus = machineStatus; draft.machineInfo = info; });
}

const report = (/** @type {unknown} */ error) => toast(String(error), { tone: "error" });

/**
 * The user switched the engine. Only they cause this to be sent.
 * @param {boolean} on
 */
export function sendEnabled(on) {
  if (!inTauri) return Promise.resolve();
  return invoke("input_set_enabled", { on }).then((s) => applyStatus(parse(s))).catch(report);
}

/** Reconnect: starts the machine in the settings again. A failure shows in the status (and a toast). */
export function restartMachine() {
  if (!inTauri) return Promise.resolve();
  store.update((s) => { s.machineStatus = "connecting"; });
  return invoke("input_restart")
    .then((s) => applyStatus(parse(s)))
    .catch((error) => {
      store.update((s) => { s.machineStatus = "disconnected"; s.machineInfo = { detail: "", error: String(error), devices: [] }; });
      report(error);
    });
}

/** Rescans the serial ports. Resolves to the new list. */
export async function refreshPorts() {
  if (!inTauri) return ports;
  const list = parse(await invoke("serial_ports").catch(() => "[]"));
  ports = Array.isArray(list) ? list : [];
  window.dispatchEvent(new CustomEvent("steno-input-ports", { detail: ports }));
  return ports;
}

/** Called once by app.js. Resolves when it hears the machines. */
export async function startInput() {
  if (!inTauri || started) return;
  started = true;
  // A reload while a recorder held the input (`input_hold`) would leave
  // strokes untyped: a fresh page holds nothing.
  invoke("input_hold", { mode: "normal" }).catch(() => null);
  refreshPorts();
  await Promise.all([
    listen("input:status", (payload) => applyStatus(parse(payload))),
    listen("input:keys", (payload) => window.dispatchEvent(new CustomEvent("steno-input-keys", { detail: parse(payload) }))),
    listen("input:stroke", (payload) => {
      lastStroke = parse(payload);
      window.dispatchEvent(new CustomEvent("steno-input-stroke", { detail: lastStroke }));
    }),
  ]);
  const now = /** @type {InputStatus | null} */ (parse(await invoke("input_status")));
  if (now?.machine) applyStatus(now);
}
