// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Waseem Anjum
import { readdirSync, readFileSync, renameSync, utimesSync } from "node:fs";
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

let app: Running;
let servers: Awaited<ReturnType<typeof services>>;
const problems: string[] = [];
const env = { FERRYBOX_TEST_PICK: at("user.key").replaceAll("\\", "/"), FERRYBOX_TEST_IMPORT: at("import") };
const same = (name: string) => readFileSync(at("sftp/srv/shop", name)).equals(readFileSync(at("local/work", name)));

test.beforeAll(async () => {
  prepare();
  put(
    "import/winscp",
    "[Sessions\\Clients/Old%20pier]\nHostName=127.0.0.1\nPortNumber=14351\nUserName=deckhand\nFSProtocol=2\n",
  );
  servers = await services();
  app = await launch(env);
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
  expect(problems).toEqual([]);
});

test("signs in with a key file, after comparing the fingerprint", async () => {
  const p = app.page;
  const r = pane(p, "Right");
  const d = p.getByRole("dialog");
  await goTo(p, "Left", at("local", "work"));
  await r.getByRole("button", { name: "New site" }).click();
  await d.getByLabel("Name", { exact: true }).fill("Key pier");
  await d.getByLabel("Server").fill("127.0.0.1");
  await d.getByLabel("Port").fill("14351");
  await d.getByLabel("User name").fill("deckhand");
  await d.getByText("Key file", { exact: true }).click();
  await d.getByRole("button", { name: /^(Choose|Browse)/ }).click();
  await expect(d.getByRole("textbox", { name: "Key file", exact: true })).toHaveValue(/user\.key$/);
  await d.getByRole("button", { name: "More options" }).click();
  await d.getByLabel("Start folder on the server").fill("/srv/shop");
  await d.getByRole("button", { name: "Save and connect" }).click();
  await expect(r.getByText("First visit to 127.0.0.1")).toBeVisible();
  const shown = await r.getByText(/^SHA256:/).innerText();
  const box = r.getByLabel(/^Compare with the fingerprint/);
  await box.fill(`${shown.slice(0, -1)}${shown.endsWith("A") ? "B" : "A"}`);
  await expect(r.getByText("They do not match. Do not connect.")).toBeVisible();
  await box.fill(`256 ${shown} root@pier (ED25519)`);
  await expect(r.getByText("They match. This is the right server.")).toBeVisible();
  await r.getByRole("button", { name: "Trust and connect" }).click();
  await expect(row(p, "Right", "robots.txt")).toBeVisible();
});

test("a lost server is waited for, also across a restart, and nothing is damaged", async () => {
  let p = app.page;
  const strip = () => p.locator("[data-strip]");
  await setSpeed(p, 4000);
  await row(p, "Left", "launch-film.mp4").click();
  await p.keyboard.press("F5");
  await p.getByRole("listitem", { name: /launch-film.mp4, [2-4]\d percent/ }).waitFor({ timeout: 20_000 });
  await servers.down();
  await expect(strip()).toContainText(/No connection to Key pier\. Trying again in \d+ s\. Your files are safe\./, {
    timeout: 15_000,
  });
  const part = readdirSync(at("sftp/srv/shop")).find((n) => n.endsWith(".ferrypart"));
  expect(part).toBeTruthy();
  await p.screenshot({ path: "test-results/retrying.png" });

  // First recovery: the server comes back.
  await servers.up();
  await p.getByRole("button", { name: "Try now" }).click();
  await p.getByRole("listitem", { name: /launch-film.mp4, [3-7]\d percent/ }).waitFor({ timeout: 15_000 });

  // Second: it goes away again, and then the app as well.
  await servers.down();
  await expect(strip()).toContainText("Trying again in", { timeout: 15_000 });
  problems.push(...app.problems);
  await app.kill();
  await servers.up();
  app = await launch(env);
  p = app.page;
  await expect(strip()).toContainText("1 transfer waiting");
  await setSpeed(p, 0);
  await p.getByRole("button", { name: "Resume" }).click();
  await idle(p);
  expect(same("launch-film.mp4")).toBe(true);
  expect(readdirSync(at("sftp/srv/shop")).filter((n) => n.includes(".ferry"))).toEqual([]);
});

test("a failed transfer says why and can be retried", async () => {
  const p = app.page;
  await p.getByRole("button", { name: "Pause all transfers" }).waitFor({ state: "detached" });
  await expect(row(p, "Left", "catalogue.pdf")).toBeVisible();
  await invoke(p, "queue_do", { action: "hold", ids: [] });
  await row(p, "Left", "catalogue.pdf").click();
  await p.keyboard.press("F5");
  await expect(p.locator("[data-strip]")).toContainText("1 transfer waiting");
  renameSync(at("local/work/catalogue.pdf"), at("local/away.pdf"));
  await p.getByRole("button", { name: "Resume" }).click();
  await expect(p.locator("[data-strip]")).toContainText("1 transfer did not finish.");
  await p.keyboard.press("Control+j");
  await p.getByRole("radio", { name: /Problems/ }).click();
  await expect(p.getByRole("option").first()).toContainText("catalogue.pdf");
  await p.screenshot({ path: "test-results/problems.png" });
  renameSync(at("local/away.pdf"), at("local/work/catalogue.pdf"));
  await p.getByRole("button", { name: "Retry" }).last().click();
  await expect.poll(() => readdirSync(at("sftp/srv/shop"))).toContain("catalogue.pdf");
  await idle(p);
  expect(same("catalogue.pdf")).toBe(true);
  await p.keyboard.press("Control+j");
});

test("compare warns before an older file replaces a newer one", async () => {
  const p = app.page;
  const d = p.getByRole("dialog");
  put("sftp/srv/shop/prices.csv", "item,price\nrye loaf,7.10\n");
  const old = new Date(Date.now() - 86_400_000);
  utimesSync(at("local/work/prices.csv"), old, old);
  await p.keyboard.press("Control+d");
  await d.getByRole("button", { name: "Compare", exact: true }).click();
  const r = d.getByRole("listitem").filter({ hasText: "prices.csv" });
  await expect(r).toContainText("Replaces a newer file");
  await expect(d.getByText(/1 newer file would be replaced by an older one/)).toBeVisible();
  await p.screenshot({ path: "test-results/newer.png" });
  await d.getByLabel("What to do with prices.csv").selectOption("none");
  await expect(d.getByText(/newer file would be replaced/)).toHaveCount(0);
  await p.keyboard.press("Escape");
});

test("imports WinSCP sessions from a chosen file", async () => {
  const p = app.page;
  const d = p.getByRole("dialog");
  await p.keyboard.press("Control+k");
  await p.getByRole("combobox", { name: /Search commands/ }).fill("import sites");
  await p.keyboard.press("Enter");
  // Not "Look": that would read the sessions of whoever runs this test.
  await d.getByRole("listitem").filter({ hasText: "WinSCP" }).getByRole("button", { name: "Choose file" }).click();
  await expect(d.getByText("Found 1 site")).toBeVisible();
  await d.getByRole("button", { name: "Add 1 site" }).click();
  await expect(d).toHaveCount(0);
  const sites = await invoke<{ name: string; host: string; port: number }[]>(p, "list_sites");
  expect(JSON.stringify(sites)).toContain("Old pier");
});
