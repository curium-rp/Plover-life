# WebSocket API

Plover-life exposes a localhost-only WebSocket server (`ws://127.0.0.1:8765` by default) so external tools can receive live **raw strokes** and **translated output**, look up outlines, or temporarily mute OS typing.

This is Plover-life's own minimal JSON protocol (not Plover's `plover_websocket_server`).

## Enabling

The server is **off by default**. Turn it on in the **Extensions** screen, or from the console:

```sh
ext on
ext port 8765   # optional (1024–65535)
```

## Pairing & Authentication

Every client must authenticate with a `hello` message within **5 seconds** of connecting (single text JSON frames only, max 16 KiB, up to 8 clients).

1. **First time (pairing):** Click **Pair new app** in the Extensions screen (or run `ext pair`) to get a 2-minute code (`XXXX-XXXX`).
2. Send `hello` with the code:
   ```json
   { "type": "hello", "v": 1, "app": "MyTool", "code": "K7QM-2XPD" }
   ```
3. Approve the popup in Plover-life (or run `ext approve` within 60 s).
4. Plover-life replies once with `paired` — **save the `key`** (only its SHA-256 hash is stored):
   ```json
   { "type": "paired", "appId": "3f9c1a7be2d04411", "key": "<64 hex chars>" }
   ```
5. **Next time:** Connect using the saved key:
   ```json
   { "type": "hello", "v": 1, "app": "MyTool", "key": "<64 hex chars>" }
   ```

After authentication, Plover-life sends `welcome` followed by `status`. Browser clients are locked to the `Origin` they paired from; native clients omit `Origin`.

## Client → Server Requests

All messages are JSON objects with a `"type"` field. Requests may include an optional `"req"` string (up to 32 chars) which is echoed in the reply.

| `type` | Fields | Permission | Reply |
|---|---|---|---|
| `subscribe` | `strokes`, `output`, `status` (bools; omitted fields stay unchanged) | `strokes` / `output` | `reply { subscribed }` |
| `get_status` | — | — | `status` |
| `mute_os` | `muted` (bool) | `mute` | `reply { muted }` + `status` |
| `lookup` | `text`, optional `limit` (1–50, default 10) | — | `reply { results }` |
| `ping` | — | — | `pong` |

All permitted streams start subscribed after `welcome`.

**Practice mute (`mute_os`):** When `muted: true`, the engine still translates and streams `output` events, but nothing is typed into the OS. Undo history is cleared on mute/unmute, and mute clears automatically if the client disconnects, is paused, or loses permission.

Reply shape:

```json
{ "type": "reply", "req": "m1", "ok": true, "muted": true }
{ "type": "reply", "req": "x1", "ok": false, "error": "Not allowed: mute" }
```

## Server → Client Events

**`welcome`** — capabilities and active subscriptions:
```json
{
  "type": "welcome", "v": 1, "appId": "3f9c1a7be2d04411", "app": "MyTool",
  "server": "plover-life", "version": "0.1.0",
  "allow": { "strokes": true, "output": true, "mute": true },
  "subscribed": { "strokes": true, "output": true, "status": true }
}
```

**`stroke`** — raw chord as soon as released (before translation):
```json
{
  "type": "stroke", "id": 42, "outline": "PAEURP",
  "keys": ["P-", "A-", "E-", "U-", "-R", "-P"],
  "source": "keyboard", "time": 1732435200123
}
```
`source` is `"keyboard"`, `"gemini_pr"`, or `"plover_hid"`. `time` is Unix ms.

**`output`** — translated result matching the `stroke` `id`:
```json
{
  "type": "output", "id": 42, "outline": "PAEURP", "english": "paper",
  "output": [{ "type": "text", "text": " paper" }],
  "undid": null, "running": true, "muted": false, "error": ""
}
```
Each item in `output` is one of `{ "type": "text", "text": "..." }`, `{ "type": "backspace", "count": N }`, or `{ "type": "combo", "combo": "..." }`. On an undo stroke, `undid` lists the undone stroke IDs.

**`status`** — sent on connect, on `get_status`, and when engine/machine/mute changes:
```json
{
  "type": "status", "theory": "plover", "engine": "ready", "running": true,
  "machine": "keyboard", "connection": "connected",
  "muted": false, "mutedBy": ""
}
```

**`allow`** — sent if the user changes this app's permissions while connected:
```json
{ "type": "allow", "strokes": true, "output": false, "mute": true }
```

## Close Codes

| Code | Meaning |
|---|---|
| `1001` | Server stopped or Plover-life closing |
| `1006` | Connection dropped (or client fell behind the 256-event queue) |
| `4000` | Missing/invalid `hello` or unsupported version |
| `4001` | Unknown key (re-pair) |
| `4002` | Wrong or expired pairing code |
| `4003` | App is paused by the user |
| `4004` | Key was reset or app forgotten (re-pair) |
| `4005` | `Origin` does not match the paired origin |
| `4006` | Pairing denied or timed out (60 s) |
| `4009` | Too many connected clients (max 8) |

## Quick Example (JavaScript)

```js
const ws = new WebSocket("ws://127.0.0.1:8765");

ws.onopen = () => {
  ws.send(JSON.stringify({ type: "hello", v: 1, app: "MyTool", key: "<saved-key>" }));
};

ws.onmessage = (event) => {
  const msg = JSON.parse(event.data);
  if (msg.type === "stroke") console.log("Stroke:", msg.outline, msg.keys);
  if (msg.type === "output") console.log("Output:", msg.english, msg.output);
};
```
