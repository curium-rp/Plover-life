// @ts-check
// Bridge to the Rust side. Tauri commands are reached through the global
// `__TAURI__` object (`withGlobalTauri` in tauri.conf.json). In a plain browser
// preview there is no bridge, so calls resolve to `undefined`.

/** @type {any} */
const tauri = /** @type {any} */ (window).__TAURI__;

export const inTauri = Boolean(tauri?.core?.invoke);

/**
 * @param {string} command
 * @param {Record<string, unknown>} [args]
 * @returns {Promise<unknown>}
 */
export function invoke(command, args) {
  if (!inTauri) return Promise.resolve(undefined);
  return tauri.core.invoke(command, args);
}

/**
 * Listens to an event the Rust side emits. Resolves to an unlisten function.
 * @param {string} event
 * @param {(payload: unknown) => void} handler
 * @returns {Promise<() => void>}
 */
export function listen(event, handler) {
  if (!tauri?.event?.listen) return Promise.resolve(() => {});
  return tauri.event.listen(event, (/** @type {{ payload: unknown }} */ e) => handler(e.payload));
}
