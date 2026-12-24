// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Waseem Anjum
import { describe, expect, test } from "vitest";
import { arrange, nothing, pick } from "./entries";
import { bytes, left, modeText, octal, parseMode, sameFingerprint } from "./format";
import type { Entry } from "./ipc";
import { crumbs, isInside, join, parent } from "./paths";

const e = (name: string, more: Partial<Entry> = {}): Entry => ({
  name,
  path: `/${name}`,
  kind: "file",
  linkDir: false,
  size: 1,
  mtime: 1,
  mode: null,
  owner: null,
  group: null,
  etag: null,
  ...more,
});

test("hidden files need the setting", () => {
  const all = [e("a"), e(".env"), e("desktop.ini", { hidden: true })];
  const by = { key: "name", down: false } as const;
  expect(arrange(all, by, "", false).map((x) => x.name)).toEqual(["a"]);
  expect(arrange(all, by, "", true)).toHaveLength(3);
});

describe("format", () => {
  test("bytes", () => {
    expect([0, 999, 1023, 1024, 1536, 10_240, 1018 * 1024, 1024 * 1024 - 1].map(bytes)).toEqual([
      "0 B",
      "999 B",
      "1.0 KB",
      "1.0 KB",
      "1.5 KB",
      "10 KB",
      "1.0 MB",
      "1.0 MB",
    ]);
    expect(bytes(null)).toBe("");
  });
  test("fingerprints, however they were copied", () => {
    const key = "SHA256:47DEQpj8HBSa+/TImW+5JCeuQeRkm5NMpJWZG3hSuFU";
    const bare = key.slice(7);
    for (const g of [key, bare, ` ${key}\n`, `${bare}=`, `256 ${key} root@web (ED25519)`]) {
      expect(sameFingerprint(g, key)).toBe(true);
    }
    for (const g of ["", "SHA256:", bare.slice(1), bare.toLowerCase(), `x${bare}`]) {
      expect(sameFingerprint(g, key)).toBe(false);
    }
    const hex = Array.from({ length: 32 }, (_, i) => i.toString(16).padStart(2, "0"));
    expect(sameFingerprint(`sha256 Fingerprint=${hex.join(":").toUpperCase()}`, hex.join(":"))).toBe(true);
    expect(sameFingerprint(hex.join(""), hex.join(":"))).toBe(true);
    expect(sameFingerprint([...hex].reverse().join(":"), hex.join(":"))).toBe(false);
  });
  test("time left", () => {
    expect(left(100, 10)).toBe("10 s left");
    expect(left(100, 0)).toBe("");
    expect(left(7260, 1)).toBe("2 h 1 min left");
  });
  test("modes", () => {
    expect(modeText(0o755)).toBe("rwxr-xr-x");
    expect(modeText(0o4744)).toBe("rwsr--r--");
    expect(modeText(0o1777)).toBe("rwxrwxrwt");
    expect(parseMode("0644")).toBe(0o644);
    expect(parseMode("888")).toBeNull();
    expect(octal(0o100644)).toBe("644");
  });
});

describe("paths", () => {
  test("parents of both kinds", () => {
    expect(["/", "/a", "/a/b", "C:", "C:/x"].map(parent)).toEqual(["/", "/", "/a", "/", "C:"]);
    expect(join("/", "a")).toBe("/a");
    expect(join("C:", "a")).toBe("C:/a");
  });
  test("crumbs lead back to real folders", () => {
    expect(crumbs("C:/work/a", "This PC").map((c) => c.path)).toEqual(["/", "C:", "C:/work", "C:/work/a"]);
    expect(crumbs("/srv/www", "shop").map((c) => c.path)).toEqual(["/", "/srv", "/srv/www"]);
  });
  test("inside means a whole folder name", () => {
    expect(isInside("/a", "/a/b")).toBe(true);
    expect(isInside("/a", "/ab")).toBe(false);
    expect(isInside("/", "/ab")).toBe(true);
  });
});

describe("rows", () => {
  const all = [e("b10"), e("b9", { size: 5 }), e("z", { kind: "dir" }), e(".git", { kind: "dir" }), e("a.log")];
  const names = (r: Entry[]) => r.map((x) => x.name);
  test("sort and filter", () => {
    expect(names(arrange(all, { key: "name", down: false }, "", false))).toEqual(["z", "a.log", "b9", "b10"]);
    expect(names(arrange(all, { key: "size", down: true }, "", true))).toEqual([".git", "z", "b9", "a.log", "b10"]);
    expect(names(arrange(all, { key: "name", down: false }, "*.log", false))).toEqual(["a.log"]);
    expect(names(arrange(all, { key: "name", down: false }, "(", false))).toEqual([]);
  });
  test("selection", () => {
    const rows = [e("a"), e("b"), e("c"), e("d")];
    let p = pick(rows, nothing, 1, "one");
    p = pick(rows, p, 3, "range");
    expect([...p.selected]).toEqual(["/b", "/c", "/d"]);
    p = pick(rows, p, 0, "range");
    expect([...p.selected]).toEqual(["/a", "/b"]);
    p = pick(rows, p, 0, "toggle");
    expect([...p.selected]).toEqual(["/b"]);
    expect(pick([], p, 0, "one")).toBe(nothing);
  });
});
