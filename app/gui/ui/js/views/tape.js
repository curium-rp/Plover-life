// @ts-check
// Paper Tape on the rail: how the tape looks (Settings > Paper tape on its own
// screen). The tape itself is its own window, opened from here, the Home
// shortcut or Ctrl+Shift+ the tape's rail number (Ui.md §3.2).

import { mount as mountSettings } from "./settings.js";
import { icon } from "../core/icons.js";
import { esc, shortcutLabel } from "../core/dom.js";
import { tapeWindowShortcut } from "../shell/rail.js";

/**
 * @param {HTMLElement} root
 * @returns {() => void}
 */
export function mount(root) {
  return mountSettings(root, { category: "tape" }, {
    title: "Paper Tape",
    head: `<button type="button" class="btn btn--primary btn--sm" data-action="open-tape" title="Open paper tape (${esc(shortcutLabel(tapeWindowShortcut()))})">${icon("external", { size: 14 })}<span>Open paper tape</span></button>`,
  });
}
