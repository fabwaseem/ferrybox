// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Waseem Anjum
// The job somebody has this week: update a client's site without breaking it.

import { existsSync, readFileSync, rmSync, utimesSync } from "node:fs";
import { createServer } from "node:http";
import type { AddressInfo } from "node:net";
import { expect, test } from "@playwright/test";
import {
  at,
  forget,
  goTo,
  idle,
  invoke,
  launch,
  pane,
  prepare,
  put,
  type Running,
  row,
  services,
  setSpeed,
} from "./harness.ts";

test.describe.configure({ mode: "serial" });

// The bakery's public web address, served from the same folder.
const web = createServer((_, res) => {
  const html = shop("index.html");
  res.statusCode = html.includes("a mistake") ? 500 : 200;
  res.end(html);
});
let app: Running;
let servers: Awaited<ReturnType<typeof services>>;
const problems: string[] = [];
const shop = (n: string) => readFileSync(at("sftp/srv/shop", n), "utf8");
const page = (text: string) => `<!doctype html>\n<h1>Bakery</h1>\n<p>${text}</p>\n<footer>Harbour street</footer>\n`;

test.beforeAll(async () => {
  prepare();
  rmSync(at("local/work"), { recursive: true });
  rmSync(at("sftp/srv/shop"), { recursive: true });
  put("local/work/index.html", page("New spring menu"));
  put("local/work/about.html", page("Open from 8 to 17"));
  put("local/work/blog/rye.html", page("Why rye"));
  put("sftp/srv/shop/index.html", page("Old winter menu"));
  put("sftp/srv/shop/about.html", page("Open from 8 to 17"));
  const winter = new Date(Date.now() - 90 * 86_400_000);
  utimesSync(at("sftp/srv/shop/index.html"), winter, winter);
  await new Promise<void>((done) => web.listen(0, "127.0.0.1", done));
  servers = await services();
  app = await launch({ FERRYBOX_TEST_PICK: at("export.json") });
});
test.afterEach(async () => {
  const t = test.info();
  if (t.status !== t.expectedStatus) await app.page.screenshot({ path: "test-results/failed.png" }).catch(() => {});
});
test.afterAll(async () => {
  problems.push(...(app?.problems ?? []));
  if (app) await forget(app.page).catch(() => {});
  await app?.kill();
  servers?.();
  web.close();
  expect(problems).toEqual([]);
});

const d = () => app.page.getByRole("dialog");
const item = (name: string) => d().getByRole("listitem").filter({ hasText: name });

test("a sync goes live, and the pair is saved as a route", async () => {
  const p = app.page;
  await goTo(p, "Left", at("local", "work"));
  await pane(p, "Right").getByRole("button", { name: "New site" }).click();
  await d().getByLabel("Name", { exact: true }).fill("Bakery");
  await d().getByLabel("Server").fill("127.0.0.1");
  await d().getByLabel("Port").fill("14351");
  await d().getByLabel("User name").fill("deckhand");
  await d().getByRole("textbox", { name: "Password" }).fill("harbour-test");
  await d().getByRole("button", { name: "More options" }).click();
  await d().getByLabel("Start folder on the server").fill("/srv/shop");
  await d().getByRole("button", { name: "Save and connect" }).click();
  await pane(p, "Right").getByRole("button", { name: "Trust and connect" }).click();
  await expect(row(p, "Right", "about.html")).toBeVisible();

  await p.keyboard.press("Control+d");
  await d()
    .getByText(/Delete what the left side/)
    .click();
  await d().getByRole("button", { name: "Compare", exact: true }).click();
  await expect(item("index.html")).toBeVisible();
  await d().getByRole("button", { name: "Save as route" }).click();
  await expect(d().getByLabel("Name of the route")).toHaveValue("Bakery");
  await p.keyboard.press("Enter");
  await expect(d().getByRole("heading", { name: "Bakery" })).toBeVisible();
  // Before publishing, see what will change in the page.
  await d().getByRole("button", { name: "See what is different in index.html" }).click();
  await expect(d().getByRole("row").filter({ hasText: "Old winter menu" })).toContainText("Only in Bakery");
  await expect(d().getByRole("row").filter({ hasText: "New spring menu" })).toContainText("Only in This PC");
  await p.screenshot({ path: "test-results/difference.png" });
  await d().getByRole("button", { name: "Back to the list" }).click();
  await d().getByLabel("What changed, for your records").fill("Spring menu");
  await d()
    .getByLabel("Page to check before and after")
    .fill(`http://127.0.0.1:${(web.address() as AddressInfo).port}/`);
  await p.screenshot({ path: "test-results/deliver.png" });
  await d()
    .getByRole("button", { name: /^Deliver/ })
    .click();
  await expect(p.locator("[data-strip]")).toContainText("Live on Bakery. 2 files read back and equal.");
  await expect(p.locator("[data-strip]")).toContainText("The page answers well.");
  expect(shop("index.html")).toContain("New spring menu");
  expect(shop("blog/rye.html")).toContain("Why rye");
});

test("what the client changed meanwhile is not overwritten", async () => {
  const p = app.page;
  put("sftp/srv/shop/about.html", page("Closed on Mondays, says the client"));
  put("sftp/srv/shop/uploads/oven.jpg", "a picture the client uploaded");
  put("local/work/about.html", page("Open from 7 to 17"));
  put("local/work/index.html", page("Summer menu, with a mistake"));
  await p.keyboard.press("Control+Shift+D");
  await d().getByRole("button", { name: "Check for changes" }).click();
  await expect(d().getByText("2 files changed on the other side since this route last ran")).toBeVisible();
  await expect(item("about.html")).toContainText("Changed by others");
  await expect(item("oven.jpg")).toContainText("Changed by others");
  await p.screenshot({ path: "test-results/route.png" });
  await d()
    .getByRole("button", { name: /^Deliver/ })
    .click();
  // The page worked before and does not now, and Ferrybox says so.
  await expect(p.locator("[data-strip]")).toContainText("The page answers with error 500. It answered well before");
  await p.screenshot({ path: "test-results/broke.png" });
  expect(shop("index.html")).toContain("with a mistake");
  expect(shop("about.html")).toContain("says the client");
  expect(existsSync(at("sftp/srv/shop/uploads/oven.jpg"))).toBe(true);
});

test("a mistake is undone in two clicks, also after a restart", async () => {
  problems.push(...app.problems);
  await app.kill();
  app = await launch({ FERRYBOX_TEST_PICK: at("export.json") });
  const p = app.page;
  await expect(row(p, "Right", "about.html")).toBeVisible();
  await p.keyboard.press("Control+Shift+Z");
  const latest = d().getByRole("option").first();
  await expect(latest).toContainText("Delivered index.html");
  await expect(latest).toContainText("page broke");
  await expect(item("index.html")).toContainText("Old version comes back");
  await d().getByRole("button", { name: "See what is different in index.html" }).click();
  await expect(d().getByRole("row").filter({ hasText: "with a mistake" })).toBeVisible();
  await d().getByRole("button", { name: "Back to the list" }).click();
  await expect(d().getByRole("button", { name: "Undo 1 file" })).toBeEnabled();
  await p.screenshot({ path: "test-results/logbook.png" });
  await d().getByRole("button", { name: "Undo 1 file" }).click();
  await expect(p.locator("[data-strip]")).toContainText("Bakery is back as it was.");
  expect(shop("index.html")).toContain("New spring menu");
  expect(shop("about.html")).toContain("says the client");
});

test("undoing the first publish leaves later work alone unless ticked", async () => {
  const p = app.page;
  put("sftp/srv/shop/index.html", page("Somebody else was here"));
  await p.keyboard.press("Control+Shift+Z");
  await d()
    .getByRole("option", { name: /Spring menu/ })
    .click();
  await expect(d().getByText("1 file changed again after this.", { exact: false })).toBeVisible();
  await expect(d().getByRole("checkbox", { name: "Undo /srv/shop/index.html" })).not.toBeChecked();
  await d().getByRole("button", { name: "Undo 1 file" }).click();
  await expect.poll(() => existsSync(at("sftp/srv/shop/blog"))).toBe(false);
  await idle(p);
  expect(shop("index.html")).toContain("Somebody else");
});

test("a folder deleted on the server comes back", async () => {
  const p = app.page;
  put("sftp/srv/shop/photos/one.txt", "first");
  put("sftp/srv/shop/photos/deep/two.txt", "second");
  await pane(p, "Right").getByRole("button", { name: "Refresh" }).click();
  await row(p, "Right", "photos").click();
  await p.keyboard.press("Delete");
  await expect(d().getByText("Keep a copy so this can be undone")).toBeVisible();
  await d().getByRole("button", { name: "Delete", exact: true }).click();
  await expect.poll(() => existsSync(at("sftp/srv/shop/photos"))).toBe(false);
  await idle(p);
  await p.getByRole("button", { name: "See or undo" }).click();
  await expect(d().getByRole("option").first()).toContainText("Deleted 2 files");
  await d().getByRole("button", { name: "Undo 2 files" }).click();
  await expect.poll(() => existsSync(at("sftp/srv/shop/photos/deep/two.txt"))).toBe(true);
  await idle(p);
  expect(shop("photos/deep/two.txt")).toBe("second");
  expect(shop("photos/one.txt")).toBe("first");
});

test("a Logbook opened too early follows the transfer", async () => {
  const p = app.page;
  put("local/work/slow/a.txt", "a");
  for (const n of ["b", "c"]) put(`local/work/slow/${n}.bin`, n.repeat(500_000));
  await pane(p, "Left").getByRole("button", { name: "Refresh" }).click();
  await setSpeed(p, 250);
  await row(p, "Left", "slow").click();
  await p.keyboard.press("F5");
  await expect.poll(() => existsSync(at("sftp/srv/shop/slow/a.txt"))).toBe(true);
  await p.keyboard.press("Control+Shift+Z");
  await expect(d().getByRole("option").first()).not.toContainText("3 files");
  await expect(d().getByRole("button", { name: "Undo 3 files" })).toBeEnabled({ timeout: 15_000 });
  await setSpeed(p, 0);
  await d().getByRole("button", { name: "Undo 3 files" }).click();
  await expect.poll(() => existsSync(at("sftp/srv/shop/slow"))).toBe(false);
  await idle(p);
  rmSync(at("local/work/slow"), { recursive: true });
  await pane(p, "Left").getByRole("button", { name: "Refresh" }).click();
});

test("old versions stay for a month, and there can be any number of routes", async () => {
  const p = app.page;
  const days = async () => {
    const [t] = await invoke<{ expires: number; created: number }[]>(p, "trips", { offset: 0, limit: 1 });
    return t ? Math.round((t.expires - t.created) / 86_400_000) : 0;
  };
  expect(await days()).toBe(30);
  await p.keyboard.press("Control+d");
  await d().getByRole("button", { name: "Compare", exact: true }).click();
  await d().getByRole("button", { name: "Save as route" }).click();
  await d().getByLabel("Name of the route").fill("Second");
  await p.keyboard.press("Enter");
  await expect(d().getByRole("heading", { name: "Second" })).toBeVisible();
  await p.keyboard.press("Escape");
  put("local/work/new.txt", "x");
  await pane(p, "Left").getByRole("button", { name: "Refresh" }).click();
  await row(p, "Left", "new.txt").click();
  await p.keyboard.press("F5");
  await expect(row(p, "Right", "new.txt")).toBeVisible();
  await idle(p);
  expect(await days()).toBe(30);
});

test("a delivery can be proven later, and written down for the client", async () => {
  const p = app.page;
  put("local/work/index.html", page("Autumn <menu>"));
  put("sftp/srv/shop/index.html", page("Old"));
  await p.keyboard.press("Control+Shift+D");
  await d().getByRole("listitem").first().getByRole("button", { name: "Check for changes" }).click();
  await d().getByLabel("What to do with index.html").selectOption("copyRight");
  await d().getByLabel("What changed, for your records").fill("Autumn <b>menu</b>");
  await d()
    .getByText(/^Yes, delete/)
    .click({ timeout: 1000 })
    .catch(() => {});
  await d()
    .getByRole("button", { name: /^Deliver/ })
    .click();
  await expect.poll(() => shop("index.html")).toContain("Autumn");
  await p.keyboard.press("Control+Shift+Z");
  await expect(d().getByText(/read back from the server and equal to yours/)).toBeVisible();
  await d().getByRole("button", { name: "Is it still as delivered?" }).click();
  await expect(d().getByText(/^Yes\. /)).toBeVisible();
  put("sftp/srv/shop/index.html", page("Hacked"));
  await d().getByRole("button", { name: "Is it still as delivered?" }).click();
  await expect(d().getByText("No. /srv/shop/index.html was changed.")).toBeVisible();
  await p.screenshot({ path: "test-results/proof.png" });
  await d().getByRole("button", { name: "Save receipt" }).click();
  await expect(p.getByText("Receipt saved.")).toBeVisible();
  const html = readFileSync(at("export.json"), "utf8");
  expect(html).toContain("Autumn &lt;b&gt;menu&lt;/b&gt;");
  expect(html).toMatch(/<code>[0-9a-f]{64}<\/code>/);
  expect(html).not.toContain("127.0.0.1:14351");
  expect(html).not.toContain("deckhand");
});

test("faults that only show once live are named before the delivery", async () => {
  const p = app.page;
  put("local/work/contact.html", '<img src="img/logo.png"><a href="menu.pdf">Menu</a>');
  put("local/work/img/Logo.PNG", "picture");
  put("local/work/.env", "PASSWORD=not-a-real-one");
  await p.keyboard.press("Escape");
  await p.keyboard.press("Control+Shift+D");
  await d().getByRole("listitem").first().getByRole("button", { name: "Check for changes" }).click();
  await expect(d().getByText("3 things to look at before this goes live")).toBeVisible();
  await expect(d().getByText(/links to img\/logo.png, but the file is called Logo.PNG/)).toBeVisible();
  await expect(d().getByText(/links to menu.pdf, which will not be there/)).toBeVisible();
  await p.screenshot({ path: "test-results/findings.png" });
  await d().getByRole("button", { name: "Leave out" }).click();
  await expect(d().getByText("2 things to look at before this goes live")).toBeVisible();
  await d()
    .getByRole("button", { name: /^Deliver/ })
    .click();
  await expect.poll(() => existsSync(at("sftp/srv/shop/contact.html"))).toBe(true);
  await idle(p);
  expect(existsSync(at("sftp/srv/shop/.env"))).toBe(false);
});
