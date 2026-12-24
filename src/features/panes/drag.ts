// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Waseem Anjum

import { create } from "zustand";
import { folderNow, siteName } from "@/lib/data";
import { type Entry, ipc } from "@/lib/ipc";
import { base, isInside, parent } from "@/lib/paths";
import { attempt, type Side } from "@/lib/store";
import { os } from "@/lib/system";
import { copyTo, dropFiles, moveInto } from "../commands/actions";

// The web view cannot receive files from Explorer and use HTML drag and drop at
// the same time, so dragging inside the window is done with pointer events.

export interface Target {
  side: Side;
  /** A folder row or path crumb; otherwise the folder being shown. */
  dir: string | null;
}
interface DragState {
  carrying: { side: Side; entries: Entry[] } | null;
  /** Files coming from another program. */
  outside: boolean;
  x: number;
  y: number;
  over: Target | null;
  text: string;
}
const idle: DragState = { carrying: null, outside: false, x: 0, y: 0, over: null, text: "" };
export const useDrag = create<DragState>(() => idle);

function targetAt(x: number, y: number): Target | null {
  const el = document.elementFromPoint(x, y)?.closest<HTMLElement>("[data-dir], [data-pane]");
  const pane = el?.closest<HTMLElement>("[data-pane]")?.dataset.pane as Side | undefined;
  return pane ? { side: pane, dir: el?.dataset.dir ?? null } : null;
}

type Drop = { how: "copy" | "move"; to: string; site: number } | null;

export function judge(from: { side: Side; entries: Entry[] }, over: Target | null): Drop {
  if (!over) return null;
  const a = folderNow(from.side);
  const b = folderNow(over.side);
  const to = over.dir ?? b.path;
  if (b.tab.site === null || !to || a.tab.site === null) return null;
  if (a.tab.site === b.tab.site) {
    const useless = from.entries.every((e) => parent(e.path) === to || isInside(e.path, to));
    if (useless) return null;
    // Same place, same pane: people expect the file to move.
    if (from.side === over.side) return { how: "move", to, site: b.tab.site };
  }
  return { how: "copy", to, site: b.tab.site };
}

export function startDrag(down: React.PointerEvent, side: Side, entries: () => Entry[]) {
  if (down.button !== 0) return;
  const { clientX: x0, clientY: y0, pointerId } = down;
  let live = false;
  const stop = () => {
    window.removeEventListener("pointermove", move);
    window.removeEventListener("pointerup", up);
    window.removeEventListener("pointercancel", stop);
    window.removeEventListener("keydown", key, true);
    useDrag.setState(idle);
  };
  const key = (e: KeyboardEvent) => {
    if (e.key === "Escape" && live) {
      e.preventDefault();
      e.stopPropagation();
      stop();
    }
  };
  const move = (e: PointerEvent) => {
    if (e.pointerId !== pointerId) return;
    if (!live) {
      if (Math.hypot(e.clientX - x0, e.clientY - y0) < 6) return;
      const list = entries();
      if (!list.length) return stop();
      live = true;
      useDrag.setState({ carrying: { side, entries: list } });
    }
    const carrying = useDrag.getState().carrying;
    if (!carrying) return;
    const out = e.clientX < 0 || e.clientY < 0 || e.clientX >= window.innerWidth || e.clientY >= window.innerHeight;
    const site = folderNow(side).tab.site;
    // Handing files to other programs works on Windows only so far.
    if (out && site !== null && os === "windows") {
      stop();
      attempt(() =>
        ipc.dragOut(
          site,
          carrying.entries.map((x) => x.path),
        ),
      );
      return;
    }
    const over = targetAt(e.clientX, e.clientY);
    const drop = judge(carrying, over);
    const n = carrying.entries.length;
    const name = n === 1 ? (carrying.entries[0]?.name ?? "") : `${n} items`;
    const text = !drop
      ? name
      : `${drop.how === "move" ? "Move" : "Copy"} ${name} to ${over?.dir ? base(drop.to) || "/" : siteName(drop.site)}`;
    useDrag.setState({ x: e.clientX, y: e.clientY, over: drop ? over : null, text });
  };
  const up = (e: PointerEvent) => {
    const { carrying } = useDrag.getState();
    const over = live ? targetAt(e.clientX, e.clientY) : null;
    stop();
    if (!carrying) return;
    const drop = judge(carrying, over);
    if (!drop) return;
    const from = folderNow(carrying.side).tab.site;
    if (drop.how === "move") moveInto(carrying.side, carrying.entries, drop.to);
    else if (from !== null) copyTo(from, carrying.entries, drop.site, drop.to);
  };
  window.addEventListener("pointermove", move);
  window.addEventListener("pointerup", up);
  window.addEventListener("pointercancel", stop);
  window.addEventListener("keydown", key, true);
}

/** Files dragged in from another program. Windows counts in physical pixels, the others do not. */
export function fromOutside(e: {
  type: "enter" | "over" | "drop" | "leave";
  paths?: string[];
  position?: { x: number; y: number };
}) {
  if (e.type === "leave" || !e.position) {
    useDrag.setState(idle);
    return;
  }
  const k = os === "windows" ? devicePixelRatio : 1;
  const over = targetAt(e.position.x / k, e.position.y / k);
  if (e.type === "drop") {
    useDrag.setState(idle);
    if (over && e.paths?.length) dropFiles(over.side, over.dir, e.paths);
    return;
  }
  useDrag.setState({ outside: true, over });
}
