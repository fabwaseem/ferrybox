// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Waseem Anjum
// The new screens at small, large and scaled windows, with a check for clipped
// controls: node e2e/sizes.ts
import { mkdirSync } from "node:fs";
import { join } from "node:path";
import { at, forget, goTo, launch, pane, prepare, put, root, row, services } from "./harness.ts";

const out = join(root, "test-results", "sizes");
mkdirSync(out, { recursive: true });
prepare();
put("local/work/contact.html", '<img src="img/logo.png"><a href="menu.pdf">Menu</a>');
put("local/work/img/Logo.PNG", "picture");
put("local/work/.env", "PASSWORD=not-a-real-one");
const servers = await services();
const app = await launch();
const p = app.page;
const d = p.getByRole("dialog");
const cdp = await p.context().newCDPSession(p);
const sizes = [
  ["1024x700", 1024, 700, 1],
  ["1440x900", 1440, 900, 1],
  ["2560x1440", 2560, 1440, 1],
  // A 1440x900 screen at 150 percent.
  ["150-percent", 960, 600, 1.5],
] as const;

async function look(name: string) {
  for (const [size, width, height, deviceScaleFactor] of sizes) {
    await cdp.send("Emulation.setDeviceMetricsOverride", { width, height, deviceScaleFactor, mobile: false });
    await p.waitForTimeout(250);
    const clipped = await p.evaluate(() => {
      const bad: string[] = [];
      const top = document.querySelector("[role=dialog]") ?? document.body;
      for (const e of top.querySelectorAll<HTMLElement>("button, input, select, h2, h3, [role=tab]")) {
        const r = e.getBoundingClientRect();
        if (!r.width || e.closest(".sr-only") || getComputedStyle(e).visibility === "hidden") continue;
        const text = (e.getAttribute("aria-label") ?? e.textContent ?? e.tagName).slice(0, 40);
        if (r.right > innerWidth + 1 || r.left < -1) bad.push(`outside: ${text}`);
        if (e.matches("button") && e.scrollWidth > e.clientWidth + 1) bad.push(`cut off: ${text}`);
        const box = e.closest<HTMLElement>("[role=dialog]")?.getBoundingClientRect();
        if (box && (r.right > box.right + 1 || r.left < box.left - 1)) bad.push(`outside the dialog: ${text}`);
      }
      return bad;
    });
    console.log(name, size, clipped.length ? clipped : "ok");
    await p.screenshot({ path: join(out, `${name}-${size}.png`) });
  }
}
try {
  await goTo(p, "Left", at("local", "work"));
  await pane(p, "Right").getByRole("button", { name: "New site" }).click();
  await d.getByLabel("Name", { exact: true }).fill("Bakery server");
  await d.getByLabel("Server").fill("127.0.0.1");
  await d.getByLabel("Port").fill("14351");
  await d.getByLabel("User name").fill("deckhand");
  await d.getByRole("textbox", { name: "Password" }).fill("harbour-test");
  await d.getByRole("button", { name: "More options" }).click();
  await d.getByLabel("Start folder on the server").fill("/srv/shop");
  await look("new-site");
  await d.getByRole("button", { name: "Save and connect" }).click();
  await pane(p, "Right").getByRole("button", { name: "Trust and connect" }).click();
  await row(p, "Right", "robots.txt").waitFor();
  await look("main");
  await p.keyboard.press("Control+d");
  await d.getByText(/Delete what the left side/).click();
  await look("compare-start");
  await d.getByRole("button", { name: "Compare", exact: true }).click();
  await d.getByText(/things to look at/).waitFor();
  await look("compare");
  await d.getByRole("button", { name: "Save as route" }).click();
  await look("compare-naming");
  await p.keyboard.press("Enter");
  await d.getByText("Saved under Routes").waitFor();
  await d.getByText(/^Yes, delete/).click();
  await d.getByRole("button", { name: /^Deliver/ }).click();
  await p.getByText(/Live on/).waitFor({ timeout: 30_000 });
  await look("live");
  await p.keyboard.press("Control+Shift+Z");
  await d.getByRole("button", { name: /^Undo/ }).waitFor();
  await look("logbook");
  await p.keyboard.press("Escape");
  await p.keyboard.press("Control+Shift+D");
  await d.getByRole("button", { name: "Check for changes" }).waitFor();
  await look("routes");
  await p.keyboard.press("Escape");
  await p.keyboard.press("Control+,");
  await d.getByRole("button", { name: "Deliveries" }).click();
  await look("settings");
} catch (e) {
  console.log("FAILED", String(e).slice(0, 700));
  await p.screenshot({ path: join(root, "test-results", "sizes.png") }).catch(() => {});
}
console.log("problems", app.problems);
await cdp.send("Emulation.clearDeviceMetricsOverride").catch(() => {});
await forget(p).catch(() => {});
await app.kill();
servers();
process.exit(0);
