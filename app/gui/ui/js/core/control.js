// @ts-check
// The screens' link to the Rust control center (frontend/src/control). Rust
// makes the settings take effect: theory, keymap, machine and engine options.
// The screens save what the user picks, and follow what the console changes.
//   steno-settings-remote      settings came from the console
//   steno-dictionaries-remote  detail: the theory whose stack or entries it changed

import * as store from "./state.js";
import { invoke, inTauri, listen } from "./tauri.js";
import { toast } from "./toast.js";
import { applyPin } from "./actions.js";

/**
 * Called once by app.js.
 * @param {Promise<unknown>[]} listening the other bridges, once they hear events
 */
export async function startControl(listening) {
  if (!inTauri) return;
  try {
    await Promise.all(listening);
    await listen("control:problem", (payload) => toast(String(payload), { tone: "error", ms: 8000 }));
    await listen("settings:remote", (payload) => {
      try {
        const pinned = store.get().pinned;
        store.follow(JSON.parse(String(payload)));
        if (store.get().pinned !== pinned) applyPin();
        window.dispatchEvent(new CustomEvent("steno-settings-remote"));
      } catch (error) {
        console.warn("[control] bad settings event:", error);
      }
    });
    await listen("dictionaries:remote", (payload) => {
      window.dispatchEvent(new CustomEvent("steno-dictionaries-remote", { detail: String(payload) }));
    });
    await invoke("control_start");
  } catch (error) {
    toast(`The engine could not start: ${error}`, { tone: "error", ms: 10000 });
  }
}
