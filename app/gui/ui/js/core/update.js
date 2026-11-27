// @ts-check
// One-time GitHub Releases update notice and external repository links.

import { inTauri, invoke } from "./tauri.js";
import { toast, toastError } from "./toast.js";

export const REPO_URL = "https://github.com/curium-rp/Plover-life";
export const RELEASES_URL = "https://github.com/curium-rp/Plover-life/releases";

const LATEST_API_URL = "https://api.github.com/repos/curium-rp/Plover-life/releases/latest";
const SEEN_KEY = "plover-life.update.seen";

let currentVersion = "0.1.0";
/** @type {{ version: string, releaseUrl: string } | null} */
let available = null;
/** @type {Set<(u: { version: string, releaseUrl: string } | null) => void>} */
const listeners = new Set();

async function resolveAppVersion() {
  if (typeof window === "undefined") return currentVersion;
  try {
    const ver = await /** @type {any} */ (window).__TAURI__?.app?.getVersion?.();
    if (typeof ver === "string" && ver.trim()) {
      currentVersion = ver.trim().replace(/^v/i, "");
    }
  } catch {
    // Keep fallback version when outside Tauri or permission is unavailable.
  }
  return currentVersion;
}

export function getAppVersion() {
  return currentVersion;
}

export function getAvailableUpdate() {
  return available;
}

/**
 * Subscribes to available-update state changes.
 * @param {(u: { version: string, releaseUrl: string } | null) => void} fn
 * @returns {() => void}
 */
export function onUpdateAvailable(fn) {
  listeners.add(fn);
  return () => listeners.delete(fn);
}

/** @param {{ version: string, releaseUrl: string } | null} info */
function setAvailable(info) {
  available = info;
  for (const fn of listeners) fn(available);
}

/** @param {string} url */
export function openExternal(url) {
  if (inTauri) {
    invoke("open_url", { url }).catch(toastError);
  } else {
    window.open(url, "_blank", "noopener");
  }
}

/** @param {string} tag */
function parseVersion(tag) {
  const match = String(tag).trim().replace(/^v/i, "").match(/^(\d+)\.(\d+)\.(\d+)/);
  return match ? [Number(match[1]), Number(match[2]), Number(match[3])] : null;
}

/**
 * Returns `true` iff `remoteTag` is strictly newer than `current`.
 * @param {string} remoteTag
 * @param {string} [current]
 */
export function isNewer(remoteTag, current = currentVersion) {
  const r = parseVersion(remoteTag);
  const c = parseVersion(current);
  if (!r || !c) return false;
  for (let i = 0; i < 3; i += 1) {
    if (r[i] !== c[i]) return r[i] > c[i];
  }
  return false;
}

/** @returns {Promise<{ version: string, releaseUrl: string } | null>} */
async function fetchLatestRelease() {
  const res = await fetch(LATEST_API_URL, {
    headers: { Accept: "application/vnd.github+json" },
  });
  if (!res.ok) return null;
  const data = /** @type {{ tag_name?: string, html_url?: string } | null} */ (await res.json());
  if (!data?.tag_name) return null;
  const version = String(data.tag_name).trim().replace(/^v/i, "");
  const releaseUrl = typeof data.html_url === "string" && data.html_url.startsWith(REPO_URL)
    ? data.html_url
    : RELEASES_URL;
  return { version, releaseUrl };
}

/** Silently checks once after launch and notifies once per newly seen version. */
export function checkForUpdateOnStart() {
  if (typeof window === "undefined") return;
  resolveAppVersion();
  if (typeof fetch !== "function") return;
  window.setTimeout(async () => {
    try {
      await resolveAppVersion();
      const latest = await fetchLatestRelease();
      if (!latest || !isNewer(latest.version, currentVersion)) {
        setAvailable(null);
        return;
      }
      setAvailable(latest);
      try {
        if (window.localStorage?.getItem(SEEN_KEY) === latest.version) return;
        window.localStorage?.setItem(SEEN_KEY, latest.version);
      } catch {
        // Ignore storage errors and still notify once this run.
      }
      toast(`Plover-life v${latest.version} is available`, {
        tone: "info",
        ms: 10000,
        action: { label: "Releases", run: () => openExternal(latest.releaseUrl) },
      });
    } catch {
      // Fail silently when offline or when repo is unavailable/404.
    }
  }, 3000);
}

/** Checks GitHub Releases on demand from the About popover. */
export async function checkForUpdateManual() {
  try {
    await resolveAppVersion();
    const latest = await fetchLatestRelease();
    if (!latest) {
      toast("Could not check for updates right now.", {
        action: { label: "Open releases", run: () => openExternal(RELEASES_URL) },
      });
      return;
    }
    if (isNewer(latest.version, currentVersion)) {
      setAvailable(latest);
      try {
        window.localStorage?.setItem(SEEN_KEY, latest.version);
      } catch {
        // Ignore storage errors.
      }
      toast(`Plover-life v${latest.version} is available`, {
        tone: "info",
        ms: 10000,
        action: { label: "Open releases", run: () => openExternal(latest.releaseUrl) },
      });
    } else {
      setAvailable(null);
      toast(`You're on the latest version (v${currentVersion}).`, { tone: "success" });
    }
  } catch {
    toast("Could not check for updates right now.", {
      action: { label: "Open releases", run: () => openExternal(RELEASES_URL) },
    });
  }
}
