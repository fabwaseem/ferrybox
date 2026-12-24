// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Waseem Anjum
import { afterEach, expect, test, vi } from "vitest";

/** Loads the module as a computer with this browser name would. */
async function on(userAgent: string) {
  vi.resetModules();
  vi.stubGlobal("navigator", { userAgent });
  return { ...(await import("./system")), ...(await import("./paths")) };
}
afterEach(() => vi.unstubAllGlobals());

const key = (o: object) => ({ key: "k", ctrlKey: false, metaKey: false, ...o });

test("a Mac uses Cmd, its own words and slashes", async () => {
  const m = await on("Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15");
  expect(m.keyText("Ctrl+Shift+D")).toBe("⌘⇧D");
  expect(m.keyText("Ctrl+Tab")).toBe("Ctrl+Tab");
  expect(m.keyText("Delete")).toBe("⌘⌫");
  expect(m.isMod(key({ metaKey: true }))).toBe(true);
  expect(m.isMod(key({ ctrlKey: true }))).toBe(false);
  expect(m.isDelete(key({ key: "Backspace", metaKey: true }))).toBe(true);
  expect(m.words.reveal).toBe("Show in Finder");
  expect(m.localPath("/Users/me")).toBe("/Users/me");
});

test("Windows keeps Ctrl and backslashes", async () => {
  const w = await on("Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36");
  expect(w.keyText("Ctrl+D")).toBe("Ctrl+D");
  expect(w.isDelete(key({ key: "Backspace", metaKey: true }))).toBe(false);
  expect(w.localPath("C:/work")).toBe("C:\\work");
  expect(w.localPath("C:")).toBe("C:\\");
  expect(w.words.vault).toBe("Windows Credential Manager");
});

test("Linux uses Ctrl and slashes", async () => {
  const l = await on("Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/605.1.15");
  expect(l.keyText("Ctrl+D")).toBe("Ctrl+D");
  expect(l.localPath("/home/me")).toBe("/home/me");
  expect(l.words.here).toBe("This computer");
});
