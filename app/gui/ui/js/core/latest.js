// @ts-check
// Newest request wins: a screen asks again before an older answer is back
// (typing, a store change, a click), and only the newest answer may draw.

/**
 * @returns {{ next: () => () => boolean, drop: () => void }} `next()` starts
 * a request and returns its check: true while no newer one was started.
 * `drop()`: no answer asked for so far may draw (the screen moved on).
 */
export function latest() {
  let seq = 0;
  return {
    next() {
      const mine = ++seq;
      return () => mine === seq;
    },
    drop() {
      seq++;
    },
  };
}
