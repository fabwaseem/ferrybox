// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Waseem Anjum
import { expect, test } from "vitest";
import type { SyncRow, Trip } from "@/lib/ipc";
import { keysOf } from "./commands/commands";
import { score } from "./commands/Palette";
import { effect, tally, tripTitle } from "./log/LogbookDialog";
import { heading } from "./queue/Strip";
import { totals } from "./sync/SyncDialog";

test("files cross the strip from the pane they came from", () => {
  const a = (srcSite: number, dstSite: number) => ({ srcSite, dstSite });
  expect(heading(a(0, 3), 0, 3)).toBe("right");
  expect(heading(a(3, 0), 0, 3)).toBe("left");
  expect(heading(a(0, 3), 3, 0)).toBe("left");
  // Panes moved on: uploads still go right.
  expect(heading(a(0, 9), 4, 5)).toBe("right");
  expect(heading(a(9, 0), 4, 5)).toBe("left");
  expect(heading(a(0, 3), 0, 0)).toBe("right");
});

test("sync totals follow the user's changes", () => {
  const entry = { size: 100 } as SyncRow["left"];
  const row = (action: SyncRow["action"], left = entry, right: SyncRow["right"] = null): SyncRow => ({
    path: "a",
    dir: false,
    left,
    right,
    action,
    reason: "",
    stranger: false,
    allowed: [],
  });
  const rows = [
    row("copyRight"),
    row("copyRight", entry, entry),
    row("deleteRight", null, entry),
    row("conflict", entry, entry),
  ];
  expect(totals(rows, new Map())).toMatchObject({ copy: 2, delete: 1, conflict: 1, bytes: 200, replaced: 1 });
  expect(
    totals(
      rows,
      new Map([
        [2, "none"],
        [3, "copyLeft"],
      ]),
    ),
  ).toMatchObject({ copy: 3, delete: 0, conflict: 0, none: 1, bytes: 300, replaced: 2 });
});

test("palette scoring needs every word and prefers starts", () => {
  expect(score("Open Bakery server", "bak open")).toBeGreaterThan(0);
  expect(score("Open Bakery server", "open x")).toBe(0);
  expect(score("Refresh", "re")).toBeGreaterThan(score("Compare folders", "re"));
});

test("key names", () => {
  const k = (key: string, m: Partial<KeyboardEvent> = {}) =>
    keysOf({ key, ctrlKey: false, altKey: false, shiftKey: false, ...m } as KeyboardEvent);
  expect(k("k", { ctrlKey: true })).toBe("Ctrl+K");
  expect(k("C", { ctrlKey: true, shiftKey: true })).toBe("Ctrl+Shift+C");
  expect(k(" ")).toBe("Space");
  expect(k("ArrowLeft", { altKey: true })).toBe("Alt+Left");
});

test("the logbook says what happened in plain words", () => {
  const t = (x: Partial<Trip>) =>
    ({
      kind: "copy",
      route: null,
      added: 0,
      replaced: 0,
      deleted: 0,
      folders: 0,
      sample: "/www/index.html",
      ...x,
    }) as Trip;
  expect(tripTitle(t({ kind: "edit", replaced: 1 }))).toBe("Edited index.html");
  expect(tripTitle(t({ kind: "sync", route: "Bakery", replaced: 2, added: 1 }))).toBe("Delivered 3 files");
  expect(tripTitle(t({ kind: "sync", note: "Spring menu", replaced: 2 }))).toBe("Spring menu");
  expect(tripTitle(t({ folders: 1 }))).toBe("Copied 1 folder");
  expect(tally(t({ replaced: 2, deleted: 1 }))).toBe("2 replaced, 1 deleted");
  expect(effect({ what: "add", standing: "ready" })).toBe("Is removed again");
  expect(effect({ what: "delete", standing: "notKept" })).toBe("No old version");
});
