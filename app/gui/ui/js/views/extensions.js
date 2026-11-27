// @ts-check
// Extensions: the local WebSocket that lets our practice apps (FalcoType...)
// hear your strokes and what Plover-life types. Pair an app with a one-time
// code, then allow, pause, reset or forget it. Every change is an `ext`
// command in the control center, so the console does the same.

import * as ext from "../core/extensions.js";
import { esc } from "../core/dom.js";
import { icon } from "../core/icons.js";
import { copyText, toast } from "../core/toast.js";

const PERMISSIONS = [
  { key: "strokes", label: "Raw strokes", help: "Each stroke's keys, as you write it." },
  { key: "output", label: "Raw output", help: "What Plover-life types for each stroke, with backspaces and undo." },
  { key: "mute", label: "Practice mute", help: "The app may stop Plover-life typing into other apps while you practice." },
];

/** The button that starts pairing, in the view head or the Settings pane head. */
export const PAIR_BUTTON = `<button type="button" class="btn btn--primary btn--sm" data-action="pair">${icon("plus", { size: 14 })}<span>Pair new app</span></button>`;

/** Extensions on the rail. @param {HTMLElement} root */
export function mount(root) {
  root.innerHTML = `
    <header class="view-head">
      <h1 tabindex="-1">Extensions</h1>
      <div class="view-head__actions">
        ${PAIR_BUTTON}
      </div>
    </header>
    <div class="view-body"><div class="settings-form ext"></div></div>`;
  return mountPanel(root, /** @type {HTMLElement} */ (root.querySelector(".ext")));
}

/**
 * The Extensions controls, on the rail or in Settings > Extensions.
 * @param {HTMLElement} root holds the controls and the Pair button
 * @param {HTMLElement} body where they are drawn
 */
export function mountPanel(root, body) {
  /** The app whose Forget was clicked once. */
  let forgetting = "";
  let forgetTimer = 0;

  /** @param {import("../core/extensions.js").ExtStatus | null} s */
  function render(s) {
    if (!s) {
      body.innerHTML = `<p class="settings-note">Loading…</p>`;
      return;
    }
    const focused = document.activeElement?.id;
    const server = s.listening
      ? `Listening on 127.0.0.1:${s.port}`
      : s.enabled ? (s.error || "Starting…") : "Off. Apps can't connect.";
    body.innerHTML = `
      <section class="settings-section">
        <h3 class="eyebrow">Server</h3>
        <p class="settings-note">Paired practice apps such as FalcoType connect here to hear your strokes.
          Only this computer can connect, and only apps you allowed.</p>
        <div class="setting">
          <label class="setting__text" for="ext-on"><span>Local WebSocket</span>
            <small class="${s.enabled && !s.listening && s.error ? "is-error" : ""}">${esc(server)}</small></label>
          <input id="ext-on" type="checkbox" role="switch" class="switch" data-action="toggle" ${s.enabled ? "checked" : ""} />
        </div>
        <div class="setting">
          <label class="setting__text" for="ext-port"><span>Port</span><small>Apps connect to ws://127.0.0.1:${s.port}</small></label>
          <div class="number-field"><input id="ext-port" type="number" class="input input--num" data-action="port" value="${s.port}" min="1024" max="65535" /></div>
        </div>
      </section>
      ${s.pending ? `
      <section class="settings-section">
        <h3 class="eyebrow">Pairing code</h3>
        <div class="machine-card ext-code">
          <output class="ext-code__value" aria-label="Pairing code">${esc(s.pending.code)}</output>
          <div class="machine-card__text">
            <span>Type this code in the app${s.pending.forApp ? " to give it its new key" : ""}.</span>
            <small data-expires="${s.pending.expiresAt}"></small>
          </div>
          <div class="machine-card__actions">
            <button type="button" class="btn btn--sm" data-action="copy" data-code="${esc(s.pending.code)}">${icon("copy", { size: 14 })}<span>Copy</span></button>
            <button type="button" class="btn btn--ghost btn--sm" data-action="cancel">Cancel</button>
          </div>
        </div>
      </section>` : ""}
      ${s.muted ? `
      <div class="machine-card ext-muted">
        <div class="machine-card__text"><span>Practice mute is on</span>
          <small>${esc(s.mutedBy)} turned it on. Strokes are translated, and nothing is typed into other apps.</small></div>
        <div class="machine-card__actions"><button type="button" class="btn btn--sm" data-action="unmute">Unmute</button></div>
      </div>` : ""}
      <section class="settings-section">
        <h3 class="eyebrow">Paired apps</h3>
        ${s.apps.length ? s.apps.map(appCard).join("") : `<p class="settings-note">No apps yet. Click <b>Pair new app</b>, then type the code in the app.</p>`}
      </section>`;
    tick();
    if (focused) /** @type {HTMLElement | null} */ (document.getElementById(focused))?.focus();
  }

  /** @param {import("../core/extensions.js").ExtApp} app */
  function appCard(app) {
    const [state, pill] = !app.enabled ? ["Paused", "pill--warn"]
      : !app.hasKey ? ["Waiting to pair again", "pill--warn"]
      : app.connected ? ["Connected", "pill--accent"] : ["Offline", ""];
    const seen = app.lastSeenAt ? `last seen ${new Date(app.lastSeenAt * 1000).toLocaleString()}` : "never connected";
    return `
      <article class="ext-app" data-id="${esc(app.id)}" data-name="${esc(app.name)}" aria-label="${esc(app.name)}">
        <div class="ext-app__head">
          <span class="dot ${app.connected ? "dot--on" : "dot--off"}" aria-hidden="true"></span>
          <div class="ext-app__name"><strong>${esc(app.name)}</strong>
            <small>${app.origin ? `From ${esc(app.origin)}` : "App on this computer"} · ${esc(seen)}</small></div>
          <span class="pill ${pill}">${state}</span>
        </div>
        ${PERMISSIONS.map((p) => `
        <div class="setting">
          <label class="setting__text" for="ext-${esc(app.id)}-${p.key}"><span>${p.label}</span><small>${p.help}</small></label>
          <input id="ext-${esc(app.id)}-${p.key}" type="checkbox" role="switch" class="switch" data-allow="${p.key}"
            ${app.allow[/** @type {"strokes" | "output" | "mute"} */ (p.key)] ? "checked" : ""} />
        </div>`).join("")}
        <div class="ext-app__actions">
          <button type="button" class="btn btn--sm" data-action="${app.enabled ? "pause" : "resume"}">${app.enabled ? "Pause" : "Resume"}</button>
          <button type="button" class="btn btn--sm" data-action="reset" title="The old key stops working; the app pairs again with a new code">${icon("refresh", { size: 14 })}<span>Reset key</span></button>
          <button type="button" class="btn btn--ghost btn--sm ext-app__forget${forgetting === app.id ? " is-armed" : ""}" data-action="forget">${icon("trash", { size: 14 })}<span>${forgetting === app.id ? "Click again to forget" : "Forget"}</span></button>
        </div>
      </article>`;
  }

  /** Counts the code down; gone when it runs out. */
  function tick() {
    for (const node of body.querySelectorAll("[data-expires]")) {
      const left = Math.round((Number(/** @type {HTMLElement} */ (node).dataset.expires) - Date.now()) / 1000);
      if (left <= 0) {
        ext.refresh();
        return;
      }
      node.textContent = `${Math.floor(left / 60)}:${String(left % 60).padStart(2, "0")} left`;
    }
  }

  /** @param {string[]} args @param {string} [done] */
  function act(args, done) {
    ext.run(args).then(
      () => { if (done) toast(done, { tone: "success" }); },
      (error) => { toast(String(error), { tone: "error", ms: 6000 }); ext.refresh(); },
    );
  }

  async function pair() {
    try {
      if (!ext.current()?.enabled) await ext.run(["on"]);
      await ext.run(["pair"]);
    } catch (error) {
      toast(String(error), { tone: "error", ms: 6000 });
      ext.refresh();
    }
  }

  // The canvas is shared by every screen: these come off again on leaving.
  const onClick = (/** @type {Event} */ event) => {
    const button = /** @type {HTMLElement | null} */ (/** @type {HTMLElement} */ (event.target).closest("button[data-action]"));
    if (!button) return;
    const card = /** @type {HTMLElement | null} */ (button.closest(".ext-app"));
    const id = card?.dataset.id ?? "";
    const name = card?.dataset.name ?? "";
    switch (button.dataset.action) {
      case "pair": pair(); break;
      case "cancel": act(["cancel"]); break;
      case "unmute": act(["unmute"]); break;
      case "copy":
        copyText(button.dataset.code ?? "", "Code copied", { tone: "success" });
        break;
      case "pause": case "resume": act([button.dataset.action, id]); break;
      case "reset": act(["reset", id], `${name} needs to pair again: type the new code in it.`); break;
      case "forget":
        window.clearTimeout(forgetTimer);
        if (forgetting === id) {
          forgetting = "";
          act(["forget", id], `${name} is forgotten.`);
        } else {
          forgetting = id;
          forgetTimer = window.setTimeout(() => { forgetting = ""; render(ext.current()); }, 4000);
          render(ext.current());
        }
        break;
    }
  };

  const onChange = (/** @type {Event} */ event) => {
    const input = /** @type {HTMLInputElement} */ (event.target);
    if (input.dataset.action === "toggle") act([input.checked ? "on" : "off"]);
    if (input.dataset.action === "port") {
      const port = Number(input.value);
      if (Number.isInteger(port) && port >= 1024 && port <= 65535) act(["port", String(port)]);
      else {
        toast("The port is a number from 1024 to 65535.", { tone: "error" });
        render(ext.current());
      }
    }
    const allow = input.dataset.allow;
    const id = /** @type {HTMLElement | null} */ (input.closest(".ext-app"))?.dataset.id;
    if (allow && id) act(["allow", id, allow, input.checked ? "on" : "off"]);
  };
  root.addEventListener("click", onClick);
  root.addEventListener("change", onChange);

  const unsubscribe = ext.subscribe(render);
  render(ext.current());
  ext.refresh();
  const timer = window.setInterval(tick, 1000);
  return () => {
    root.removeEventListener("click", onClick);
    root.removeEventListener("change", onChange);
    unsubscribe();
    window.clearInterval(timer);
    window.clearTimeout(forgetTimer);
  };
}
