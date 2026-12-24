// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Waseem Anjum
import { defineConfig } from "@playwright/test";

export default defineConfig({
  testDir: "e2e",
  timeout: 40_000,
  globalTimeout: 600_000,
  workers: 1,
  fullyParallel: false,
  reporter: "list",
  outputDir: "test-results",
  expect: { timeout: 5_000 },
});
