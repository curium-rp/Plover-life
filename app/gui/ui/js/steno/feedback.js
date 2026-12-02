// @ts-check
import { parseStrokeKeys, normalizeOutline } from "./keys.js";

/** @template [T=string] @typedef {{correct: T[], extra: T[], missing: T[]}} KeyComparison */
/** @typedef {KeyComparison & {available: boolean}} StrokeComparison */

// Shared set comparison for keyboard geometry and paper-tape columns.
/** @template T @param {Iterable<T>} expected @param {Iterable<T>} actual @returns {KeyComparison<T>} */
export function compareKeys(expected, actual) {
    const want = new Set(expected), got = new Set(actual);
    return { correct: [...got].filter(key => want.has(key)),
        extra: [...got].filter(key => !want.has(key)), missing: [...want].filter(key => !got.has(key)) };
}

// Callers supply linked physical strokes. Missing raw evidence is represented
// as unavailable, rather than deriving a key press from translated text.
/** @param {string} expected @param {string} actual @returns {StrokeComparison} */
export function compareStrokes(expected, actual) {
    const want = parseStrokeKeys(normalizeOutline(expected)), got = parseStrokeKeys(normalizeOutline(actual));
    if (!want || !got) return { available: false, correct: [], extra: [], missing: [] };
    return { available: true, ...compareKeys(want, got) };
}
