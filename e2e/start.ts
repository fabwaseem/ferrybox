// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Waseem Anjum
// Time from starting the release build until its file list can be used: node e2e/start.ts
import { join } from "node:path";
import { at, launch, pane, prepare, root } from "./harness.ts";

const exe = join(root, "src-tauri", "target", "release", "ferrybox.exe");
prepare();
const times: number[] = [];
for (let i = 0; i < 6; i++) {
  const t = Date.now();
  const app = await launch({ FERRYBOX_DATA_DIR: at("release") }, exe);
  await pane(app.page, "Left").getByRole("row").nth(1).waitFor();
  const seen = Date.now() - t;
  // What the page itself says, without the time the test needs to attach.
  const own = await app.page.evaluate(() => Math.round(performance.getEntriesByType("paint").at(-1)?.startTime ?? 0));
  times.push(seen);
  console.log(`usable after ${seen} ms; first paint ${own} ms after the page began to load`);
  await app.kill();
}
console.log("median", times.sort((a, b) => a - b)[3], "ms");
process.exit(0);
