// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Waseem Anjum
// A short check of the release build: node e2e/release.ts
import { spawnSync } from "node:child_process";
import { mkdirSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { at, goTo, launch, pane, prepare, root, row } from "./harness.ts";

const exe = join(root, "src-tauri", "target", "release", "ferrybox.exe");
prepare();
mkdirSync(at("local", "many"), { recursive: true });
for (let i = 0; i < 20_000; i++) writeFileSync(at("local", "many", `file-${i}.txt`), "x");
const app = await launch({ FERRYBOX_DATA_DIR: at("release") }, exe);
const p = app.page;
await goTo(p, "Left", at("local", "work"));
await pane(p, "Right").getByRole("button", { name: "Open the practice site" }).click();
await row(p, "Right", "read-me-first.txt").waitFor();
await row(p, "Left", "photos").click();
await p.keyboard.press("F5");
await row(p, "Right", "photos").waitFor();
console.log("practice upload arrived; page is", p.url());
const t = performance.now();
await goTo(p, "Left", at("local", "many"));
await pane(p, "Left").getByText("20,000 items").waitFor({ timeout: 20_000 });
console.log(`20,000 files listed in ${Math.round(performance.now() - t)} ms`);
const gaps = await pane(p, "Left")
  .locator("[data-grid]")
  .evaluate(async (g) => {
    const out: number[] = [];
    let last = await new Promise<number>(requestAnimationFrame);
    for (let i = 0; i < 180; i++) {
      g.scrollTop += 300;
      const now = await new Promise<number>(requestAnimationFrame);
      out.push(now - last);
      last = now;
    }
    return out.sort((a, b) => a - b);
  });
console.log(`scrolling: median frame ${gaps[90]?.toFixed(1)} ms, 95% within ${gaps[171]?.toFixed(1)} ms`);
console.log("problems", app.problems);
await app.kill();
if (process.argv[2] === "single") {
  // Uses the normal data folder, so only run it where Ferrybox is not installed.
  const one = await launch({ FERRYBOX_DATA_DIR: "" }, exe);
  const second = spawnSync(exe, [], { timeout: 8000 });
  console.log("second start left by itself:", second.error ? "NO" : `yes, code ${second.status}`);
  await one.kill();
}
process.exit(0);
