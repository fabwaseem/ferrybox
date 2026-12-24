// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Waseem Anjum
import "./styles/tokens.css";
import { QueryClientProvider } from "@tanstack/react-query";
import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import { App } from "./features/app/App";
import { client } from "./lib/data";
import { asError, ipc } from "./lib/ipc";
import { restore } from "./lib/store";

// The web view's own menu offers "Reload" and "Save as", which make no sense here.
window.addEventListener("contextmenu", (e) => {
  if (!(e.target instanceof HTMLElement && e.target.closest("input, textarea, .readable"))) e.preventDefault();
});

const root = createRoot(document.getElementById("root") as HTMLElement);

async function begin() {
  try {
    const [start, sites] = await Promise.all([ipc.start(), ipc.sites()]);
    client.setQueryData(["sites"], sites);
    restore(start, sites);
    root.render(
      <StrictMode>
        <QueryClientProvider client={client}>
          <App />
        </QueryClientProvider>
      </StrictMode>,
    );
  } catch (e) {
    root.render(<p style={{ padding: 24 }}>Ferrybox could not start. {asError(e).message}</p>);
  }
  await document.fonts.ready;
  requestAnimationFrame(() => ipc.ready());
}
begin();
