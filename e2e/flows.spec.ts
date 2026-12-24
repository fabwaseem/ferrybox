// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Waseem Anjum
import { existsSync, readdirSync, readFileSync, statSync, writeFileSync } from "node:fs";
import { expect, type Page, test } from "@playwright/test";
import {
  at,
  forget,
  goTo,
  idle,
  launch,
  pane,
  prepare,
  put,
  type Running,
  row,
  services,
  setSpeed,
} from "./harness.ts";

// One story from first start to restart, in the real app. Order matters.
test.describe.configure({ mode: "serial" });

let app: Running;
let stop: () => void;
const problems: string[] = [];

const file = (p: string) => readFileSync(at(p));

test.beforeAll(async () => {
  prepare();
  stop = await services();
  app = await launch();
});
test.afterEach(async () => {
  const t = test.info();
  if (t.status !== t.expectedStatus) await app.page.screenshot({ path: "test-results/failed.png" }).catch(() => {});
});
test.afterAll(async () => {
  // Remove the test passwords from Windows Credential Manager.
  if (app) await forget(app.page).catch(() => {});
  await app?.kill();
  stop?.();
  expect(problems.concat(app?.problems ?? [])).toEqual([]);
});

test("first start offers a place to go, and the practice site works", async () => {
  const p = app.page;
  await expect(pane(p, "Right").getByRole("heading", { name: "Where to?" })).toBeVisible();
  await pane(p, "Right").getByRole("button", { name: "Open the practice site" }).click();
  await expect(row(p, "Right", "read-me-first.txt")).toBeVisible();
  await expect(row(p, "Right", "public")).toBeVisible();
});

test("a new SFTP site asks about its identity, then connects", async () => {
  const p = app.page;
  await goTo(p, "Left", at("local", "work"));
  await expect(row(p, "Left", "index.html")).toBeVisible();
  await pane(p, "Right").getByRole("button", { name: "New tab" }).click();
  await pane(p, "Right").getByRole("button", { name: "New site" }).click();
  const d = p.getByRole("dialog");
  await d.getByLabel("Name", { exact: true }).fill("Bakery server");
  await d.getByLabel("Server").fill("127.0.0.1");
  await d.getByLabel("Port").fill("14351");
  await d.getByLabel("User name").fill("deckhand");
  await d.getByRole("textbox", { name: "Password" }).fill("harbour-test");
  await d.getByRole("button", { name: "More options" }).click();
  await d.getByLabel("Start folder on the server").fill("/srv/shop");
  await d.getByRole("button", { name: "Save and connect" }).click();
  await expect(pane(p, "Right").getByText("First visit to 127.0.0.1")).toBeVisible();
  await expect(pane(p, "Right").getByText(/^SHA256:/)).toBeVisible();
  await pane(p, "Right").getByRole("button", { name: "Trust and connect" }).click();
  await expect(row(p, "Right", "robots.txt")).toBeVisible();
});

test("uploads a folder and files with F5", async () => {
  const p = app.page;
  await row(p, "Left", "photos").click();
  await row(p, "Left", "prices.csv").click({ modifiers: ["Control"] });
  await p.keyboard.press("F5");
  await expect(row(p, "Right", "prices.csv")).toBeVisible();
  await idle(p);
  expect(file("sftp/srv/shop/photos/shopfront.jpg").equals(file("local/work/photos/shopfront.jpg"))).toBe(true);
  expect(file("sftp/srv/shop/prices.csv").equals(file("local/work/prices.csv"))).toBe(true);
});

test("asks before replacing, and keeps both when told to", async () => {
  const p = app.page;
  await row(p, "Left", "index.html").click();
  await p.keyboard.press("F5");
  await p.getByRole("button", { name: "1 question" }).click();
  const d = p.getByRole("dialog");
  await expect(d.getByText("index.html is already there")).toBeVisible();
  await d.getByRole("button", { name: "Keep both" }).click();
  await expect(row(p, "Right", "index (2).html")).toBeVisible();
  expect(file("sftp/srv/shop/index.html").toString()).toContain("<h1>Bakery</h1>");
  expect(file("sftp/srv/shop/index (2).html").toString()).toContain("Harbour bakery");
});

test("dragging between panes copies, dragging onto a folder moves and can be undone", async () => {
  const p = app.page;
  const drag = async (from: ReturnType<typeof row>, to: ReturnType<typeof row>) => {
    const [a, b] = [await from.boundingBox(), await to.boundingBox()];
    if (!a || !b) throw new Error("not on screen");
    await p.mouse.move(a.x + 60, a.y + 12);
    await p.mouse.down();
    await p.mouse.move(a.x + 80, a.y + 20, { steps: 3 });
    await p.mouse.move(b.x + 60, b.y + 12, { steps: 8 });
    await p.mouse.up();
  };
  await drag(row(p, "Left", "styles.css"), row(p, "Right", "js"));
  await expect.poll(() => existsSync(at("sftp/srv/shop/js/styles.css"))).toBe(true);
  await drag(row(p, "Right", "robots.txt"), row(p, "Right", "js"));
  await expect.poll(() => existsSync(at("sftp/srv/shop/js/robots.txt"))).toBe(true);
  await p.getByRole("button", { name: "Undo", exact: true }).click();
  await expect.poll(() => existsSync(at("sftp/srv/shop/robots.txt"))).toBe(true);
});

test("rename, new folder, permissions and delete on the server", async () => {
  const p = app.page;
  await pane(p, "Right").locator("[data-grid]").focus();
  await p.keyboard.press("F7");
  await p.getByRole("dialog").getByLabel("Name").fill("drafts");
  await p.keyboard.press("Enter");
  await expect(row(p, "Right", "drafts")).toBeVisible();
  await p.keyboard.press("F2");
  await p.getByRole("dialog").getByLabel("New name").fill("old-drafts");
  await p.keyboard.press("Enter");
  await expect(row(p, "Right", "old-drafts")).toBeVisible();
  await row(p, "Right", "old-drafts").click({ button: "right" });
  await expect(p.getByRole("menuitem", { name: /Permissions/ })).toBeVisible();
  await p.getByRole("menuitem", { name: /Delete/ }).click();
  await p.getByRole("dialog").getByText("Keep a copy so this can be undone").click();
  await p.getByRole("dialog").getByRole("button", { name: "Delete for good" }).click();
  // The list counts as hidden while the dialog is open.
  await expect(p.getByRole("dialog")).toHaveCount(0);
  await expect(row(p, "Right", "old-drafts")).toHaveCount(0);
  expect(existsSync(at("sftp/srv/shop/old-drafts"))).toBe(false);
});

test("previews text and pictures", async () => {
  const p = app.page;
  await row(p, "Right", "js").dblclick();
  await row(p, "Right", "cart.js").click();
  await p.keyboard.press("Space");
  await expect(p.getByRole("dialog").getByText("Adds up the basket")).toBeVisible();
  await p.keyboard.press("Space");
  await expect(p.getByRole("dialog")).toHaveCount(0);
  await p.keyboard.press("Backspace");
  await row(p, "Right", "img").dblclick();
  await row(p, "Right", "bread.svg").dblclick();
  const img = p.getByRole("dialog").getByRole("img", { name: "bread.svg" });
  await expect.poll(() => img.evaluate((i: HTMLImageElement) => i.naturalWidth)).toBeGreaterThan(0);
  await p.keyboard.press("Escape");
  await p.keyboard.press("Backspace");
  await expect(row(p, "Right", "robots.txt")).toBeVisible();
});

test("a saved edit is uploaded, and a change on the server is noticed", async () => {
  const p = app.page;
  await row(p, "Right", "robots.txt").click();
  await p.keyboard.press("F4");
  await expect(p.getByRole("button", { name: "Editing 1" })).toBeVisible();
  const dir = at("data", "editing");
  const local = `${dir}/${readdirSync(dir)[0]}/robots.txt`;
  writeFileSync(local, "User-agent: *\nDisallow: /drafts\n");
  await expect.poll(() => file("sftp/srv/shop/robots.txt").toString(), { timeout: 15_000 }).toContain("/drafts");
  await new Promise((r) => setTimeout(r, 1500));
  put("sftp/srv/shop/robots.txt", "Changed by a colleague, who wrote more\n");
  writeFileSync(local, "User-agent: *\nDisallow: /mine\n");
  await expect(p.getByText("Someone changed this file on the server")).toBeVisible({ timeout: 15_000 });
  expect(file("sftp/srv/shop/robots.txt").toString()).toContain("colleague");
  await p.getByRole("button", { name: "Upload as a copy" }).click();
  await expect.poll(() => existsSync(at("sftp/srv/shop/robots (2).txt"))).toBe(true);
  await p.getByRole("button", { name: "Done" }).click();
  await expect(p.getByRole("button", { name: /Editing/ })).toHaveCount(0);
});

test("compare shows every change and only applies what was approved", async () => {
  const p = app.page;
  put("sftp/srv/shop/only-here.txt", "keep me unless told otherwise\n");
  await p.keyboard.press("Control+d");
  const d = p.getByRole("dialog");
  await d.getByText(/Delete what the left side/).click();
  await d.getByRole("button", { name: "Compare", exact: true }).click();
  await expect(d.getByRole("listitem").filter({ hasText: "only-here.txt" })).toContainText("Missing");
  const apply = d.getByRole("button", { name: /^Deliver/ });
  await expect(apply).toBeDisabled();
  await d.getByLabel("What to do with only-here.txt").selectOption("none");
  // The film and the catalogue are for a later test.
  await d.getByLabel("What to do with launch-film.mp4").selectOption("none");
  await d.getByLabel("What to do with catalogue.pdf").selectOption("none");
  await d.getByText(/^Yes, delete/).click();
  await apply.click();
  await idle(p);
  await expect.poll(() => existsSync(at("sftp/srv/shop/logs"))).toBe(false);
  expect(existsSync(at("sftp/srv/shop/only-here.txt"))).toBe(true);
  expect(existsSync(at("sftp/srv/shop/launch-film.mp4"))).toBe(false);
  expect(file("sftp/srv/shop/index.html").toString()).toContain("Harbour bakery");
});

test("a crash in the middle of an upload loses nothing", async () => {
  let p = app.page;
  await setSpeed(p, 4000);
  await row(p, "Left", "launch-film.mp4").click();
  await p.keyboard.press("F5");
  await p.getByRole("listitem", { name: /launch-film.mp4, [2-6]\d percent/ }).waitFor({ timeout: 20_000 });
  problems.push(...app.problems);
  await app.kill();
  expect(existsSync(at("sftp/srv/shop/launch-film.mp4"))).toBe(false);
  const part = readdirSync(at("sftp/srv/shop")).find((n) => n.endsWith(".ferrypart"));
  expect(part && statSync(at("sftp/srv/shop", part)).size).toBeGreaterThan(1_000_000);

  app = await launch();
  p = app.page;
  await expect(row(p, "Right", "index.html").first()).toBeVisible();
  await expect(p.locator("[data-strip]")).toContainText("1 transfer waiting");
  await setSpeed(p, 0);
  await p.getByRole("button", { name: "Resume" }).click();
  await idle(p);
  expect(file("sftp/srv/shop/launch-film.mp4").equals(file("local/work/launch-film.mp4"))).toBe(true);
  expect(readdirSync(at("sftp/srv/shop")).filter((n) => n.includes(".ferry"))).toEqual([]);
});

test("S3 with presigned link, details and storage class", async () => {
  const p = app.page;
  await p.keyboard.press("Control+n");
  const d = p.getByRole("dialog");
  await d.getByText("S3 storage").click();
  await d.getByLabel("Name", { exact: true }).fill("Media bucket");
  await d.getByRole("combobox", { name: "Service" }).click();
  await p.getByRole("option", { name: "MinIO" }).click();
  await d.getByLabel("Endpoint").fill("http://127.0.0.1:14353");
  await d.getByLabel("Bucket").fill("bakery-media");
  await d.getByLabel("Access key", { exact: true }).fill("FERRYTESTKEY");
  await d.getByLabel("Secret access key").fill("ferry-test-secret");
  await d.getByRole("button", { name: "Save", exact: true }).click();
  await pane(p, "Right").getByRole("button", { name: "New tab" }).click();
  await pane(p, "Right")
    .getByRole("button", { name: /^Media bucket/ })
    .click();
  await expect(row(p, "Right", "2026")).toBeVisible();
  await row(p, "Left", "catalogue.pdf").click();
  await p.keyboard.press("F5");
  await expect(row(p, "Right", "catalogue.pdf")).toBeVisible({ timeout: 30_000 });
  await idle(p);
  await row(p, "Right", "catalogue.pdf").click();
  await row(p, "Right", "catalogue.pdf").click({ button: "right" });
  await p.getByRole("menuitem", { name: /Create share link/ }).click();
  await expect(p.getByLabel("Links")).toHaveValue(/X-Amz-Expires=86400/);
  const link = await p.getByLabel("Links").inputValue();
  const got = Buffer.from(await (await fetch(link)).arrayBuffer());
  expect(got.equals(file("local/work/catalogue.pdf"))).toBe(true);
  await p.keyboard.press("Escape");
  await p.keyboard.press("Alt+Enter");
  await expect(p.getByLabel("Content type")).toHaveValue(/pdf/);
  await p.keyboard.press("Escape");
});

test("FTPS asks about the certificate; WebDAV connects", async () => {
  const p = app.page;
  const add = async (kind: string, fill: (d: ReturnType<Page["getByRole"]>) => Promise<void>) => {
    await pane(p, "Right").getByRole("button", { name: "New tab" }).click();
    await pane(p, "Right").getByRole("button", { name: "New site" }).click();
    const d = p.getByRole("dialog");
    await d.getByText(kind, { exact: true }).click();
    await fill(d);
    await d.getByRole("button", { name: "Save and connect" }).click();
  };
  await add("FTP", async (d) => {
    await d.getByLabel("Name", { exact: true }).fill("Old host");
    await d.getByLabel("Server").fill("127.0.0.1");
    await d.getByLabel("Port").fill("14352");
    await d.getByLabel("User name").fill("deckhand");
    await d.getByRole("textbox", { name: "Password" }).fill("harbour-test");
  });
  await expect(pane(p, "Right").getByText("Is this really 127.0.0.1?")).toBeVisible();
  await pane(p, "Right").getByRole("button", { name: "Trust and connect" }).click();
  await expect(row(p, "Right", "public")).toBeVisible();
  await add("WebDAV", async (d) => {
    await d.getByLabel("Name", { exact: true }).fill("Shared drive");
    await d.getByLabel("Address").fill("http://127.0.0.1:14354");
    await d.getByLabel("User name").fill("deckhand");
    await d.getByRole("textbox", { name: "Password" }).fill("harbour-test");
  });
  await expect(row(p, "Right", "shared")).toBeVisible();
});

test("palette, tabs, filter and sorting by keyboard", async () => {
  const p = app.page;
  await p.keyboard.press("Control+k");
  await p.getByRole("combobox", { name: /Search commands/ }).fill("open bakery");
  await p.keyboard.press("Enter");
  await expect(pane(p, "Right").getByRole("tab", { selected: true })).toContainText("Bakery server");
  await expect(row(p, "Right", "styles.css").first()).toBeVisible();
  await p.keyboard.press("Control+f");
  await pane(p, "Right").getByLabel("Filter this folder", { exact: true }).last().fill("*.csv");
  await expect(pane(p, "Right").locator("[data-grid]").getByRole("row")).toHaveCount(1);
  await p.keyboard.press("Escape");
  await pane(p, "Left")
    .getByRole("button", { name: /Sort by size/ })
    .click();
  await expect(pane(p, "Left").getByRole("row").nth(1)).toContainText("launch-film.mp4");
});

test("thousands of files stay smooth", async () => {
  const p = app.page;
  for (let i = 0; i < 6000; i++) put(`local/many/file-${i}.txt`, "x");
  await goTo(p, "Left", at("local", "many"));
  await expect(pane(p, "Left").getByText("6,000 items")).toBeVisible({ timeout: 15_000 });
  const slowest = await pane(p, "Left")
    .locator("[data-grid]")
    .evaluate(async (g) => {
      let last = performance.now();
      const gaps: number[] = [];
      for (let i = 0; i < 90; i++) {
        g.scrollTop += 400;
        await new Promise(requestAnimationFrame);
        const now = performance.now();
        gaps.push(now - last);
        last = now;
      }
      return gaps.sort((a, b) => a - b)[Math.floor(gaps.length * 0.95)] as number;
    });
  console.log(`95% of frames took ${slowest.toFixed(1)} ms or less while scrolling`);
  expect(slowest).toBeLessThan(34);
});
