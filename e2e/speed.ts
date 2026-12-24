// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Waseem Anjum
// Deliveries in the release build, against the SFTP server of the tests on this
// PC: node e2e/speed.ts
import { spawnSync } from "node:child_process";
import { closeSync, openSync, writeSync } from "node:fs";
import { cpus, freemem } from "node:os";
import { join } from "node:path";
import { at, forget, goTo, launch, pane, prepare, put, root, row, services } from "./harness.ts";

const exe = join(root, "src-tauri", "target", "release", "ferrybox.exe");
prepare();
for (let i = 0; i < 5000; i++) put(`local/site/part-${i % 50}/page-${i}.html`, `<h1>Page ${i}</h1>\n`.repeat(40));
put("local/film/readme.txt", "One large file");
const f = openSync(at("local/film/film.mov"), "w");
const block = Buffer.alloc(1 << 20);
for (let i = 0; i < 1024; i++) {
  block.writeUInt32LE((i * 2654435761) >>> 0, 0);
  block.fill(block.subarray(0, 4));
  block.writeUInt32LE(i, 512);
  writeSync(f, block);
}
closeSync(f);
put("sftp/srv/site/old.txt", "old");
put("sftp/srv/film/old.txt", "old");
const servers = await services();
const app = await launch({ FERRYBOX_DATA_DIR: at("speed") }, exe);
const p = app.page;
const d = p.getByRole("dialog");
/** Private memory of ferrybox.exe alone, in MB. */
const memory = () =>
  Number(
    spawnSync("powershell", ["-NoProfile", "-Command", `(Get-Process -Id ${app.child.pid}).PrivateMemorySize64/1MB`], {
      encoding: "utf8",
    }).stdout.replace(",", "."),
  );
const busy = () =>
  spawnSync(
    "powershell",
    ["-NoProfile", "-Command", "(Get-CimInstance Win32_Processor | Measure-Object LoadPercentage -Average).Average"],
    { encoding: "utf8" },
  ).stdout.trim();
console.log(
  `${cpus()[0]?.model}, ${cpus().length} threads, ${Math.round(freemem() / 2 ** 30)} GB free, ${busy()}% busy`,
);
try {
  await goTo(p, "Left", at("local", "site"));
  await pane(p, "Right").getByRole("button", { name: "New site" }).click();
  await d.getByLabel("Name", { exact: true }).fill("Speed");
  await d.getByLabel("Server").fill("127.0.0.1");
  await d.getByLabel("Port").fill("14351");
  await d.getByLabel("User name").fill("deckhand");
  await d.getByRole("textbox", { name: "Password" }).fill("harbour-test");
  await d.getByRole("button", { name: "Save and connect" }).click();
  await pane(p, "Right").getByRole("button", { name: "Trust and connect" }).click();
  for (const [folder, what] of [
    ["site", "5,000 small files"],
    ["film", "one file of 1 GB"],
  ] as const) {
    await goTo(p, "Left", at("local", folder));
    await goTo(p, "Right", `/srv/${folder}`);
    await row(p, "Right", "old.txt").waitFor();
    await p.keyboard.press("Control+d");
    const time = async (name: string, start: () => Promise<void>, end: () => Promise<void>) => {
      const t = performance.now();
      await start();
      let most = 0;
      let done = false;
      const watch = (async () => {
        while (!done) {
          most = Math.max(most, memory());
          await new Promise((r) => setTimeout(r, 400));
        }
      })();
      await end();
      const ms = Math.round(performance.now() - t);
      done = true;
      await watch;
      console.log(`${what}, ${name}: ${ms} ms, most memory ${Math.round(most)} MB`);
    };
    const deliver = d.getByRole("button", { name: /^Deliver/ });
    await time(
      "compare",
      () => d.getByRole("button", { name: "Compare", exact: true }).click(),
      () => deliver.waitFor({ timeout: 120_000 }),
    );
    await time(
      "deliver, read back and switch",
      () => deliver.click(),
      () => p.getByText(/Live on/).waitFor({ timeout: 400_000 }),
    );
    await p.keyboard.press("Control+Shift+Z");
    const undo = d.getByRole("button", { name: /^Undo/ });
    await undo.click({ timeout: 120_000 });
    await p.getByText(/back as it was/).waitFor({ timeout: 200_000 });
    console.log(`${what}: undone`);
  }
} catch (e) {
  console.log("FAILED", String(e).slice(0, 900));
}
console.log(`${busy()}% busy at the end; problems`, app.problems);
await forget(p).catch(() => {});
await app.kill();
servers();
process.exit(0);
