// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Waseem Anjum
// The whole job with the keyboard alone, with the focus written down at each
// step: node e2e/keyboard.ts
import { existsSync, readFileSync } from "node:fs";
import type { Page } from "@playwright/test";
import { at, forget, goTo, idle, launch, pane, prepare, row, services } from "./harness.ts";

prepare();
const servers = await services();
const app = await launch();
const p = app.page;
const where = (page: Page) =>
  page.evaluate(() => {
    const e = document.activeElement as HTMLElement | null;
    if (!e || e === document.body) return { name: "NOTHING", ring: false };
    const label = (e as HTMLInputElement).labels?.[0]?.textContent;
    const s = getComputedStyle(e);
    const near = [e, e.parentElement, e.nextElementSibling].some((x) => {
      const c = x && getComputedStyle(x);
      return c && ((c.outlineStyle !== "none" && c.outlineWidth !== "0px") || c.boxShadow !== "none");
    });
    return {
      name: `${e.getAttribute("role") ?? e.tagName.toLowerCase()} "${(e.getAttribute("aria-label") ?? label ?? e.textContent ?? "").trim().slice(0, 40)}"`,
      ring: near || s.borderColor.includes("rgb(28, 93, 117)"),
    };
  });
/** Presses Tab until the control with this name has the focus. */
async function to(name: RegExp, most = 40) {
  const seen: string[] = [];
  for (let i = 0; i < most; i++) {
    const f = await where(p);
    seen.push(f.ring ? f.name : `${f.name} NO RING`);
    if (name.test(f.name)) {
      console.log(`${name}: ${i} steps${f.ring ? "" : ", NO RING"}`);
      if (i > 6) console.log("   ", seen.join(" > "));
      const bare = seen.filter((s) => s.includes("NO RING") || s.includes("NOTHING"));
      if (bare.length) console.log("   look at", [...new Set(bare)]);
      return;
    }
    await p.keyboard.press("Tab");
  }
  throw new Error(`${name} not reached: ${seen.join(" > ")}`);
}
try {
  await goTo(p, "Left", at("local", "work"));
  await p.keyboard.press("Control+n");
  await to(/^input "Name/);
  await p.keyboard.type("Bakery server");
  await to(/"Server/);
  await p.keyboard.type("127.0.0.1");
  await to(/"Port/);
  await p.keyboard.press("Control+a");
  await p.keyboard.type("14351");
  await to(/User name/);
  await p.keyboard.type("deckhand");
  await to(/^input "Password/);
  // The choice of sign-in has the same name as the field after it.
  await p.keyboard.press("Tab");
  await p.keyboard.type("harbour-test");
  await to(/More options/);
  await p.keyboard.press("Enter");
  await to(/Start folder on the server/);
  await p.keyboard.type("/srv/shop");
  await p.keyboard.press("Enter");
  await pane(p, "Right").getByRole("button", { name: "Trust and connect" }).waitFor();
  await to(/Trust and connect/, 12);
  await p.keyboard.press("Enter");
  await row(p, "Right", "robots.txt").waitFor();
  // From the file list to the title bar, the other pane and back.
  const parts: string[] = [];
  for (let i = 0; i < 4; i++) {
    await p.keyboard.press("F6");
    parts.push((await where(p)).name);
  }
  console.log("F6:", parts.join(" > "));
  await p.keyboard.press("Tab");
  console.log("Tab in the list goes to:", (await where(p)).name);
  await p.keyboard.press("Tab");
  await p.keyboard.press("Control+d");
  await to(/"Compare"/);
  await p.keyboard.press("Enter");
  await p
    .getByRole("dialog")
    .getByRole("button", { name: /^Deliver/ })
    .waitFor();
  await to(/What changed/);
  await p.keyboard.type("Spring menu");
  await to(/Deliver/);
  await p.keyboard.press("Enter");
  await p.getByText(/Live on/).waitFor({ timeout: 40_000 });
  console.log("delivered:", readFileSync(at("sftp/srv/shop/index.html"), "utf8").includes("Harbour bakery"));
  await p.keyboard.press("Control+Shift+Z");
  await p.getByRole("dialog").getByRole("button", { name: /^Undo/ }).waitFor();
  await to(/button "Undo/);
  await p.keyboard.press("Enter");
  await p.getByText(/back as it was/).waitFor({ timeout: 40_000 });
  await idle(p);
  console.log("undone:", !existsSync(at("sftp/srv/shop/styles.css")));
  console.log("focus after the dialog closed:", (await where(p)).name);
  await p.emulateMedia({ reducedMotion: "reduce", forcedColors: "active" });
  await p.waitForTimeout(300);
  await p.keyboard.press("Control+Shift+Z");
  await p.getByRole("dialog").getByRole("option").first().waitFor();
  await p.waitForTimeout(600);
  await p.screenshot({ path: "test-results/logbook-high-contrast.png" });
  const moving = await p.evaluate(
    () => document.getAnimations().filter((a) => Number(a.effect?.getComputedTiming().duration) > 20).length,
  );
  console.log("animations still running with reduced motion:", moving);
  const zoom = await p.evaluate(() => {
    document.documentElement.style.fontSize = "200%";
    return document.documentElement.scrollWidth > innerWidth;
  });
  console.log("page wider than the window at 200% text:", zoom);
} catch (e) {
  console.log("FAILED", String(e).slice(0, 1500), await where(p));
}
console.log("problems", app.problems);
await forget(p).catch(() => {});
await app.kill();
servers();
process.exit(0);
