// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Waseem Anjum
// Start the real app with fixtures and run a snippet: node e2e/probe.ts <file>
import { pathToFileURL } from "node:url";
import { launch, prepare, services } from "./harness.ts";

if (!process.env.KEEP) prepare();
const stop = await services();
const app = await launch();
try {
  const m = await import(pathToFileURL(process.argv[2] as string).href);
  await m.default(app.page);
} catch (e) {
  console.log("PROBE ERROR", String(e).slice(0, 1500));
}
console.log("problems", app.problems);
await app.kill();
stop();
process.exit(0);
