// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Waseem Anjum
import tailwindcss from "@tailwindcss/vite";
import react from "@vitejs/plugin-react";
import { defineConfig } from "vitest/config";

export default defineConfig({
  plugins: [react(), tailwindcss()],
  resolve: { alias: { "@": new URL("./src", import.meta.url).pathname.replace(/^\/([A-Za-z]:)/, "$1") } },
  clearScreen: false,
  server: {
    port: 1435,
    strictPort: true,
    host: "localhost",
    watch: { ignored: ["**/src-tauri/**", "**/.fixtures/**"] },
  },
  // Inlined files would be blocked by the content security policy.
  build: { target: "chrome120", assetsInlineLimit: 0, sourcemap: false, chunkSizeWarningLimit: 900 },
  test: { include: ["src/**/*.test.ts"] },
});
