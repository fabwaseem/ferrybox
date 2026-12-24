// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Waseem Anjum
// Saves every main screen in light and dark to test-results/screens, and checks each
// one with axe: node e2e/shots.ts
// The pictures of the documentation are light ones from there, made smaller by
// python scripts/screenshots.py
import { mkdirSync, readFileSync, rmSync, utimesSync } from "node:fs";
import { createServer } from "node:http";
import type { AddressInfo } from "node:net";
import { join } from "node:path";
import type { Page } from "@playwright/test";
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
  root,
  row,
  services,
  setSpeed,
} from "./harness.ts";

const out = join(root, "test-results", "screens");
mkdirSync(out, { recursive: true });
prepare();
put(
  "import/ssh",
  "Host shop-live\n  HostName shop.example.com\n  User deploy\nHost shop-staging\n  HostName staging.example.com\n  User deploy\n  Port 2222\n",
);
// The site as visitors see it.
let broken = false;
const site = createServer((_, res) => {
  res.statusCode = broken && readFileSync(at("sftp/srv/shop/prices.csv"), "utf8").includes("7.40") ? 500 : 200;
  res.end("<h1>Bakery</h1>");
});
await new Promise<void>((done) => site.listen(0, "127.0.0.1", done));
const servers = await services();
const app = await launch({ FERRYBOX_TEST_IMPORT: at("import"), FERRYBOX_TEST_PICK: at("export.json") });
const p: Page = app.page;
const R = pane(p, "Right");
const L = pane(p, "Left");
const d = p.getByRole("dialog");
let n = 0;

async function theme(name: "light" | "dark") {
  const s = await invoke<{ settings: object }>(p, "start");
  await invoke(p, "save_settings", { settings: { ...s.settings, theme: name } });
  await p.evaluate((t) => {
    document.documentElement.dataset.theme = t;
  }, name);
}
const axe = readFileSync(join(root, "node_modules/axe-core/axe.min.js"), "utf8");
let audited = 0;
const faults = new Map<string, string>();
async function audit(where: string) {
  await p.evaluate(axe);
  const found = await p.evaluate(async () => {
    const a = (window as unknown as { axe: { run: (o: object) => Promise<{ violations: Violation[] }> } }).axe;
    type Violation = { id: string; impact: string; nodes: { target: string[]; failureSummary: string }[] };
    const r = await a.run({ runOnly: ["wcag2a", "wcag2aa", "wcag21a", "wcag21aa", "wcag22aa"] });
    return r.violations.flatMap((v) => v.nodes.map((n) => [v.id, v.impact, n.target.join(" "), n.failureSummary]));
  });
  audited++;
  for (const [id, impact, target, why] of found)
    if (!faults.has(`${id} ${target}`)) faults.set(`${id} ${target}`, `${impact} ${where}: ${why}`);
}
async function shot(name: string) {
  n++;
  for (const t of ["light", "dark"] as const) {
    await p.evaluate((x) => {
      document.documentElement.dataset.theme = x;
    }, t);
    await p.waitForTimeout(180);
    await audit(`${name} ${t}`);
    await p.screenshot({ path: join(out, `${String(n).padStart(2, "0")}-${name}-${t}.png`) });
  }
}
async function step(name: string, f: () => Promise<unknown>) {
  try {
    await f();
  } catch (e) {
    console.log(`FAILED ${name}:`, String(e).split("\n").slice(0, 6).join("\n"));
    await p.screenshot({ path: join(root, "test-results", `shot-${name}.png`) }).catch(() => {});
  }
  for (let i = 0; i < 3 && (await d.count()); i++) {
    await p.keyboard.press("Escape");
    await p.waitForTimeout(150);
  }
}
const menu = async (r: ReturnType<typeof row>, item: RegExp) => {
  await r.click();
  await r.click({ button: "right" });
  await p.getByRole("menuitem", { name: item }).click();
};

try {
  await theme("light");
  await goTo(p, "Left", at("local", "work"));
  await row(p, "Left", "index.html").waitFor();
  await step("first-start", () => shot("first-start"));
  await step("new-site", async () => {
    await R.getByRole("button", { name: "New site" }).click();
    await d.getByLabel("Name", { exact: true }).fill("Bakery server");
    await d.getByLabel("Server").fill("127.0.0.1");
    await d.getByLabel("Port").fill("14351");
    await d.getByLabel("User name").fill("deckhand");
    await d.getByRole("textbox", { name: "Password" }).fill("harbour-test");
    await d.getByRole("button", { name: "More options" }).click();
    await d.getByLabel("Start folder on the server").fill("/srv/shop");
    await shot("new-site");
    await d.getByRole("button", { name: "Save and connect" }).click();
    await R.getByText("First visit to 127.0.0.1").waitFor();
    await shot("first-visit");
    await R.getByRole("button", { name: "Trust and connect" }).click();
    await row(p, "Right", "robots.txt").waitFor();
  });
  await step("transfers-stopped", async () => {
    await setSpeed(p, 6000);
    await row(p, "Left", "launch-film.mp4").click();
    await p.keyboard.press("F5");
    await p.getByRole("listitem", { name: /launch-film.mp4, [3-8]\d percent/ }).waitFor({ timeout: 15_000 });
    await p.getByRole("button", { name: "Pause all transfers" }).click();
    await p.getByRole("button", { name: "Resume" }).waitFor();
    await p.waitForTimeout(500);
    await shot("paused");
    await p.getByRole("button", { name: "Resume" }).click();
    await p.locator(".crate:not(.moored)").waitFor();
    await servers.down();
    await p.getByRole("button", { name: "Try now" }).waitFor({ timeout: 15_000 });
    await shot("connection-lost");
    await servers.up();
    await setSpeed(p, 0);
    // It may have tried again by itself already.
    await p
      .getByRole("button", { name: "Try now" })
      .click({ timeout: 1000 })
      .catch(() => {});
    await idle(p);
    await row(p, "Right", "launch-film.mp4").click();
    await p.keyboard.press("Delete");
    await d.getByRole("button", { name: /^Delete/ }).click();
    await d.waitFor({ state: "detached" });
    await row(p, "Right", "launch-film.mp4").waitFor({ state: "detached" });
  });
  await step("transfers", async () => {
    await setSpeed(p, 2500);
    await row(p, "Left", "catalogue.pdf").click();
    await row(p, "Left", "launch-film.mp4").click({ modifiers: ["Control"] });
    await row(p, "Left", "photos").click({ modifiers: ["Control"] });
    await p.keyboard.press("F5");
    await p.waitForTimeout(3500);
    await shot("crossing");
    await p.keyboard.press("Control+j");
    await p.waitForTimeout(300);
    await shot("all-transfers");
    await p.keyboard.press("Control+j");
    await setSpeed(p, 0);
    await idle(p);
  });
  await step("conflict", async () => {
    await row(p, "Left", "index.html").click();
    await p.keyboard.press("F5");
    await p.getByRole("button", { name: "1 question" }).click();
    await d.getByText("index.html is already there").waitFor();
    await shot("conflict");
    await d.getByRole("button", { name: "Leave it" }).click();
  });
  await step("failed", async () => {
    await invoke(p, "queue_do", { action: "hold", ids: [] });
    put("local/work/old-notes.txt", "x");
    await L.getByRole("button", { name: "Refresh" }).click();
    await row(p, "Left", "old-notes.txt").click();
    await p.keyboard.press("F5");
    await p.getByRole("button", { name: "Resume" }).waitFor();
    rmSync(at("local/work/old-notes.txt"));
    await p.getByRole("button", { name: "Resume" }).click();
    await p.getByText("1 transfer did not finish.").waitFor();
    await p.keyboard.press("Control+j");
    await p.getByRole("radio", { name: /Problems/ }).click();
    await p.getByRole("option").first().click();
    await shot("problems");
    await p.getByRole("button", { name: "Remove" }).click();
    await p.keyboard.press("Control+j");
    await L.getByRole("button", { name: "Refresh" }).click();
  });
  await step("compare", async () => {
    put("sftp/srv/shop/prices.csv", "item,price\nrye loaf,7.10\n");
    const old = new Date(Date.now() - 86_400_000);
    utimesSync(at("local/work/prices.csv"), old, old);
    put("local/work/contact.html", '<img src="img/logo.png"><a href="menu.pdf">Menu</a>');
    put("local/work/img/Logo.PNG", "picture");
    put("local/work/.env", "PASSWORD=not-a-real-one");
    put("local/work/film.bin", "x".repeat(3_000_000));
    await p.keyboard.press("Control+d");
    await d.getByText(/Delete what the left side/).click();
    await d.getByRole("button", { name: "Compare", exact: true }).click();
    await d.getByText(/things to look at/).waitFor();
    await shot("compare");
    await d.getByRole("button", { name: "Save as route" }).click();
    await p.keyboard.press("Enter");
    await d.getByText("Saved under Routes").waitFor();
    await d.getByRole("button", { name: "See what is different in prices.csv" }).click();
    await d.getByRole("table").waitFor();
    await shot("difference");
    await d.getByRole("button", { name: "Back to the list" }).click();
    await d.getByLabel("What changed, for your records").fill("New prices and a contact page");
    await d
      .getByLabel("Page to check before and after")
      .fill(`http://127.0.0.1:${(site.address() as AddressInfo).port}/`);
    await d.getByText(/^Yes, delete/).click();
    await setSpeed(p, 150);
    await d.getByRole("button", { name: /^Deliver/ }).click();
    await p
      .getByText(/of \d+ ready/)
      .first()
      .waitFor();
    await p.waitForTimeout(700);
    await shot("loading");
    await setSpeed(p, 0);
    await p.getByText(/Live on/).waitFor({ timeout: 30_000 });
    await shot("live");
  });
  await step("route", async () => {
    put("sftp/srv/shop/contact.html", "The client changed the phone number\n");
    put("local/work/prices.csv", "item,price\nrye loaf,7.40\nplum cake,5.00\n");
    await p.keyboard.press("Control+Shift+d");
    await d.getByRole("button", { name: "Check for changes" }).waitFor();
    await shot("routes");
    await d.getByRole("button", { name: "Check for changes" }).click();
    await d.getByText(/changed on the other side/).waitFor();
    await shot("route-check");
    broken = true;
    await d.getByRole("button", { name: /^Deliver/ }).click();
    await p.getByText(/It answered well before/).waitFor({ timeout: 30_000 });
    await shot("page-broke");
    await p.getByRole("button", { name: "See or undo" }).click();
    await d.getByRole("button", { name: /^Undo/ }).waitFor();
    await d.getByRole("button", { name: "Is it still as delivered?" }).click();
    await d.getByText(/^Yes\. /).waitFor();
    await shot("logbook");
    broken = false;
    await d.getByRole("button", { name: /^Undo/ }).click();
    await p.getByText(/back as it was/).waitFor({ timeout: 30_000 });
    // The delivery removed what the next pictures need.
    put(
      "sftp/srv/shop/js/cart.js",
      "// Adds up the basket.\nexport const total = (items) => items.reduce((n, i) => n + i.price, 0);\n",
    );
    put("sftp/srv/shop/robots.txt", "User-agent: *\nAllow: /\n");
    await R.getByRole("button", { name: "Refresh" }).click();
    await row(p, "Right", "robots.txt").waitFor();
  });
  await step("preview", async () => {
    await row(p, "Right", "js").dblclick();
    await row(p, "Right", "cart.js").click();
    await p.keyboard.press("Space");
    await d.getByText("Adds up the basket").waitFor();
    await shot("preview-code");
    await p.keyboard.press("Escape");
    await goTo(p, "Right", "/srv/shop");
  });
  await step("empty", async () => {
    mkdirSync(at("sftp/srv/shop/drafts"), { recursive: true });
    await goTo(p, "Right", "/srv/shop/drafts");
    await R.getByRole("button", { name: "Refresh" }).click();
    await p.waitForTimeout(400);
    await shot("empty-folder");
    await goTo(p, "Right", "/srv/no-such-folder");
    await R.getByText("This folder cannot be opened").waitFor();
    await shot("missing-folder");
    await R.getByText("Go up one folder").click();
    await row(p, "Right", "shop").waitFor();
    await goTo(p, "Right", "/srv/shop");
  });
  await step("permissions", async () => {
    await menu(row(p, "Right", "robots.txt"), /Permissions/);
    await shot("permissions");
  });
  await step("menu", async () => {
    await row(p, "Right", "robots.txt").click();
    await row(p, "Right", "robots.txt").click({ button: "right" });
    await shot("context-menu");
    await p.keyboard.press("Escape");
  });
  await step("palette", async () => {
    await p.keyboard.press("Control+k");
    await d.waitFor();
    await shot("palette");
  });
  await step("shortcuts", async () => {
    await p.keyboard.press("Control+k");
    await p.getByRole("combobox").fill("keyboard shortcuts");
    await p.keyboard.press("Enter");
    await d.getByRole("heading", { name: "Keyboard shortcuts" }).waitFor();
    await shot("shortcuts");
  });
  await step("settings", async () => {
    await p.keyboard.press("Control+,");
    await shot("settings");
    await d.getByRole("button", { name: "Transfers" }).click();
    await shot("settings-transfers");
    await d.getByRole("button", { name: "Deliveries" }).click();
    await shot("settings-deliveries");
  });
  await step("import", async () => {
    await p.keyboard.press("Control+k");
    await p.getByRole("combobox").fill("import sites");
    await p.keyboard.press("Enter");
    await d.getByRole("button", { name: "Look in SSH config" }).waitFor();
    await shot("import");
    await d.getByRole("button", { name: "Look in SSH config" }).click();
    await d.getByText("Found 2 sites").waitFor();
    await shot("import-found");
  });
  await step("edits", async () => {
    await row(p, "Right", "robots.txt").click();
    await p.keyboard.press("F4");
    await p.getByRole("button", { name: "Editing 1" }).waitFor();
    await p.waitForTimeout(400);
    await p.getByRole("button", { name: "Editing 1" }).click();
    await p.waitForTimeout(250);
    await shot("editing");
    await p.getByRole("button", { name: "Done" }).click();
  });
  await step("s3", async () => {
    await p.keyboard.press("Control+n");
    await d.getByText("S3 storage").click();
    await d.getByLabel("Name", { exact: true }).fill("Media bucket");
    await d.getByRole("combobox", { name: "Service" }).click();
    await p.getByRole("option", { name: "MinIO" }).click();
    await d.getByLabel("Endpoint").fill("http://127.0.0.1:14353");
    await d.getByLabel("Bucket").fill("bakery-media");
    await d.getByLabel("Access key", { exact: true }).fill("FERRYTESTKEY");
    await d.getByLabel("Secret access key").fill("ferry-test-secret");
    await shot("new-s3-site");
    await d.getByRole("button", { name: "Save", exact: true }).click();
    await R.getByRole("button", { name: "New tab" }).click();
    await R.getByRole("button", { name: /^Media bucket/ }).click();
    await row(p, "Right", "2026").waitFor();
    await row(p, "Left", "prices.csv").click();
    await p.keyboard.press("F5");
    await row(p, "Right", "prices.csv").waitFor();
    await idle(p);
    await row(p, "Right", "prices.csv").click();
    await p.keyboard.press("Alt+Enter");
    await d.getByLabel("Content type").waitFor();
    await shot("s3-details");
    await p.keyboard.press("Escape");
    await menu(row(p, "Right", "prices.csv"), /Create share link/);
    await p.getByLabel("Links").waitFor();
    await shot("share-link");
  });
  await step("changed-key", async () => {
    await R.getByRole("tab").first().click();
    await servers.newIdentity();
    await R.getByRole("button", { name: "Refresh" }).click();
    await R.getByText("looks different").waitFor({ timeout: 15_000 });
    await shot("changed-identity");
  });
  await step("offline", async () => {
    await R.getByRole("tab").nth(1).click();
    servers();
    await R.getByRole("button", { name: "Refresh" }).click();
    await R.getByText(/No connection/).waitFor({ timeout: 40_000 });
    await shot("offline");
  });
} finally {
  console.log("problems", app.problems);
  console.log(`axe looked at ${audited} screens and found ${faults.size} faults`);
  for (const [k, v] of faults) console.log("-", k, "\n   ", v.replaceAll("\n", " "));
  await forget(p).catch(() => {});
  await app.kill();
  servers();
}
process.exit(0);
