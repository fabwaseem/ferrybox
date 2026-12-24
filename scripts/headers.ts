// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Waseem Anjum
// Checks that every hand-written source file names its licence and author:
// node scripts/headers.ts, or with --write to add what is missing.
import { readdirSync, readFileSync, writeFileSync } from "node:fs";
import { extname, join, relative } from "node:path";

const root = join(import.meta.dirname, "..");
const lines = ["SPDX-License-Identifier: AGPL-3.0-only", "Copyright (C) 2026 Waseem Anjum"];
const slashes = (l: string) => `// ${l}`;
const hashes = (l: string) => `# ${l}`;
const style: Record<string, (all: string[]) => string> = {
  ".rs": (a) => a.map(slashes).join("\n"),
  ".ts": (a) => a.map(slashes).join("\n"),
  ".tsx": (a) => a.map(slashes).join("\n"),
  ".js": (a) => a.map(slashes).join("\n"),
  ".css": (a) => `/*\n${a.map((l) => ` * ${l}`).join("\n")}\n */`,
  ".html": (a) => `<!--\n${a.map((l) => `  ${l}`).join("\n")}\n-->`,
  ".py": (a) => a.map(hashes).join("\n"),
};
const skip = new Set(["node_modules", "target", "dist", "gen", "tools", ".git", ".fixtures", ".internal", "assets"]);

function* walk(dir: string): Generator<string> {
  for (const e of readdirSync(dir, { withFileTypes: true })) {
    if (skip.has(e.name)) continue;
    const p = join(dir, e.name);
    if (e.isDirectory()) yield* walk(p);
    else if (style[extname(e.name)]) yield p;
  }
}

const write = process.argv.includes("--write");
const missing: string[] = [];
for (const p of walk(root)) {
  const text = readFileSync(p, "utf8");
  if (lines.every((l) => text.slice(0, 400).includes(l))) continue;
  missing.push(relative(root, p));
  if (!write) continue;
  const head = style[extname(p)]?.(lines);
  // A first line that has to stay first.
  const first = /^(#!.*|<!doctype html>)\n/i.exec(text)?.[0] ?? "";
  writeFileSync(p, `${first}${head}\n${text.startsWith("//!") ? "\n" : ""}${text.slice(first.length)}`);
}
if (missing.length && !write) {
  console.error(`No licence header in:\n${missing.join("\n")}`);
  process.exit(1);
}
console.log(write ? `Added ${missing.length} headers` : "Every source file has its header");
