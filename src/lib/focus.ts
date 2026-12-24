// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Waseem Anjum
import type { Side } from "./store";

const CONTROL = "button:not(:disabled), input:not(:disabled), [tabindex='0']";
const part = (q: string) => document.querySelector<HTMLElement>(q);

/** Puts the focus on what the pane shows: its files, a question, or the list of places. */
export function enterPane(side: Side) {
  const pane = `[data-pane="${side}"]`;
  const to = part(`${pane} [data-grid]`) ?? part(`${pane} [data-body]`) ?? part(pane)?.querySelector(CONTROL);
  (to as HTMLElement | null)?.focus({ preventScroll: true });
}

/** Moves between the parts of the window, like F6 in other desktop apps. */
export function nextPart(by: 1 | -1) {
  const enter: [string, () => void][] = [
    ["header", () => part("header")?.querySelector<HTMLElement>(CONTROL)?.focus()],
    ['[data-pane="left"]', () => enterPane("left")],
    ['[data-pane="right"]', () => enterPane("right")],
    ["[data-strip]", () => part("[data-strip]")?.querySelector<HTMLElement>(CONTROL)?.focus()],
  ];
  const now = enter.findIndex(([q]) => part(q)?.contains(document.activeElement));
  enter[(Math.max(now, by > 0 ? -1 : 0) + by + enter.length) % enter.length]?.[1]();
}
