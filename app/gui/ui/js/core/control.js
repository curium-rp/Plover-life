// @ts-check
// The screens' link to the Rust control center (frontend/src/control). Rust
// makes the settings take effect: theory, keymap, machine and engine options.
// The screens save what the user picks, and follow what the console changes.
//   steno-settings-remote      settings came from the console
//   steno-dictionaries-remote  detail: the theory whose stack or entries it changed

import * as store from "./state.js";
import { el } from "./dom.js";
import { icon } from "./icons.js";
import { invoke, inTauri, listen } from "./tauri.js";
import { toast } from "./toast.js";
import { applyPin } from "./actions.js";

/** @type {HTMLElement | null} */
let closeAskNode = null;

/** Prompts the user when `app.startup.close_action` is `"ask"`. */
function showCloseAsk() {
  if (closeAskNode) {
    /** @type {HTMLElement | null} */ (closeAskNode.querySelector("[data-close-action='tray']"))?.focus();
    return;
  }
  const headless = store.get().settings.startup.appMode === "headless";
  const trayLabel = headless ? "Close to tray" : "Hide to tray";
  const body = headless
    ? "Close the window to the tray (frees the WebView while steno stays active), or quit Plover-life completely?"
    : "Keep running in the tray (steno stays active), or quit Plover-life completely?";
  const node = el(`
    <div class="ext-ask" role="presentation">
      <div class="ext-ask__card" role="alertdialog" aria-modal="true" aria-labelledby="close-ask-title" aria-describedby="close-ask-body" tabindex="-1">
        <div class="ext-ask__icon" aria-hidden="true">${icon("power", { size: 22 })}</div>
        <h2 id="close-ask-title">Close Plover-life?</h2>
        <p id="close-ask-body">${body}</p>
        <label class="close-ask__remember"><input type="checkbox" data-remember /><span>Remember my choice</span></label>
        <div class="ext-ask__actions">
          <button type="button" class="btn btn--ghost" data-close-action="cancel">Cancel</button>
          <button type="button" class="btn" data-close-action="quit">Quit</button>
          <button type="button" class="btn btn--primary" data-close-action="tray">${trayLabel}</button>
        </div>
      </div>
    </div>`);

  const dismiss = () => {
    window.removeEventListener("keydown", onKey);
    node.remove();
    if (closeAskNode === node) closeAskNode = null;
  };
  /** @param {KeyboardEvent} event */
  const onKey = (event) => {
    if (event.key === "Escape") {
      event.preventDefault();
      dismiss();
    }
  };
  node.addEventListener("click", (event) => {
    if (event.target === node) {
      dismiss();
      return;
    }
    const action = /** @type {HTMLElement | null} */ (/** @type {HTMLElement} */ (event.target).closest("[data-close-action]"))?.dataset.closeAction;
    if (!action) return;
    if (action === "cancel") {
      dismiss();
      return;
    }
    const remember = /** @type {HTMLInputElement | null} */ (node.querySelector("[data-remember]"))?.checked;
    if (remember && (action === "tray" || action === "quit")) {
      store.update((s) => { s.settings.startup.closeAction = action; });
    }
    dismiss();
    invoke("window_close_choice", { action }).catch((error) => toast(`Could not close: ${error}`, { tone: "error" }));
  });
  window.addEventListener("keydown", onKey);
  closeAskNode = node;
  document.body.append(node);
  /** @type {HTMLElement | null} */ (node.querySelector("[data-close-action='tray']"))?.focus();
}

/**
 * Called once by app.js.
 * @param {Promise<unknown>[]} listening the other bridges, once they hear events
 */
export async function startControl(listening) {
  if (!inTauri) return;
  try {
    await Promise.all(listening);
    await listen("control:problem", (payload) => toast(String(payload), { tone: "error", ms: 8000 }));
    await listen("window:close-ask", () => showCloseAsk());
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
