// Geometry uses key units, not pixels. Rows advance by key width; row x/y and
// per-key x/y offsets support row stagger, column stagger and split layouts.
const key = (code, label, w = 1) => ({ code, label, w });
export const DEFAULT_QWERTY_LAYOUT = {
    id: "ansi-60", label: "QWERTY keyboard", unit: 40, gap: 3, padding: 2,
    rows: [
        { keys: [key("Backquote", "`"), ...Array.from("1234567890", n => key(`Digit${n}`, n)),
            key("Minus", "-"), key("Equal", "="), key("Backspace", "Backspace", 2)] },
        { keys: [key("Tab", "Tab", 1.5), ...Array.from("QWERTYUIOP", c => key(`Key${c}`, c)),
            key("BracketLeft", "["), key("BracketRight", "]"), key("Backslash", "\\", 1.5)] },
        { keys: [key("CapsLock", "Caps", 1.75), ...Array.from("ASDFGHJKL", c => key(`Key${c}`, c)),
            key("Semicolon", ";"), key("Quote", "'"), key("Enter", "Enter", 2.25)] },
        { keys: [key("ShiftLeft", "Shift", 2.25), ...Array.from("ZXCVBNM", c => key(`Key${c}`, c)),
            key("Comma", ","), key("Period", "."), key("Slash", "/"), key("ShiftRight", "Shift", 2.75)] },
        { keys: [key("ControlLeft", "Ctrl", 1.25), key("MetaLeft", "Meta", 1.25), key("AltLeft", "Alt", 1.25),
            key("Space", "Space", 6.25), key("AltRight", "Alt", 1.25), key("MetaRight", "Meta", 1.25),
            key("ContextMenu", "Menu", 1.25), key("ControlRight", "Ctrl", 1.25)] },
    ],
};

// Freeze the preset, not caller-owned layouts. Customize by copying its rows.
for (const row of DEFAULT_QWERTY_LAYOUT.rows) {
    row.keys.forEach(Object.freeze); Object.freeze(row.keys); Object.freeze(row);
}
Object.freeze(DEFAULT_QWERTY_LAYOUT.rows); Object.freeze(DEFAULT_QWERTY_LAYOUT);

/** Resolve a code-defined layout into SVG rectangles and a complete viewBox.
 * Key x/y are offsets within the row (x overrides automatic placement).
 * w/h are key units; rotation is degrees about the key's center.
 */
export function resolveQwertyLayout(layout = DEFAULT_QWERTY_LAYOUT) {
    const unit = layout.unit ?? 40, gap = layout.gap ?? 3, padding = layout.padding ?? 2;
    if (!Number.isFinite(unit) || unit <= 0 || !Number.isFinite(gap) || gap < 0 || gap >= unit ||
        !Number.isFinite(padding) || padding < 1 || !Array.isArray(layout.rows) || !layout.rows.length)
        throw new TypeError("Invalid QWERTY layout dimensions");
    const keys = [], identities = new Set();
    let minX = Infinity, minY = Infinity, maxX = -Infinity, maxY = -Infinity;
    for (const [rowIndex, row] of layout.rows.entries()) {
        if (!Array.isArray(row.keys) || ![row.x ?? 0, row.y ?? rowIndex].every(Number.isFinite))
            throw new TypeError("Invalid QWERTY row");
        let cursor = 0;
        for (const spec of row.keys) {
            const x = ((row.x ?? 0) + (spec.x ?? cursor)) * unit;
            const y = ((row.y ?? rowIndex) + (spec.y ?? 0)) * unit;
            const w = (spec.w ?? 1) * unit - gap, h = (spec.h ?? 1) * unit - gap;
            const rotation = spec.rotation ?? 0;
            const id = spec.id ?? spec.code;
            if (typeof spec.code !== "string" || !spec.code || typeof id !== "string" || !id || identities.has(id) ||
                ![spec.x ?? cursor, spec.y ?? 0, spec.w ?? 1, spec.h ?? 1, x, y, w, h, rotation].every(Number.isFinite) || w <= 0 || h <= 0)
                throw new TypeError(`Invalid or duplicate QWERTY key: ${spec.code}`);
            identities.add(id);
            const cx = x + w / 2, cy = y + h / 2, radians = rotation * Math.PI / 180;
            const bw = Math.abs(w * Math.cos(radians)) + Math.abs(h * Math.sin(radians));
            const bh = Math.abs(w * Math.sin(radians)) + Math.abs(h * Math.cos(radians));
            minX = Math.min(minX, cx - bw / 2); maxX = Math.max(maxX, cx + bw / 2);
            minY = Math.min(minY, cy - bh / 2); maxY = Math.max(maxY, cy + bh / 2);
            keys.push({ ...spec, id, label: spec.label ?? spec.code, x, y, w, h, rotation });
            cursor = (spec.x ?? cursor) + (spec.w ?? 1);
        }
    }
    if (!keys.length) throw new TypeError("QWERTY layout needs at least one key");
    return { keys, viewBox: [minX - padding, minY - padding, maxX - minX + 2 * padding, maxY - minY + 2 * padding] };
}

const aliases = { BKSP: "Backspace", BACKSPACE: "Backspace", SPACE: "Space", " ": "Space", "↵": "Enter", ENTER: "Enter",
    TAB: "Tab", CAPS: "CapsLock", "`": "Backquote", "~": "Backquote", "-": "Minus", "_": "Minus", "=": "Equal", "+": "Equal",
    "[": "BracketLeft", "{": "BracketLeft", "]": "BracketRight", "}": "BracketRight", "\\": "Backslash", "|": "Backslash",
    ";": "Semicolon", ":": "Semicolon", "'": "Quote", '"': "Quote", ",": "Comma", "<": "Comma", ".": "Period", ">": "Period",
    "/": "Slash", "?": "Slash" };
for (const [i, symbol] of [...")!@#$%^&*("].entries()) aliases[symbol] = `Digit${i}`;

/** Prefer KeyboardEvent.code; legacy physical-label sets remain supported. */
export function qwertyKeyCode(value) {
    const name = String(value ?? "");
    if (/^[a-z]$/i.test(name)) return `Key${name.toUpperCase()}`;
    if (/^[0-9]$/.test(name)) return `Digit${name}`;
    return Object.hasOwn(aliases, name) ? aliases[name] : Object.hasOwn(aliases, name.toUpperCase()) ? aliases[name.toUpperCase()] : name;
}

export function qwertyEventCode(event) {
    return event.code && event.code !== "Unidentified" ? event.code : qwertyKeyCode(event.key);
}
