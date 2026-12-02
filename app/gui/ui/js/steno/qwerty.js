import { MASTER_KEYS } from "./keyboard-layout.js";
import { DEFAULT_KEYBOARD_LAYOUT } from "./layout.js";
import { DEFAULT_QWERTY_LAYOUT, resolveQwertyLayout, qwertyKeyCode } from "./qwerty-layout.js";
export { DEFAULT_QWERTY_LAYOUT, resolveQwertyLayout, qwertyKeyCode, qwertyEventCode } from "./qwerty-layout.js";

// Physical positions and steno roles are independent of the printed labels.
export const QWERTY_STENO_MAP = Object.freeze({
    // The whole number row is the number bar, as the engine reads it.
    ...Object.fromEntries(["Digit1", "Digit2", "Digit3", "Digit4", "Digit5", "Digit6", "Digit7", "Digit8", "Digit9", "Digit0",
        "Minus", "Equal"].map(code => [code, "numberBar"])),
    KeyQ: "leftSUpper", KeyW: "leftT", KeyE: "leftP", KeyR: "leftH", KeyT: "leftStarUpper", KeyY: "rightStarUpper",
    KeyU: "rightF", KeyI: "rightP", KeyO: "rightL", KeyP: "rightT", BracketLeft: "rightD",
    KeyA: "leftSLower", KeyS: "leftK", KeyD: "leftW", KeyF: "leftR", KeyG: "leftStarLower", KeyH: "rightStarLower",
    KeyJ: "rightR", KeyK: "rightB", KeyL: "rightG", Semicolon: "rightS", Quote: "rightZ",
    KeyC: "leftA", KeyV: "leftO", KeyN: "rightE", KeyM: "rightU",
});
// The star lights on one side only (the right, unless it is hidden), so a
// misstroke or Undo reads as one key. A key on the other side still sends *
// and lights its mirror: T lights Y, G lights H.
const STAR_ANY = ["*", "star", "leftStar", "rightStar"];
const mirrorStar = id => id.startsWith("left") ? id.replace("left", "right") : id.replace("right", "left");
const stenoLabels = new Map(MASTER_KEYS.map(key => [key.id, key.steno]));
const defaultGeometry = resolveQwertyLayout();
const escape = value => String(value).replace(/[&<>"']/g, c => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" })[c]);

/** The line between the hands: on each row that has keys of both hands, it runs
 * through the gap before the first right-hand key (T|Y, G|H, B|N on ANSI),
 * and steps sideways between rows to follow the stagger. Rotated keys are left out.
 */
function handDivider(geometry, keyMap, gap) {
    const rows = new Map();
    for (const key of geometry.keys) {
        const keyId = Object.hasOwn(keyMap, key.code) ? keyMap[key.code] : "";
        const hand = keyId.startsWith("left") ? "left" : keyId.startsWith("right") ? "right" : "";
        if (!hand || key.rotation) continue;
        const row = rows.get(key.y) || { left: false, right: null };
        if (hand === "left") row.left = true;
        else if (!row.right || key.x < row.right.x) row.right = key;
        rows.set(key.y, row);
    }
    const steps = [...rows.values()].filter(row => row.left && row.right)
        .map(row => ({ x: row.right.x - gap / 2, top: row.right.y, bottom: row.right.y + row.right.h }))
        .sort((a, b) => a.top - b.top);
    if (!steps.length) return "";
    let d = `M ${steps[0].x} ${steps[0].top}`;
    steps.forEach((step, index) => {
        if (index) d += ` V ${step.top - gap / 2} H ${step.x}`;
        d += ` V ${index === steps.length - 1 ? step.bottom : step.bottom + gap / 2}`;
    });
    return `<path class="qwerty-hand-divider" d="${d}" fill="none"/>`;
}

/** Pure SVG renderer: supply options.layout and options.keyMap for another
 * keyboard. plain draws physical input; otherwise existing steno feedback applies.
 * No listeners, settings, input engine or DOM are owned by this module.
 */
export function generateQwertyKeyboardSvg(config = DEFAULT_KEYBOARD_LAYOUT, options = {}) {
    config = { ...DEFAULT_KEYBOARD_LAYOUT, ...config };
    const layout = options.layout || config.qwertyLayout || DEFAULT_QWERTY_LAYOUT;
    const keyMap = options.keyMap || config.qwertyKeyMap || QWERTY_STENO_MAP;
    const geometry = layout === DEFAULT_QWERTY_LAYOUT ? defaultGeometry : resolveQwertyLayout(layout);
    const activeKeys = options.activeKeys || new Set();
    const physicalKeys = new Set(Array.from(options.physicalKeys || [], qwertyKeyCode));
    const s1IsNum = config.numberKeyAlt === "s1";
    const starSide = config.hideRightStar && !config.hideLeftStar ? "left" : "right";
    const elements = geometry.keys.map(key => {
        const keyId = Object.hasOwn(keyMap, key.code) ? keyMap[key.code] : null;
        const isStar = keyId?.includes("Star");
        const isNumber = keyId === "numberBar" || keyId === "leftSUpper" && s1IsNum;
        const disabled = keyId === "numberBar" && !config.hasNumberBar ||
            isStar && (keyId.startsWith("left") ? config.hideLeftStar : config.hideRightStar);
        let stenoLabel = isNumber ? "#" : isStar ? "*" : stenoLabels.get(keyId);
        // The theory's key map can give this position another steno key, or none.
        const mapped = keyId && config.keyMap && Object.hasOwn(config.keyMap, keyId) ? config.keyMap[keyId] : null;
        if (mapped !== null) stenoLabel = mapped;
        if (stenoLabel) stenoLabel = stenoLabel.replace("-", "");
        let classes = "qwerty-key-group";
        if (!options.plain && keyId && mapped !== "") {
            classes += " has-steno";
            if (keyId === "leftSUpper" && s1IsNum) classes += " is-alt-num";
            if (disabled) classes += " is-disabled";
            let tone = null;
            const starKey = isStar && stenoLabel === "*";
            if (starKey && !keyId.startsWith(starSide)) {
                tone = null;
            } else if (starKey) {
                const signals = [keyId, mirrorStar(keyId), ...STAR_ANY];
                tone = options.tones ? signals.map(id => options.tones[id]).find(Boolean) || null
                    : signals.some(id => activeKeys.has(id)) ? options.tone || "theme" : null;
            } else if (options.tones) {
                tone = isNumber ? options.tones.numberBar : options.tones[keyId] || null;
            } else {
                const pressed = isNumber ? activeKeys.has("numberBar") || activeKeys.has("#") ||
                    keyId === "leftSUpper" && activeKeys.has(keyId) :
                    activeKeys.has(keyId) || activeKeys.has(stenoLabel);
                if (pressed) tone = options.tone || "theme";
            }
            if (!disabled) {
                if (["correct", "expected", "wrong", "half-wrong"].includes(tone)) classes += ` is-${tone}`;
                else if (tone === "theme") classes += " is-pressed";
            }
        } else if (options.plain) {
            stenoLabel = null;
            if (physicalKeys.has(key.code)) classes += " is-pressed";
        } else {
            // Outside the steno zone: kept as a landmark, drawn at half strength.
            classes += " is-unused";
        }
        const cx = key.x + key.w / 2, cy = key.y + key.h / 2;
        const transform = key.rotation ? ` transform="rotate(${key.rotation} ${cx} ${cy})"` : "";
        // Two corners: the keyboard's own letter top left, the steno key bottom right.
        const label = stenoLabel
            ? `<text class="qwerty-phys-label" x="${key.x + 4}" y="${key.y + 10}" text-anchor="start">${escape(key.label)}</text>` +
                `<text class="qwerty-steno-label" x="${key.x + key.w - 4}" y="${key.y + key.h - 5}" text-anchor="end">${escape(stenoLabel)}</text>`
            : `<text class="qwerty-mod-label${String(key.label).length === 1 ? " qwerty-letter-label" : ""}" x="${cx}" y="${cy}" text-anchor="middle" dominant-baseline="central">${escape(key.label)}</text>`;
        return `<g class="${classes}" data-key-id="${escape(keyId || "")}" data-qwerty="${escape(key.label)}" data-code="${escape(key.code)}"${transform}>` +
            `<rect class="qwerty-key-bg" x="${key.x}" y="${key.y}" width="${key.w}" height="${key.h}" rx="4"/>${label}</g>`;
    });
    if (!options.plain) elements.push(handDivider(geometry, keyMap, layout.gap ?? 3));
    const width = Number.isFinite(options.width) && options.width > 0 ? `${options.width}px` : "100%";
    return `<svg class="qwerty-keyboard-svg" xmlns="http://www.w3.org/2000/svg" viewBox="${geometry.viewBox.join(" ")}" width="${width}" role="img" aria-label="${escape(options.plain ? layout.label || "QWERTY keyboard" : "QWERTY physical steno keyboard")}" data-layout="${escape(layout.id || "custom")}"` +
        `${options.interactive ? ' data-interactive="true"' : ""}${options.safeBrief ? ` data-brief="${escape(options.safeBrief)}"` : ""}>${elements.join("")}</svg>`;
}

