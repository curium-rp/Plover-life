// @ts-check
// 28px status bar. Every segment is a button: engine toggle, machine status
// (opens Machine settings) with reconnect, theory quick-switch, practice mute
// (shown only while an extension holds it), and window pin.

import * as store from "../core/state.js";
import * as actions from "../core/actions.js";
import { esc } from "../core/dom.js";
import { icon } from "../core/icons.js";
import * as ext from "../core/extensions.js";

const MACHINE_NAMES = /** @type {Record<string, string>} */ ({
  "plover-hid": "Plover HID",
  "gemini-pr": "Gemini PR",
  keyboard: "Keyboard",
});

const STATUS_TEXT = { connected: "Connected", connecting: "Connecting…", disconnected: "Disconnected" };

/** @param {HTMLElement} host */
export function mountStatusBar(host) {
  host.innerHTML = `
    <button type="button" class="sb__seg sb__engine" data-action="engine" aria-pressed="false"></button>
    <div class="sb__seg-group">
      <button type="button" class="sb__seg sb__machine" data-action="machine" title="Machine settings"></button>
      <button type="button" class="sb__icon" data-action="reconnect" aria-label="Reconnect machine" title="Reconnect">${icon("refresh", { size: 14 })}</button>
    </div>
    <button type="button" class="sb__seg sb__theory" data-action="theory" aria-haspopup="dialog" aria-expanded="false" title="Switch theory"></button>
    <span class="sb__spacer"></span>
    <button type="button" class="sb__seg sb__muted" data-action="extensions" hidden></button>
    <button type="button" class="sb__icon sb__pin" data-action="pin" aria-pressed="false">${icon("pin", { size: 14 })}</button>`;

  host.addEventListener("click", (event) => {
    const button = /** @type {HTMLElement | null} */ (/** @type {HTMLElement} */ (event.target).closest("[data-action]"));
    switch (button?.dataset.action) {
      case "engine": actions.toggleEngine(); break;
      case "machine": actions.navigate("settings", { category: "machine" }); break;
      case "reconnect": actions.reconnectMachine(); break;
      case "theory": actions.openTheorySwitcher(button); break;
      case "pin": actions.togglePin(); break;
      case "extensions": actions.navigate("extensions"); break;
    }
  });

  const render = () => {
    const s = store.get();
    const engine = /** @type {HTMLElement} */ (host.querySelector(".sb__engine"));
    const e = s.engineInfo;
    const dot = !s.engineOn ? "dot--off" : e.state === "loading" ? "dot--connecting" : e.state === "failed" ? "dot--disconnected" : "dot--on";
    engine.innerHTML = `<span class="dot ${dot}" aria-hidden="true"></span><span>Engine <b>${s.engineOn ? "on" : "off"}</b></span>`;
    engine.setAttribute("aria-pressed", String(s.engineOn));
    const detail = e.state === "loading" ? "Loading dictionaries…" : e.state === "failed" ? e.error : "";
    engine.title = [detail, s.engineOn ? "Steno output is on. Click to turn off." : "Steno output is off. Click to turn on."].filter(Boolean).join("\n");

    const machine = /** @type {HTMLElement} */ (host.querySelector(".sb__machine"));
    const name = MACHINE_NAMES[s.settings.machine.protocol] ?? s.settings.machine.protocol;
    machine.innerHTML = `${icon("machine", { size: 14 })}<span class="sb__label">${esc(name)}:</span> <span class="sb__status is-${s.machineStatus}">${STATUS_TEXT[s.machineStatus]}</span>`;
    const info = s.machineInfo;
    machine.title = [info.detail, info.error, "Open machine settings"].filter(Boolean).join("\n");

    const reconnect = /** @type {HTMLElement} */ (host.querySelector("[data-action='reconnect']"));
    reconnect.classList.toggle("is-spinning", s.machineStatus === "connecting");

    const theory = /** @type {HTMLElement} */ (host.querySelector(".sb__theory"));
    theory.innerHTML = `<span class="sb__label">Theory:</span> <b>${esc(store.activeTheory().name)}</b>${icon("chevronDown", { size: 12 })}`;

    const pin = /** @type {HTMLElement} */ (host.querySelector(".sb__pin"));
    pin.setAttribute("aria-pressed", String(s.pinned));
    pin.setAttribute("aria-label", s.pinned ? "Unpin window" : "Keep window on top");
    pin.title = s.pinned ? "Window stays on top. Click to unpin." : "Keep window on top";
  };
  render();
  const muted = /** @type {HTMLElement} */ (host.querySelector(".sb__muted"));
  ext.subscribe((s) => {
    muted.hidden = !s.muted;
    muted.innerHTML = `${icon("plug", { size: 14 })}<span>Muted by <b>${esc(s.mutedBy)}</b></span>`;
    muted.title = "Practice mute: strokes aren't typed into other apps. Open Extensions to unmute.";
  });
  store.subscribe((changed) => {
    if (changed.some((k) => ["engineOn", "engineInfo", "machineStatus", "machineInfo", "theory", "pinned", "settings", "theories"].includes(k))) render();
  });
}
