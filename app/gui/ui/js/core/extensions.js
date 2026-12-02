// @ts-check
// The local WebSocket for our practice apps (frontend/src/extensions,
// ALL_md/websocket.md). The screens run `ext ...` in the control center and
// follow its status. An app that typed the right pairing code waits for the
// user: a popup names it and asks Allow or Deny, wherever the user is.
//   extensions:changed  the status (`ext` data)
//   extensions:ask      an app waits; the window was brought forward for it

import { esc, el } from "./dom.js";
import { icon } from "./icons.js";
import { invoke, inTauri, listen } from "./tauri.js";
import { toast } from "./toast.js";

/**
 * @typedef {{ strokes: boolean, output: boolean, mute: boolean }} Allow
 * @typedef {{ id: string, name: string, origin: string, connected: boolean, allow: Allow, enabled: boolean, hasKey: boolean,
 *   createdAt: number, lastSeenAt: number | null }} ExtApp
 * @typedef {{ code: string, expiresAt: number, forApp: string }} Pending
 * @typedef {{ app: string, origin: string, forApp: string, expiresAt: number }} Asking
 * @typedef {{ enabled: boolean, port: number, listening: boolean, error: string, pending: Pending | null, asking: Asking | null,
 *   muted: boolean, mutedBy: string, apps: ExtApp[] }} ExtStatus
 */

/** @type {ExtStatus | null} */
let status = null;
/** @type {Set<(status: ExtStatus) => void>} */
const listeners = new Set();

/** The last status heard, or null before the first. */
export function current() {
  return status;
}

/** @param {(status: ExtStatus) => void} listener @returns {() => void} */
export function subscribe(listener) {
  listeners.add(listener);
  return () => listeners.delete(listener);
}

/** @param {unknown} json */
function take(json) {
  try {
    status = JSON.parse(String(json));
  } catch {
    return;
  }
  const s = /** @type {ExtStatus} */ (status);
  for (const listener of listeners) listener(s);
  showAsk(s.asking);
}

/**
 * Runs `ext <args>`. Resolves to the reply's data; rejects with why it failed.
 * @param {string[]} args
 * @returns {Promise<any>}
 */
export async function run(args) {
  const data = await invoke("extensions_run", { args });
  return data === undefined ? null : JSON.parse(String(data));
}

/** Reads the status again. */
export async function refresh() {
  if (!inTauri) return;
  try {
    take(await invoke("extensions_run", { args: [] }));
  } catch (error) {
    console.warn("[extensions]", error);
  }
}

/** Called once by app.js, before the control center starts. */
export async function startExtensions() {
  if (!inTauri) return;
  await listen("extensions:changed", take);
  await listen("extensions:ask", () => refresh());
  refresh();
}

// ---------- the popup ----------

/** @type {HTMLElement | null} */
let askNode = null;
let askTimer = 0;

/** @param {Asking | null} asking */
function showAsk(asking) {
  const key = asking ? `${asking.app}|${asking.origin}|${asking.expiresAt}` : "";
  if (askNode?.dataset.key === key) return;
  askNode?.remove();
  askNode = null;
  window.clearInterval(askTimer);
  if (!asking) return;

  const from = asking.origin ? `The web page <b>${esc(asking.origin)}</b>` : "An app on this computer";
  const node = el(`
    <div class="ext-ask" role="presentation">
      <div class="ext-ask__card" role="alertdialog" aria-modal="true" aria-labelledby="ext-ask-title" aria-describedby="ext-ask-body" tabindex="-1">
        <div class="ext-ask__icon" aria-hidden="true">${icon("plug", { size: 22 })}</div>
        <h2 id="ext-ask-title"><span>${esc(asking.app)}</span> wants to pair</h2>
        <p id="ext-ask-body">${from} typed the right pairing code${asking.forApp ? " to get a new key" : ""}.
          If you allow it, it hears your raw strokes and what Plover-life types, and it can turn on practice mute.
          You can change what it gets in Extensions.</p>
        <p class="ext-ask__time"></p>
        <div class="ext-ask__actions">
          <button type="button" class="btn" data-answer="deny">Deny</button>
          <button type="button" class="btn btn--primary" data-answer="approve">${icon("check", { size: 15 })}<span>Allow</span></button>
        </div>
      </div>
    </div>`);
  node.dataset.key = key;
  const answer = (/** @type {"approve" | "deny"} */ word) => {
    node.querySelectorAll("button").forEach((b) => { b.disabled = true; });
    run([word]).then(
      () => toast(word === "approve" ? `${asking.app} is paired.` : `${asking.app} was not allowed.`, { tone: word === "approve" ? "success" : "info" }),
      (error) => { toast(String(error), { tone: "error" }); refresh(); },
    );
  };
  node.addEventListener("click", (event) => {
    const word = /** @type {HTMLElement | null} */ (/** @type {HTMLElement} */ (event.target).closest("[data-answer]"))?.dataset.answer;
    if (word === "approve" || word === "deny") answer(word);
  });
  node.addEventListener("keydown", (event) => {
    if (event.key === "Escape") answer("deny");
  });
  const time = /** @type {HTMLElement} */ (node.querySelector(".ext-ask__time"));
  const tick = () => {
    const left = Math.max(0, Math.round((asking.expiresAt - Date.now()) / 1000));
    time.textContent = left > 0 ? `It waits ${left} s for your answer.` : "It stopped waiting.";
  };
  tick();
  askTimer = window.setInterval(tick, 1000);
  document.body.append(node);
  askNode = node;
  // The card, not a button: steno typed into this window can't answer for the user.
  /** @type {HTMLElement} */ (node.querySelector(".ext-ask__card")).focus();
}
