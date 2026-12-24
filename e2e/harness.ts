// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Waseem Anjum
import { type ChildProcess, spawn, spawnSync } from "node:child_process";
import { cpSync, existsSync, mkdirSync, rmSync, writeFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { type Browser, chromium, expect, type Page } from "@playwright/test";

export const root = resolve(dirname(fileURLToPath(import.meta.url)), "..");
export const fixtures = join(root, ".fixtures", "e2e");
export const at = (...p: string[]) => join(fixtures, ...p);
const target = join(root, "src-tauri", "target", "debug");

const children = new Set<ChildProcess>();
process.on("exit", () => {
  for (const c of children) c.kill();
});

function run(cmd: string, args: string[], env: Record<string, string> = {}): ChildProcess {
  // An empty value means: not set.
  const all = Object.fromEntries(Object.entries({ ...process.env, ...env }).filter(([, v]) => v !== ""));
  const c = spawn(cmd, args, { cwd: root, env: all, stdio: ["pipe", "pipe", "pipe"] });
  children.add(c);
  c.stdout?.resume();
  c.stderr?.on("data", (d) => process.env.DEBUG && process.stderr.write(d));
  c.on("exit", () => children.delete(c));
  return c;
}
async function until<T>(f: () => Promise<T>, ms = 30_000): Promise<T> {
  const end = Date.now() + ms;
  for (;;) {
    try {
      return await f();
    } catch (e) {
      if (Date.now() > end) throw e;
      await new Promise((r) => setTimeout(r, 100));
    }
  }
}

export function noise(size: number, seed = 7): Buffer {
  const b = Buffer.alloc(size);
  let x = seed * 2654435761;
  for (let i = 0; i + 4 <= size; i += 4) {
    x ^= x << 13;
    x ^= x >>> 17;
    x ^= x << 5;
    b.writeInt32LE(x | 0, i);
  }
  return b;
}
export function put(path: string, data: string | Buffer) {
  mkdirSync(dirname(at(path)), { recursive: true });
  writeFileSync(at(path), data);
}

export function prepare() {
  if (existsSync(fixtures)) rmSync(fixtures, { recursive: true, force: true, maxRetries: 20, retryDelay: 250 });
  mkdirSync(at("local", "work"), { recursive: true });
  const shop = "sftp/srv/shop";
  put("local/work/index.html", "<!doctype html>\n<html>\n  <body>\n    <h1>Harbour bakery</h1>\n  </body>\n</html>\n");
  put("local/work/styles.css", "body {\n  color: #0e2a36;\n}\n");
  put("local/work/prices.csv", "item,price\nrye loaf,6.40\nseeded roll,1.90\n");
  put("local/work/photos/shopfront.jpg", noise(420_000));
  put("local/work/photos/oven.jpg", noise(310_000, 2));
  put("local/work/launch-film.mp4", noise(26_000_000, 3));
  put("local/work/catalogue.pdf", noise(9_000_000, 4));
  put(`${shop}/index.html`, "<!doctype html>\n<html>\n  <body>\n    <h1>Bakery</h1>\n  </body>\n</html>\n");
  put(`${shop}/robots.txt`, "User-agent: *\nAllow: /\n");
  put(
    `${shop}/js/cart.js`,
    "// Adds up the basket.\nexport const total = (items) => items.reduce((n, i) => n + i.price, 0);\n",
  );
  put(
    `${shop}/img/bread.svg`,
    '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 400 240"><rect width="400" height="240" fill="#f1e3c8"/><ellipse cx="200" cy="140" rx="130" ry="62" fill="#b86f2c"/><path d="M130 110q20 30 0 60M190 92q22 40 0 92M250 100q22 34 0 74" stroke="#f1e3c8" stroke-width="9" fill="none"/></svg>',
  );
  put(`${shop}/logs/access.log`, "GET / 200\n".repeat(400));
  put("ftp/public/notes.txt", "Hello from FTP\n");
  put("s3/bakery-media/2026/summer/menu.txt", "Summer menu\n");
  put("dav/shared/plan.md", "# Plan\n");
}

export async function services() {
  const vite = run(process.execPath, [join(root, "node_modules", "vite", "bin", "vite.js")]);
  let servers: ChildProcess;
  const start = async () => {
    servers = run(join(target, "examples", "servers.exe"), [fixtures]);
    const c = servers;
    await new Promise<void>((ok, no) => {
      c.stdout?.on("data", (d) => String(d).includes("ready") && ok());
      c.once("exit", () => no(new Error("the test servers did not start")));
    });
  };
  await start();
  await until(async () => {
    const r = await fetch("http://localhost:1435");
    if (!r.ok) throw new Error("vite is not ready");
  });
  const stop = () => {
    vite.kill();
    servers.kill();
  };
  /** Pulls the plug, as when the network goes away. */
  const down = async () => {
    const gone = new Promise((r) => servers.once("exit", r));
    servers.kill();
    await gone;
  };
  /** The same address with another identity, as after a reinstall or an attack. */
  const newIdentity = async () => {
    await down();
    rmSync(at("host.key"));
    await start();
  };
  return Object.assign(stop, { newIdentity, down, up: start });
}

export interface Running {
  page: Page;
  child: ChildProcess;
  problems: string[];
  /** End it the way a crash would. */
  kill: () => Promise<void>;
}

export async function launch(env: Record<string, string> = {}, exe = join(target, "ferrybox.exe")): Promise<Running> {
  const child = run(exe, [], {
    WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS: "--remote-debugging-port=9335",
    WEBVIEW2_USER_DATA_FOLDER: at("webview"),
    FERRYBOX_DATA_DIR: at("data"),
    FERRYBOX_TEST_NO_EDITOR: "1",
    FERRYBOX_TEST_HOME: at("local").replaceAll("\\", "/"),
    ...env,
  });
  const browser: Browser = await until(() => chromium.connectOverCDP("http://127.0.0.1:9335"));
  const page = await until(async () => {
    const p = browser.contexts()[0]?.pages()[0];
    if (!p) throw new Error("no page yet");
    return p;
  });
  const problems: string[] = [];
  page.on("console", (m) => m.type() === "error" && problems.push(m.text()));
  page.on("pageerror", (e) => problems.push(String(e)));
  page.setDefaultTimeout(5_000);
  await page.getByLabel("Left pane").waitFor({ timeout: 20_000 });
  const gone = new Promise<void>((r) => child.once("exit", () => r()));
  return {
    page,
    child,
    problems,
    kill: async () => {
      await browser.close().catch(() => {});
      // Only this app and the web view it started; a web view left behind would keep the port and the files.
      spawnSync("taskkill", ["/PID", String(child.pid), "/T", "/F"]);
      await gone;
      // The port must be free before the next start. No answer in time still means busy.
      await until(async () => {
        const up = await fetch("http://127.0.0.1:9335/json/version", { signal: AbortSignal.timeout(1000) }).then(
          () => true,
          (e: Error) => e.name === "TimeoutError",
        );
        if (up) throw new Error("still closing");
      });
    },
  };
}

export const keep = (from: string, to: string) => cpSync(at(from), at(to), { recursive: true });

export const pane = (p: Page, side: "Left" | "Right") => p.getByLabel(`${side} pane`);
export const row = (p: Page, side: "Left" | "Right", name: string) =>
  pane(p, side).getByRole("row").filter({ hasText: name });
export async function goTo(p: Page, side: "Left" | "Right", path: string) {
  await pane(p, side).locator("[data-grid]").focus();
  await p.keyboard.press("Control+l");
  await pane(p, side).getByLabel("Path", { exact: true }).fill(path);
  await p.keyboard.press("Enter");
}
/** Every transfer has finished. */
export const idle = (p: Page) =>
  expect(p.locator("[data-strip]")).toContainText(
    /arrived|Nothing on the water|Live on|back as it was|answered well before|called off/,
    { timeout: 30_000 },
  );
export const invoke = <T>(p: Page, cmd: string, args?: object) =>
  p.evaluate(
    ([c, a]) =>
      (
        window as unknown as { __TAURI_INTERNALS__: { invoke: (c: string, a?: object) => Promise<unknown> } }
      ).__TAURI_INTERNALS__.invoke(c as string, a as object),
    [cmd, args] as const,
  ) as Promise<T>;
export async function setSpeed(p: Page, speedLimit: number) {
  const s = await invoke<{ settings: object }>(p, "start");
  await invoke(p, "save_settings", { settings: { ...s.settings, speedLimit } });
}
/** Removes the test sites together with their entries in Windows Credential Manager. */
export async function forget(p: Page) {
  for (const s of await invoke<{ id: number }[]>(p, "list_sites")) await invoke(p, "delete_site", { id: s.id });
}
