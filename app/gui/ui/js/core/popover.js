// @ts-check
// Anchored popovers and menus. One open at a time. Escape or a click outside
// closes it and returns focus to the button that opened it.

import { esc, el } from "./dom.js";
import { icon } from "./icons.js";

/** @type {null | (() => void)} */
let closeCurrent = null;

/**
 * @typedef {"top-start" | "top-end" | "bottom-start" | "bottom-end" | "right-end"} Placement
 */

/**
 * @param {HTMLElement} anchor
 * @param {HTMLElement} panel
 * @param {{ placement?: Placement, label?: string, onClose?: () => void }} [options]
 * @returns {() => void} close
 */
export function openPopover(anchor, panel, options = {}) {
  closeCurrent?.();
  const placement = options.placement ?? "bottom-end";
  panel.classList.add("popover");
  panel.setAttribute("role", panel.getAttribute("role") ?? "dialog");
  if (options.label) panel.setAttribute("aria-label", options.label);
  panel.dataset.placement = placement;
  document.body.append(panel);
  anchor.setAttribute("aria-expanded", "true");
  position(anchor, panel, placement);

  const onPointer = (/** @type {PointerEvent} */ event) => {
    const target = /** @type {Node} */ (event.target);
    if (!panel.contains(target) && !anchor.contains(target)) close(false);
  };
  const onKey = (/** @type {KeyboardEvent} */ event) => {
    if (event.key === "Escape") {
      event.stopPropagation();
      close(true);
    }
  };
  const onResize = () => close(false);

  function close(/** @type {boolean} */ returnFocus) {
    if (closeCurrent !== closer) return;
    closeCurrent = null;
    document.removeEventListener("pointerdown", onPointer, true);
    document.removeEventListener("keydown", onKey, true);
    window.removeEventListener("resize", onResize);
    anchor.setAttribute("aria-expanded", "false");
    panel.remove();
    if (returnFocus && anchor.isConnected) anchor.focus();
    options.onClose?.();
  }
  const closer = () => close(false);
  closeCurrent = closer;

  document.addEventListener("pointerdown", onPointer, true);
  document.addEventListener("keydown", onKey, true);
  window.addEventListener("resize", onResize);

  const first = /** @type {HTMLElement | null} */ (
    panel.querySelector("[aria-checked='true'], [role='menuitem']:not([disabled]), button:not([disabled]), input, select, a")
  );
  first?.focus();
  return () => close(true);
}

export function closePopover() {
  closeCurrent?.();
}

/**
 * @param {HTMLElement} anchor
 * @param {HTMLElement} panel
 * @param {Placement} placement
 */
function position(anchor, panel, placement) {
  const gap = 6;
  const a = anchor.getBoundingClientRect();
  const vw = window.innerWidth;
  const vh = window.innerHeight;
  const spaceBelow = vh - a.bottom - gap - 8;
  const spaceAbove = a.top - gap - 8;
  let vertical = placement.startsWith("top") ? "top" : placement.startsWith("bottom") ? "bottom" : "right";
  const initial = panel.getBoundingClientRect();
  if (vertical === "bottom" && initial.height > spaceBelow && spaceAbove > spaceBelow) vertical = "top";
  else if (vertical === "top" && initial.height > spaceAbove && spaceBelow > spaceAbove) vertical = "bottom";
  const chosenSpace = vertical === "bottom" ? spaceBelow : vertical === "top" ? spaceAbove : vh - 16;
  const maxH = Math.max(140, Math.min(400, chosenSpace, vh - 16));
  panel.style.maxHeight = `${Math.round(maxH)}px`;
  const p = panel.getBoundingClientRect();
  let top = 0;
  let left = 0;
  if (vertical === "top") top = a.top - p.height - gap;
  else if (vertical === "bottom") top = a.bottom + gap;
  else top = a.bottom - p.height;
  if (placement.endsWith("start")) left = a.left;
  if (placement.endsWith("end")) left = a.right - p.width;
  if (placement === "right-end") left = a.right + gap;
  left = Math.max(8, Math.min(left, vw - p.width - 8));
  top = Math.max(8, Math.min(top, vh - p.height - 8));
  panel.style.left = `${Math.round(left)}px`;
  panel.style.top = `${Math.round(top)}px`;
}

/**
 * @typedef {{ label: string, icon?: string, hint?: string, code?: boolean, run: () => void,
 *   danger?: boolean, disabled?: boolean, checked?: boolean, toggle?: boolean } | "separator"} MenuItem
 * `checked` makes it one of a set (a radio); with `toggle` too it is on/off on its own (a checkbox).
 */

/**
 * Open a keyboard-navigable menu.
 * @param {HTMLElement} anchor
 * @param {MenuItem[]} items
 * @param {{ placement?: Placement, label?: string }} [options]
 */
export function openMenu(anchor, items, options = {}) {
  const panel = el(`<div class="menu" role="menu"></div>`);
  for (const item of items) {
    if (item === "separator") {
      panel.append(el(`<div class="menu__sep" role="separator"></div>`));
      continue;
    }
    const role = item.checked === undefined ? "menuitem" : item.toggle ? "menuitemcheckbox" : "menuitemradio";
    const button = el(`
      <button type="button" class="menu__item${item.danger ? " is-danger" : ""}" role="${role}"
        ${item.checked !== undefined ? `aria-checked="${item.checked}"` : ""} ${item.disabled ? "disabled" : ""}>
        <span class="menu__icon">${item.checked ? icon("check", { size: 15 }) : item.icon ? icon(item.icon, { size: 15 }) : ""}</span>
        <span class="menu__label">${esc(item.label)}</span>
        ${item.hint ? `<span class="menu__hint${item.code ? " menu__hint--code" : ""}">${esc(item.hint)}</span>` : ""}
      </button>`);
    button.addEventListener("click", () => {
      close();
      item.run();
    });
    panel.append(button);
  }
  panel.addEventListener("keydown", (event) => {
    const buttons = /** @type {HTMLButtonElement[]} */ ([...panel.querySelectorAll("button:not([disabled])")]);
    const index = buttons.indexOf(/** @type {HTMLButtonElement} */ (document.activeElement));
    const move = { ArrowDown: 1, ArrowUp: -1, Home: -Infinity, End: Infinity }[event.key];
    if (move === undefined) return;
    event.preventDefault();
    const next = move === -Infinity ? 0 : move === Infinity ? buttons.length - 1 : (index + move + buttons.length) % buttons.length;
    buttons[next]?.focus();
  });
  const close = openPopover(anchor, panel, { placement: options.placement, label: options.label });
  return close;
}
