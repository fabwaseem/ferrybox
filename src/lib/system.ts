// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Waseem Anjum

// What differs between Windows, macOS and Linux in the window: words, keys and paths.

const agent = navigator.userAgent;
export const os: "windows" | "mac" | "linux" = /Windows NT/.test(agent)
  ? "windows"
  : /Macintosh/.test(agent)
    ? "mac"
    : "linux";

const per = <T>(windows: T, mac: T, linux: T) => ({ windows, mac, linux })[os];

export const words = {
  here: per("This PC", "This Mac", "This computer"),
  thisOne: per("this PC", "this Mac", "this computer"),
  trash: per("Recycle Bin", "Trash", "Trash"),
  toTrash: per("the Recycle Bin", "the Trash", "the trash"),
  vault: per("Windows Credential Manager", "the macOS Keychain", "your system's keyring"),
  system: per("Windows", "macOS", "the system"),
  reveal: per("Show in Explorer", "Show in Finder", "Show in its folder"),
};

/** The main modifier: Cmd on a Mac, Ctrl elsewhere. */
export const isMod = (e: { ctrlKey: boolean; metaKey: boolean }) => (os === "mac" ? e.metaKey : e.ctrlKey);

/** Mac keyboards have no Delete key of their own, so Cmd+Backspace does its job, as in Finder. */
export const isDelete = (e: { key: string; metaKey: boolean }) =>
  e.key === "Delete" || (os === "mac" && e.metaKey && e.key === "Backspace");

/** A shortcut as people on this system write it. */
export const keyText = (keys: string) =>
  os === "mac" && keys !== "Ctrl+Tab"
    ? keys
        .replace("Ctrl+", "⌘")
        .replace("Alt+", "⌥")
        .replace("Shift+", "⇧")
        .replace("Delete", "⌘⌫")
        .replace("Backspace", "⌫")
        .replace("Enter", "↩")
    : keys;
