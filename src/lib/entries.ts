// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Waseem Anjum
import type { Entry } from "./ipc";

export type SortKey = "name" | "size" | "mtime" | "mode";
export interface Sort {
  key: SortKey;
  down: boolean;
}

export const isDir = (e: Pick<Entry, "kind" | "linkDir">) => e.kind === "dir" || (e.kind === "symlink" && e.linkDir);

const collator = new Intl.Collator(undefined, { numeric: true, sensitivity: "base" });

/** Folders first, then the chosen column; names break ties so rows never jump. */
export function arrange(all: Entry[], sort: Sort, filter: string, hidden: boolean): Entry[] {
  const words = filter.trim().toLowerCase();
  const wild = /[*?]/.test(words)
    ? new RegExp(
        `^${words
          .replace(/[.+^${}()|[\]\\]/g, "\\$&")
          .replaceAll("*", ".*")
          .replaceAll("?", ".")}$`,
      )
    : null;
  const out = all.filter((e) => {
    if (!hidden && (e.hidden || e.name.startsWith("."))) return false;
    if (!words) return true;
    const n = e.name.toLowerCase();
    return wild ? wild.test(n) : n.includes(words);
  });
  const sign = sort.down ? -1 : 1;
  return out.sort((a, b) => {
    const d = Number(isDir(b)) - Number(isDir(a));
    if (d) return d;
    if (sort.key !== "name") {
      const c = (a[sort.key] ?? -1) - (b[sort.key] ?? -1);
      if (c) return c * sign;
      return collator.compare(a.name, b.name);
    }
    return (collator.compare(a.name, b.name) || (a.name < b.name ? -1 : 1)) * sign;
  });
}

export interface Picked {
  selected: ReadonlySet<string>;
  cursor: string | null;
  anchor: string | null;
}
export const nothing: Picked = { selected: new Set(), cursor: null, anchor: null };

/** What a click or arrow key does to the selection. */
export function pick(rows: Entry[], now: Picked, to: number, how: "one" | "range" | "toggle" | "move"): Picked {
  const e = rows[Math.max(0, Math.min(rows.length - 1, to))];
  if (!e) return nothing;
  if (how === "move") return { ...now, cursor: e.path };
  if (how === "toggle") {
    const selected = new Set(now.selected);
    if (!selected.delete(e.path)) selected.add(e.path);
    return { selected, cursor: e.path, anchor: e.path };
  }
  if (how === "range") {
    const from = rows.findIndex((r) => r.path === (now.anchor ?? now.cursor));
    const at = rows.indexOf(e);
    const [a, b] = from < 0 ? [at, at] : [Math.min(from, at), Math.max(from, at)];
    return {
      selected: new Set(rows.slice(a, b + 1).map((r) => r.path)),
      cursor: e.path,
      anchor: rows[from < 0 ? at : from]?.path ?? e.path,
    };
  }
  return { selected: new Set([e.path]), cursor: e.path, anchor: e.path };
}
