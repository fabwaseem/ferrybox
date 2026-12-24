// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Waseem Anjum
import { create } from "zustand";
import { nothing, type Picked, type Sort } from "./entries";
import {
  type AppError,
  asError,
  type Edit,
  type Entry,
  ipc,
  LOCAL,
  type Route,
  type Settings,
  type Site,
  type Start,
  type Tick,
} from "./ipc";

export type Side = "left" | "right";
export const other = (s: Side): Side => (s === "left" ? "right" : "left");

export interface Tab {
  id: string;
  /** `null` shows the list of places to go. */
  site: number | null;
  /** Empty until connected: the site then says where it starts. */
  path: string;
  back: string[];
  forward: string[];
}
export interface Pane {
  tabs: Tab[];
  active: string;
  sort: Sort;
}
export interface TabUi extends Picked {
  filter: string;
  filtering: boolean;
}
export const freshUi: TabUi = { ...nothing, filter: "", filtering: false };

export type DialogState =
  | { type: "site"; site: Site | null; protocol?: Site["protocol"] }
  | { type: "import" }
  | { type: "settings"; page?: string }
  | { type: "shortcuts" }
  | { type: "palette" }
  | { type: "access"; site: number; error: AppError }
  | { type: "name"; title: string; label: string; value: string; action: string; run: (name: string) => Promise<void> }
  | {
      type: "confirm";
      title: string;
      text: string;
      action: string;
      danger?: boolean;
      run: () => Promise<void> | void;
      cancel?: () => void;
    }
  | { type: "delete"; side: Side; entries: Entry[] }
  | { type: "mode"; side: Side; entries: Entry[] }
  | { type: "details"; side: Side; entries: Entry[] }
  | { type: "share"; side: Side; entries: Entry[] }
  | { type: "copyWith"; side: Side; entries: Entry[] }
  | { type: "preview"; side: Side; path: string }
  | { type: "conflicts" }
  | { type: "sync"; route?: Route }
  | { type: "routes" }
  | { type: "logbook"; trip?: string };

export interface Toast {
  id: number;
  text: string;
  hint?: string;
  tone: "plain" | "buoy";
  action?: { label: string; run: () => void };
}

const emptyCounts = {
  queued: 0,
  running: 0,
  paused: 0,
  conflict: 0,
  failed: 0,
  done: 0,
  skipped: 0,
  ready: 0,
  cancelled: 0,
  bytesLeft: 0,
};

interface State {
  start: Start | null;
  settings: Settings;
  panes: Record<Side, Pane>;
  ui: Record<string, TabUi>;
  focus: Side;
  /** Share of the width the left pane takes. */
  split: number;
  manifest: { open: boolean; height: number; filter: "active" | "problems" | "finished" };
  dialog: DialogState | null;
  toasts: Toast[];
  tick: Tick;
  /** Grows when the list of jobs changed. */
  jobsVersion: number;
  edits: Edit[];
}

export const newTab = (site: number | null, path = ""): Tab => ({
  id: crypto.randomUUID(),
  site,
  path,
  back: [],
  forward: [],
});

const pane = (t: Tab): Pane => ({ tabs: [t], active: t.id, sort: { key: "name", down: false } });

export const useStore = create<State>(() => ({
  start: null,
  settings: {} as Settings,
  panes: { left: pane(newTab(LOCAL)), right: pane(newTab(null)) },
  ui: {},
  focus: "left",
  split: 0.5,
  manifest: { open: false, height: 220, filter: "active" },
  dialog: null,
  toasts: [],
  tick: {
    active: [],
    counts: emptyCounts,
    held: false,
    rate: 0,
    changed: false,
    touched: [],
    blocked: [],
    moored: [],
    delivery: null,
    retrying: null,
  },
  jobsVersion: 0,
  edits: [],
}));

const { getState: get, setState: set } = useStore;

export const activeTab = (side: Side, s = get()): Tab => {
  const p = s.panes[side];
  return p.tabs.find((t) => t.id === p.active) ?? (p.tabs[0] as Tab);
};
export const tabUi = (id: string, s = get()): TabUi => s.ui[id] ?? freshUi;

export function setPane(side: Side, change: (p: Pane) => Partial<Pane>) {
  set((s) => ({ panes: { ...s.panes, [side]: { ...s.panes[side], ...change(s.panes[side]) } } }));
}
export function setTab(side: Side, id: string, change: Partial<Tab>) {
  setPane(side, (p) => ({ tabs: p.tabs.map((t) => (t.id === id ? { ...t, ...change } : t)) }));
}
export function setUi(id: string, change: Partial<TabUi>) {
  set((s) => ({ ui: { ...s.ui, [id]: { ...(s.ui[id] ?? freshUi), ...change } } }));
}

/** Show another folder in the active tab and remember the way back. */
export function go(side: Side, path: string, how: "push" | "back" | "forward" = "push", select?: string) {
  const t = activeTab(side);
  if (path === t.path && how === "push") return;
  const back = how === "back" ? t.back.slice(0, -1) : t.path ? [...t.back, t.path].slice(-100) : t.back;
  const forward = how === "forward" ? t.forward.slice(0, -1) : how === "back" ? [...t.forward, t.path] : [];
  setTab(side, t.id, { path, back, forward });
  setUi(t.id, select ? { ...freshUi, selected: new Set([select]), cursor: select, anchor: select } : freshUi);
}

export function visit(side: Side, site: number, path = "", inNewTab = false) {
  const t = activeTab(side);
  if (inNewTab) {
    const n = newTab(site, path);
    setPane(side, (p) => ({ tabs: [...p.tabs, n], active: n.id }));
  } else {
    setTab(side, t.id, { site, path, back: [], forward: [] });
    setUi(t.id, freshUi);
  }
  set({ focus: side });
}

export function openTab(side: Side) {
  const n = newTab(null);
  setPane(side, (p) => ({ tabs: [...p.tabs, n], active: n.id }));
  set({ focus: side });
}

export function closeTab(side: Side, id: string) {
  setPane(side, (p) => {
    const i = p.tabs.findIndex((t) => t.id === id);
    const tabs = p.tabs.filter((t) => t.id !== id);
    if (!tabs.length) tabs.push(newTab(null));
    const active = p.active === id ? (tabs[Math.max(0, Math.min(i, tabs.length - 1))] as Tab).id : p.active;
    return { tabs, active };
  });
}

/** Tabs of a site that was deleted go back to the list of places. */
export function leaveSite(site: number) {
  for (const side of ["left", "right"] as const) {
    setPane(side, (p) => ({ tabs: p.tabs.map((t) => (t.site === site ? { ...newTab(null), id: t.id } : t)) }));
  }
}

export const openDialog = (dialog: DialogState | null) => set({ dialog });
export const closeDialog = () => set({ dialog: null });

let nextToast = 1;
export function toast(text: string, more: Partial<Omit<Toast, "id" | "text">> = {}) {
  const id = nextToast++;
  set((s) => ({ toasts: [...s.toasts.slice(-3), { id, text, tone: "plain", ...more }] }));
  setTimeout(() => dropToast(id), more.tone === "buoy" || more.action ? 9000 : 4000);
}
export const dropToast = (id: number) => set((s) => ({ toasts: s.toasts.filter((t) => t.id !== id) }));

/** Tell the user about a problem in the place that helps most. */
export function report(e: unknown) {
  const err = asError(e);
  if (err.kind === "cancelled") return;
  toast(err.message, { hint: err.hint, tone: "buoy" });
}

/** Run something and report what goes wrong. True when it worked. */
export async function attempt(run: () => Promise<unknown>): Promise<boolean> {
  try {
    await run();
    return true;
  } catch (e) {
    report(e);
    return false;
  }
}

export async function saveSettings(change: Partial<Settings>) {
  const before = get().settings;
  set({ settings: { ...before, ...change } });
  if (!(await attempt(async () => set({ settings: await ipc.saveSettings({ ...before, ...change }) })))) {
    set({ settings: before });
  }
}

// ---- what is remembered between runs

interface SavedView {
  panes: Record<Side, { tabs: { site: number | null; path: string }[]; at: number; sort: Sort }>;
  split: number;
  manifest: State["manifest"];
}

function view(s: State): SavedView {
  const one = (p: Pane) => ({
    tabs: p.tabs.map(({ site, path }) => ({ site, path })),
    at: Math.max(
      0,
      p.tabs.findIndex((t) => t.id === p.active),
    ),
    sort: p.sort,
  });
  return { panes: { left: one(s.panes.left), right: one(s.panes.right) }, split: s.split, manifest: s.manifest };
}

export function restore(start: Start, sites: Site[]) {
  set({ start, settings: start.settings });
  const v = start.view as SavedView | null;
  const known = (site: number | null) => site === LOCAL || site === null || sites.some((x) => x.id === site);
  const first = newTab(LOCAL, start.home);
  if (!v?.panes) {
    set((s) => ({ panes: { ...s.panes, left: pane(first) } }));
  } else {
    const one = (p: SavedView["panes"]["left"]): Pane => {
      const tabs = p.tabs.filter((t) => known(t.site)).map((t) => newTab(t.site, t.path));
      if (!tabs.length) tabs.push(newTab(null));
      return { tabs, active: (tabs[p.at] ?? (tabs[0] as Tab)).id, sort: p.sort };
    };
    set({ panes: { left: one(v.panes.left), right: one(v.panes.right) }, split: v.split, manifest: v.manifest });
  }
  let last = JSON.stringify(view(get()));
  let timer: ReturnType<typeof setTimeout> | undefined;
  useStore.subscribe((s, p) => {
    if (s.panes === p.panes && s.split === p.split && s.manifest === p.manifest) return;
    clearTimeout(timer);
    timer = setTimeout(() => {
      const now = JSON.stringify(view(get()));
      if (now !== last) {
        last = now;
        ipc.saveView(JSON.parse(now)).catch(() => {});
      }
    }, 400);
  });
}
