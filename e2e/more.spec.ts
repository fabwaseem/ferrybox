// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Waseem Anjum
import { readdirSync, readFileSync } from "node:fs";
import { expect, test } from "@playwright/test";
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

test.describe.configure({ mode: "serial" });

let app: Running;
let servers: Awaited<ReturnType<typeof services>>;
const env = { FERRYBOX_TEST_PICK: at("export.json"), FERRYBOX_TEST_IMPORT: at("import") };

test.beforeAll(async () => {
  prepare();
  put(
    "import/filezilla",
    `<?xml version="1.0"?><FileZilla3><Servers><Folder>Clients<Server><Host>127.0.0.1</Host><Port>14351</Port><Protocol>1</Protocol><User>deckhand</User><Pass encoding="base64">${Buffer.from("harbour-test").toString("base64")}</Pass><Logontype>1</Logontype><Name>Pier one</Name></Server></Folder></Servers></FileZilla3>`,
  );
  put("import/ssh", "Host pier-two\n  HostName 127.0.0.1\n  Port 14351\n  User deckhand\n");
  servers = await services();
  app = await launch(env);
});
test.afterEach(async () => {
  const t = test.info();
  if (t.status !== t.expectedStatus) await app.page.screenshot({ path: "test-results/failed.png" }).catch(() => {});
});
test.afterAll(async () => {
  if (app) await forget(app.page).catch(() => {});
  await app?.kill();
  servers?.();
  expect(app?.problems ?? []).toEqual([]);
});

const imported = async (source: string, passwords: boolean) => {
  const p = app.page;
  await p.keyboard.press("Control+k");
  await p.getByRole("combobox", { name: /Search commands/ }).fill("import sites");
  await p.keyboard.press("Enter");
  const d = p.getByRole("dialog");
  await d.getByRole("button", { name: `Look in ${source}` }).click();
  await expect(d.getByText("Found 1 site")).toBeVisible();
  const box = d.getByRole("checkbox", { name: /Also bring over/ });
  if (passwords) {
    // Never on by itself.
    await expect(box).not.toBeChecked();
    await box.click();
  } else await expect(box).toHaveCount(0);
  await d.getByRole("button", { name: "Add 1 site" }).click();
  await expect(d).toHaveCount(0);
};

test("imports from FileZilla and SSH config, passwords only when asked", async () => {
  const p = app.page;
  await imported("FileZilla", true);
  await imported("SSH config", false);
  await pane(p, "Right")
    .getByRole("button", { name: /^Clients \/ Pier one/ })
    .click();
  await pane(p, "Right").getByRole("button", { name: "Trust and connect" }).click();
  await expect(row(p, "Right", "srv")).toBeVisible();
  await goTo(p, "Right", "/srv/shop");
  await expect(row(p, "Right", "robots.txt")).toBeVisible();
});

test("a wrong password is refused, the right one opens the site", async () => {
  // Never connect to pier-two: signing in with a key would ask this PC's real ssh-agent.
  const p = app.page;
  await pane(p, "Left").getByRole("button", { name: "New tab" }).click();
  await pane(p, "Left").getByRole("button", { name: "New site" }).click();
  const d = p.getByRole("dialog");
  await d.getByLabel("Name", { exact: true }).fill("Pier three");
  await d.getByLabel("Server").fill("127.0.0.1");
  await d.getByLabel("Port").fill("14351");
  await d.getByLabel("User name").fill("deckhand");
  await d.getByRole("textbox", { name: "Password" }).fill("wrong");
  await d.getByRole("button", { name: "Save and connect" }).click();
  const l = pane(p, "Left");
  await expect(l.getByText("Pier three did not let you in")).toBeVisible();
  await l.getByRole("textbox", { name: "Password" }).fill("harbour-test");
  await l.getByRole("button", { name: "Connect" }).click();
  await expect(row(p, "Left", "srv")).toBeVisible();
  await p.keyboard.press("Control+w");
  await expect(l.getByRole("tab")).toHaveCount(1);
});

test("pause, resume and closing while busy", async () => {
  const p = app.page;
  await goTo(p, "Left", at("local", "work"));
  await setSpeed(p, 3000);
  await row(p, "Left", "launch-film.mp4").click();
  await p.keyboard.press("F5");
  await p.getByRole("listitem", { name: /launch-film.mp4, [1-6]\d percent/ }).waitFor({ timeout: 15_000 });
  await p.getByRole("button", { name: "Pause all transfers" }).click();
  await expect(p.locator("[data-strip]")).toContainText("1 transfer waiting");
  const part = () => readdirSync(at("sftp/srv/shop")).find((n) => n.endsWith(".ferrypart"));
  expect(part()).toBeTruthy();
  await p.getByRole("button", { name: "Resume" }).click();
  await expect(p.locator(".crate")).toBeVisible();
  await p.getByRole("button", { name: "Close", exact: true }).click();
  const d = p.getByRole("dialog");
  await expect(d.getByText("Close while files are moving?")).toBeVisible();
  await d.getByRole("button", { name: "Cancel" }).click();
  await setSpeed(p, 0);
  await idle(p);
  expect(readFileSync(at("sftp/srv/shop/launch-film.mp4")).equals(readFileSync(at("local/work/launch-film.mp4")))).toBe(
    true,
  );
  expect(part()).toBeUndefined();
});

test("two transfers list, filter and clear", async () => {
  const p = app.page;
  await p.keyboard.press("Control+j");
  await p.getByRole("radio", { name: /Finished/ }).click();
  await expect(p.getByRole("option").first()).toContainText("launch-film.mp4");
  await p.getByRole("button", { name: "Clear list" }).click();
  await expect(p.getByText("Finished transfers are listed here.")).toBeVisible();
  await p.keyboard.press("Control+j");
});

test("details of a folder and the permissions editor", async () => {
  const p = app.page;
  await row(p, "Right", "robots.txt").click({ button: "right" });
  await p.getByRole("menuitem", { name: /Permissions/ }).click();
  const d = p.getByRole("dialog");
  await expect(d.getByText("Permissions of robots.txt")).toBeVisible();
  await p.keyboard.press("Escape");
  await row(p, "Right", "js").click();
  await p.keyboard.press("Alt+Enter");
  await d.getByRole("button", { name: "Add up the size" }).click();
  await expect(d.getByText(/1 file/)).toBeVisible();
  await p.keyboard.press("Escape");
});

test("settings: theme, export without passwords, about", async () => {
  const p = app.page;
  await p.keyboard.press("Control+,");
  const d = p.getByRole("dialog");
  await d.getByRole("radio", { name: "Dark" }).click();
  await expect(p.locator("html")).toHaveAttribute("data-theme", "dark");
  await d.getByRole("radio", { name: "Light" }).click();
  await d.getByRole("button", { name: "Trusted servers" }).click();
  await expect(d.getByText("127.0.0.1:14351")).toBeVisible();
  await d.getByRole("button", { name: "Your data" }).click();
  await d.getByRole("button", { name: "Export data" }).click();
  await expect(p.getByText("Export saved.")).toBeVisible();
  const dump = readFileSync(at("export.json"), "utf8");
  expect(JSON.parse(dump).sites.length).toBe(3);
  expect(dump).toContain("Pier one");
  expect(dump).not.toContain("harbour-test");
  // Nothing secret in the database either.
  expect(readFileSync(at("data/ferrybox.db")).includes("harbour-test")).toBe(false);
  await d.getByRole("button", { name: "About" }).click();
  await expect(
    d.getByText("Copyright © 2026 Waseem Anjum. GNU Affero General Public License, version 3 only."),
  ).toBeVisible();
  await expect(d.getByRole("button", { name: "fabwaseem.com" })).toBeVisible();
  await p.screenshot({ path: "test-results/about.png" });
  await p.keyboard.press("Escape");
});

test("a changed server identity stops everything until it is confirmed", async () => {
  const p = app.page;
  await servers.newIdentity();
  await p.keyboard.press("F6");
  await pane(p, "Right").getByRole("button", { name: "Refresh" }).click();
  const r = pane(p, "Right");
  await expect(r.getByText("Stop: 127.0.0.1 looks different")).toBeVisible({ timeout: 15_000 });
  const yes = r.getByRole("button", { name: "Trust the new identity" });
  await expect(yes).toBeDisabled();
  await r.getByRole("checkbox").click();
  await yes.click();
  await expect(row(p, "Right", "robots.txt")).toBeVisible();
});

test("files dropped from another program reach the queue", async () => {
  // The gesture needs a real mouse; this hands the app the event Tauri raises for it.
  const p = app.page;
  const box = await row(p, "Right", "js").boundingBox();
  if (!box) throw new Error("not on screen");
  await p.evaluate(
    async ({ x, y, path }) => {
      const m = await import(/* @vite-ignore */ `${location.origin}/src/features/panes/drag.ts`);
      m.fromOutside({ type: "drop", paths: [path], position: { x: x * devicePixelRatio, y: y * devicePixelRatio } });
    },
    { x: box.x + 60, y: box.y + 12, path: at("local", "work", "prices.csv") },
  );
  await expect.poll(() => readdirSync(at("sftp/srv/shop/js"))).toContain("prices.csv");
});
