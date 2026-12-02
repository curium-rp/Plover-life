// GUI JS tests without a browser (no npm):
//   node --test app/tests/gui.test.mjs
import assert from "node:assert/strict";
import { test } from "node:test";

// --- Engine switch against a pretend Rust side ---

const sent = [];
const hears = new Map();
const status = (running) => ({
  theory: "lapwing", state: "ready", running, entries: 0, dictionaries: [], problems: [], error: "", loadMs: 0, revision: 1,
});
const answers = {
  settings_get_all: () => JSON.stringify({ values: { "app.meta": { imported_ui: true } }, defaults: {}, error: "", notes: [] }),
  serial_ports: () => "[]",
  engine_status: () => JSON.stringify(status(true)),
  input_status: () => "{}",
  input_set_enabled: () => "null",
};

globalThis.window = Object.assign(new EventTarget(), {
  __TAURI__: {
    core: {
      invoke: async (command, args) => {
        sent.push([command, args]);
        return answers[command]?.();
      },
    },
    event: { listen: async (event, handler) => { hears.set(event, handler); return () => {}; } },
  },
});
globalThis.document = { getElementById: () => null };

const store = await import("../gui/ui/js/core/state.js");
const { startInput } = await import("../gui/ui/js/core/input.js");
const { startEngine } = await import("../gui/ui/js/core/engine.js");
const { toggleEngine } = await import("../gui/ui/js/core/actions.js");
await Promise.all([startInput(), startEngine()]);

const rustSays = (running) => hears.get("engine:status")({ payload: JSON.stringify(status(running)) });
const switches = () => sent.filter(([command]) => command === "input_set_enabled").map(([, args]) => args.on);

test("what Rust says is followed and never sent back", () => {
  sent.length = 0;
  rustSays(false);
  rustSays(true);
  rustSays(false);
  assert.equal(store.get().engineOn, false);
  assert.deepEqual(switches(), [], "an echo makes on and off chase each other");
});

test("the user's switch is sent, once", () => {
  rustSays(false);
  sent.length = 0;
  toggleEngine();
  assert.deepEqual(switches(), [true]);
  rustSays(true);
  assert.deepEqual(switches(), [true]);
  assert.equal(store.get().engineOn, true);
});

// --- Pure view helpers ---

const { duplicateTip, isModule, takeBack } = await import("../gui/ui/js/core/dictionaries.js");
const { chipsFor } = await import("../gui/ui/js/core/brace-field.js");
const { parseShortcut } = await import("../gui/ui/js/core/keycaps.js");
const { latest } = await import("../gui/ui/js/core/latest.js");
const { isPartialStenoQuery, isStenoQuery } = await import("../gui/ui/js/core/lookup.js");
const km = await import("../gui/ui/js/keymap/profiles.js");
const { strokeOf, strokeProblem } = await import("../gui/ui/js/views/word-stroke-tool.js");

const at = (dictionary, translation, file) => ({ outline: "KAT", translation, dictionary, ...(file ? { file } : {}) });

test("the duplicate tip says which dictionary wins", () => {
  const order = ["user.json", "main.json", "extra.json"];
  assert.equal(duplicateTip([], "main.json", order), null);
  const same = duplicateTip([at("main.json", "cat")], "main.json", order);
  assert.equal(same?.error, true, "the same outline in this dictionary is an error");
  const higher = duplicateTip([at("user.json", "kitten")], "main.json", order);
  assert.deepEqual([higher?.error, higher?.higher], [false, true]);
  assert.match(higher?.text ?? "", /user\.json is higher/);
  const lower = duplicateTip([at("extra.json", "cot")], "main.json", order);
  assert.deepEqual([lower?.error, lower?.higher], [false, false]);
  assert.match(lower?.text ?? "", /off \(shadowed\)/);
});

test("a dictionary from another folder is found by its stack file, not its name", () => {
  // engine_writes names it foo.json; the stack has its whole path.
  const outside = "C:/elsewhere/foo.json";
  const order = [outside, "main.json"];
  const found = [at("foo.json", "cat", outside)];
  assert.equal(duplicateTip(found, outside, order)?.error, true, "already in this dictionary");
  const tip = duplicateTip(found, "main.json", order);
  assert.deepEqual([tip?.error, tip?.higher], [false, true]);
});

test("the newest request wins", () => {
  const requests = latest();
  const first = requests.next();
  assert.equal(first(), true);
  const second = requests.next();
  assert.deepEqual([first(), second()], [false, true]);
  requests.drop();
  assert.equal(second(), false, "the screen moved on");
});

test("strokes are read as steno and checked against the theory's keys", () => {
  assert.equal(strokeOf("  kat  hraoe "), "KAT/HRAOE");
  const keys = store.activeTheory();
  assert.deepEqual(strokeProblem("", keys), { message: "No strokes yet.", quiet: true });
  assert.deepEqual(strokeProblem("KAT", keys), { message: "", quiet: true });
  assert.deepEqual(strokeProblem("KAT/", keys), { message: "A stroke is empty.", quiet: true });
  const bad = strokeProblem("QQQ", keys);
  assert.equal(bad.quiet, false);
  assert.match(bad.message, /“QQQ” isn't a stroke of/);
});

test("rule modules are told apart, and Undo without a batch does nothing", async () => {
  assert.equal(isModule("emily-symbols.py"), true);
  assert.equal(isModule("main.json"), false);
  assert.equal(await takeBack("lapwing", "main.json", 0), null);
  assert.equal(await takeBack("lapwing", "main.json", undefined), null);
});

test("km.boardSvg renders the classic steno board across states", () => {
  const lapwing = km.getProfile("lapwing");
  const svg = km.boardSvg(lapwing);

  assert.match(svg, /^<svg class="steno-pad steno-pad--editor" viewBox="0 0 215 113" role="img" aria-label="Steno board">/);
  assert.match(svg, /<path class="steno-key"/);
  assert.doesNotMatch(svg, /key-board--steno|board-row/);

  for (const id of km.POSITIONS.keys()) {
    assert.match(svg, new RegExp(`data-switch="${id}" data-key-id="${id}"`), `missing position ${id}`);
  }
  assert.match(svg, /<g class="steno-key-group is-idle is-dim" data-switch="numberBar" data-key-id="numberBar">.*?<text class="steno-key-label"[^>]*>#<\/text>/);
  assert.match(svg, /<g class="steno-key-group is-idle is-number" data-switch="leftSUpper" data-key-id="leftSUpper">.*?<text class="steno-key-label"[^>]*>#<\/text>/);

  const custom = {
    ...lapwing,
    hideLeftStar: true,
    keyMap: { ...lapwing.keyMap, leftT: "-F", leftK: "" },
  };
  const interactive = km.boardSvg(custom, { interactive: true, selected: "leftT" });
  assert.match(interactive, /^<svg class="steno-pad steno-pad--editor" viewBox="0 0 215 113" role="group"/);
  assert.match(interactive, /<g class="steno-key-group is-idle is-remapped is-selected" data-switch="leftT" data-key-id="leftT" role="button" tabindex="-1" aria-label="Left T sends -F" aria-pressed="true">.*?<text class="steno-key-label"[^>]*>-F<\/text>/);
  assert.match(interactive, /<g class="steno-key-group is-idle is-off" data-switch="leftK" data-key-id="leftK" role="button" tabindex="-1" aria-label="Left K sends nothing" aria-pressed="false">.*?<text class="steno-key-label"[^>]*>–<\/text>/);
  assert.match(interactive, /<g class="steno-key-group is-idle" data-switch="leftStarUpper" data-key-id="leftStarUpper" role="button" tabindex="-1" aria-label="Left star, top sends \*" aria-pressed="false">/);
});

test("chipsFor includes word, shortcut, and command chips everywhere", () => {
  const labels = chipsFor().map((c) => c.label);
  for (const want of ["{^}", "{-|}", "{#…}", "{PLOVER:…}", "{MODE:…}"]) {
    assert.ok(labels.includes(want), `missing chip ${want}`);
  }
});

test("parseShortcut handles single/repeated combos and rejects multi-combo sequences", () => {
  assert.deepEqual(parseShortcut("{#Control_L(c)}"), {
    combo: "Control_L(c)", repeat: 1, before: false, after: false, glueEach: false,
  });
  assert.deepEqual(parseShortcut("{#Left}{^}{#Left}{^}"), {
    combo: "Left", repeat: 2, before: false, after: false, glueEach: true,
  });
  assert.equal(parseShortcut("{#Control_L(c)}{^}{#Control_L(v)}"), null);
});

test("isStenoQuery and isPartialStenoQuery tell steno outlines from words", () => {
  const theory = store.activeTheory();
  for (const ok of ["KAT", "KAT/-S", "#S", "STPH-RB", "*", "-S", "1-9"]) {
    assert.equal(isStenoQuery(ok, theory), true, `expected steno: ${ok}`);
    assert.equal(isPartialStenoQuery(ok, theory), true, `expected partial steno: ${ok}`);
  }
  for (const no of ["", "   ", "-", "cat", "Cat", "CAT", "hello world", "19", "123", "KAT/"]) {
    assert.equal(isStenoQuery(no, theory), false, `expected not complete steno: ${no}`);
  }
  for (const partial of ["", "KAT/", "KAT/-", "-", "19"]) {
    assert.equal(isPartialStenoQuery(partial, theory), true, `expected compatible with Raw: ${partial}`);
  }
  for (const bounce of ["cat", "KAt", "CAT", "hello world", "KAT cat", "KAT//"]) {
    assert.equal(isPartialStenoQuery(bounce, theory), false, `expected bounce to Words: ${bounce}`);
  }
});

const { apply: applySettings } = await import("../gui/ui/js/core/settings-store.js");
const { describeStroke } = await import("../gui/ui/js/tape/keys.js");

test("describeStroke formats shortcuts as keycaps and gives commands a repeat key", () => {
  const base = { id: 1, outline: "#TPH-RB", tape: "# T P H       R B      ", english: "{#Control_L(Left)}{^}", undid: null, output: [{ type: "combo", combo: "Control_L(Left)" }], error: "", running: true };
  const cmd1 = describeStroke(base);
  const cmd2 = describeStroke({ ...base, id: 2 });
  assert.equal(cmd1.shortcut?.combo, "Control_L(Left)");
  assert.equal(cmd1.kind, "is-shortcut");
  assert.ok(cmd1.repeatKey && cmd1.repeatKey === cmd2.repeatKey, "same repeated shortcut reuses the line");
  assert.match(cmd1.title, /Ctrl \+ ←/);

  const otherCmd = describeStroke({ ...base, id: 3, outline: "#TPH-BG", tape: "# T P H        B G     ", english: "{#Control_L(Right)}{^}", output: [{ type: "combo", combo: "Control_L(Right)" }] });
  assert.notEqual(otherCmd.repeatKey, cmd1.repeatKey, "different shortcut starts a new line");

  const keyComboSyntax = describeStroke({ ...base, english: "{:key_combo:BackSpace}", output: [{ type: "combo", combo: "BackSpace" }] });
  assert.equal(keyComboSyntax.shortcut?.combo, "BackSpace");
  assert.ok(keyComboSyntax.repeatKey);

  const undo = describeStroke({ id: 4, outline: "*", tape: "          *            ", english: null, undid: [1], output: [{ type: "backspace", count: 3 }], error: "", running: true });
  assert.equal(undo.kind, "is-undo");
  assert.ok(undo.repeatKey, "held undo reuses the * line");

  const word = describeStroke({ id: 5, outline: "KAT", tape: "   K    A          T   ", english: "cat", undid: null, output: [{ type: "text", text: " cat" }], error: "", running: true });
  assert.equal(word.shortcut, null);
  assert.equal(word.repeatKey, null, "normal words always append a new line");
});

test("startup mode, tray click, and close defaults map cleanly from Rust zones", () => {
  assert.deepEqual(store.SETTINGS_DEFAULTS.startup, {
    launchAtLogin: false,
    engineOnLaunch: true,
    startupBehavior: "open_gui",
    landing: "home",
    appMode: "gui",
    closeAction: "ask",
    trayClick: "double",
    consoleExit: "ask",
  });
  const target = { settings: { startup: { ...store.SETTINGS_DEFAULTS.startup } } };
  applySettings(target, {
    "app.startup": {
      launch_at_login: true,
      startup_behavior: "tray_headless",
      app_mode: "headless",
      close_action: "quit",
      tray_click: "single",
      console_exit: "tray",
    },
  });
  assert.deepEqual(target.settings.startup, {
    launchAtLogin: true,
    engineOnLaunch: true,
    startupBehavior: "tray_headless",
    landing: "home",
    appMode: "headless",
    closeAction: "quit",
    trayClick: "single",
    consoleExit: "tray",
  });
});
