// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Waseem Anjum

import type { IconName } from "@/components/ui/icons";
import { capsOf, folderNow, reconnect, siteOf } from "@/lib/data";
import { isDir } from "@/lib/entries";
import { enterPane, nextPart } from "@/lib/focus";
import { ipc, LOCAL } from "@/lib/ipc";
import {
  activeTab,
  attempt,
  closeTab,
  openDialog,
  openTab,
  other,
  saveSettings,
  setPane,
  setUi,
  useStore,
} from "@/lib/store";
import { isDelete, isMod, os, words } from "@/lib/system";
import * as act from "./actions";

export interface Command {
  id: string;
  title: string;
  group: "Files" | "Go" | "Transfers" | "Places" | "Ferrybox";
  keys?: string;
  icon?: IconName;
  when?: () => boolean;
  run: () => void;
}

const get = useStore.getState;
const side = () => get().focus;
const picked = () => folderNow(side()).picked;
const site = () => activeTab(side()).site;
const some = () => picked().length > 0;
const here = () => site() !== null;
const oneFile = () => picked().length === 1 && !isDir(picked()[0] as never);
const files = () => some() && picked().every((e) => !isDir(e));
const pickedArg = () => ({ side: side(), entries: picked() });

export const commands: Command[] = [
  {
    id: "copy",
    title: "Copy to other side",
    group: "Files",
    keys: "F5",
    icon: "both",
    when: some,
    run: () => act.copyAcross(side()),
  },
  {
    id: "copyWith",
    title: "Copy with options",
    group: "Files",
    keys: "Shift+F5",
    when: some,
    run: () => openDialog({ type: "copyWith", ...pickedArg() }),
  },
  {
    id: "preview",
    title: "Preview",
    group: "Files",
    keys: "Space",
    icon: "eye",
    when: oneFile,
    run: () => act.preview(side()),
  },
  { id: "edit", title: "Edit", group: "Files", keys: "F4", icon: "edit", when: oneFile, run: () => act.edit(side()) },
  {
    id: "rename",
    title: "Rename",
    group: "Files",
    keys: "F2",
    when: () => picked().length === 1,
    run: () => act.askRename(side()),
  },
  {
    id: "delete",
    title: "Delete",
    group: "Files",
    keys: "Delete",
    icon: "trash",
    when: some,
    run: () => act.askDelete(side()),
  },
  {
    id: "newFolder",
    title: "New folder",
    group: "Files",
    keys: "F7",
    icon: "newFolder",
    when: here,
    run: () => act.askNew(side(), "folder"),
  },
  {
    id: "newFile",
    title: "New file",
    group: "Files",
    keys: "Shift+F7",
    when: here,
    run: () => act.askNew(side(), "file"),
  },
  {
    id: "mode",
    title: "Permissions",
    group: "Files",
    when: () => some() && !!capsOf(site())?.chmod,
    icon: "lock",
    run: () => openDialog({ type: "mode", ...pickedArg() }),
  },
  {
    id: "share",
    title: "Create share link",
    group: "Files",
    when: () => files() && !!capsOf(site())?.presign,
    icon: "link",
    run: () => openDialog({ type: "share", ...pickedArg() }),
  },
  {
    id: "details",
    title: "Details",
    group: "Files",
    keys: "Alt+Enter",
    when: some,
    run: () => openDialog({ type: "details", ...pickedArg() }),
  },
  {
    id: "copyPath",
    title: "Copy path",
    group: "Files",
    keys: "Ctrl+Shift+C",
    icon: "copy",
    when: here,
    run: () => act.copyPaths(side()),
  },
  {
    id: "reveal",
    title: words.reveal,
    group: "Files",
    when: () => site() === LOCAL && picked().length === 1,
    run: () => {
      const e = picked()[0];
      if (e) attempt(() => ipc.reveal(e.path));
    },
  },
  {
    id: "all",
    title: "Select all",
    group: "Files",
    keys: "Ctrl+A",
    when: here,
    run: () => {
      const f = folderNow(side());
      setUi(f.tab.id, { selected: new Set(f.rows.map((r) => r.path)) });
    },
  },

  {
    id: "up",
    title: "Go up one folder",
    group: "Go",
    keys: "Backspace",
    icon: "up",
    when: here,
    run: () => act.goUp(side()),
  },
  {
    id: "back",
    title: "Go back",
    group: "Go",
    keys: "Alt+Left",
    icon: "back",
    when: () => activeTab(side()).back.length > 0,
    run: () => act.goBack(side()),
  },
  {
    id: "forward",
    title: "Go forward",
    group: "Go",
    keys: "Alt+Right",
    icon: "forward",
    when: () => activeTab(side()).forward.length > 0,
    run: () => act.goForward(side()),
  },
  {
    id: "refresh",
    title: "Refresh",
    group: "Go",
    keys: "Ctrl+R",
    icon: "refresh",
    when: here,
    run: () => act.refresh(side()),
  },
  {
    id: "path",
    title: "Type a path",
    group: "Go",
    keys: "Ctrl+L",
    when: here,
    run: () => window.dispatchEvent(new CustomEvent("type-path", { detail: side() })),
  },
  {
    id: "filter",
    title: "Filter this folder",
    group: "Go",
    keys: "Ctrl+F",
    icon: "filter",
    when: here,
    run: () => setUi(activeTab(side()).id, { filtering: true }),
  },
  {
    id: "switch",
    title: "Switch to the other pane",
    group: "Go",
    keys: "Tab",
    run: () => {
      const to = other(side());
      useStore.setState({ focus: to });
      enterPane(to);
    },
  },
  { id: "nextPart", title: "Next part of the window", group: "Go", keys: "F6", run: () => nextPart(1) },
  { id: "lastPart", title: "Previous part of the window", group: "Go", keys: "Shift+F6", run: () => nextPart(-1) },
  { id: "newTab", title: "New tab", group: "Go", keys: "Ctrl+T", icon: "plus", run: () => openTab(side()) },
  {
    id: "closeTab",
    title: "Close tab",
    group: "Go",
    keys: "Ctrl+W",
    run: () => closeTab(side(), activeTab(side()).id),
  },
  {
    id: "nextTab",
    title: "Next tab",
    group: "Go",
    keys: "Ctrl+Tab",
    run: () =>
      setPane(side(), (p) => ({
        active: (p.tabs[(p.tabs.findIndex((t) => t.id === p.active) + 1) % p.tabs.length] ?? p.tabs[0])?.id ?? p.active,
      })),
  },
  {
    id: "hidden",
    title: "Show or hide hidden files",
    group: "Go",
    // macOS keeps Cmd+H for itself.
    keys: os === "mac" ? "Ctrl+Shift+H" : "Ctrl+H",
    run: () => saveSettings({ showHidden: !get().settings.showHidden }),
  },

  {
    id: "manifest",
    title: "Show or hide all transfers",
    group: "Transfers",
    keys: "Ctrl+J",
    run: () => useStore.setState((s) => ({ manifest: { ...s.manifest, open: !s.manifest.open } })),
  },
  {
    id: "hold",
    title: "Pause all transfers",
    group: "Transfers",
    icon: "pause",
    when: () => !get().tick.held,
    run: () => attempt(() => ipc.queueDo("hold")),
  },
  {
    id: "release",
    title: "Resume transfers",
    group: "Transfers",
    icon: "play",
    when: () => get().tick.held,
    run: () => attempt(() => ipc.queueDo("release")),
  },
  {
    id: "retry",
    title: "Retry failed transfers",
    group: "Transfers",
    icon: "retry",
    when: () => get().tick.counts.failed > 0,
    run: () => attempt(() => ipc.queueDo("retry")),
  },
  {
    id: "clear",
    title: "Clear finished transfers",
    group: "Transfers",
    run: () => attempt(() => ipc.queueDo("clear")),
  },
  {
    id: "sync",
    title: "Compare folders",
    group: "Transfers",
    keys: "Ctrl+D",
    icon: "compare",
    when: () => activeTab("left").site !== null && activeTab("right").site !== null,
    run: () => openDialog({ type: "sync" }),
  },
  {
    id: "routes",
    title: "Routes",
    group: "Transfers",
    keys: "Ctrl+Shift+D",
    icon: "route",
    run: () => openDialog({ type: "routes" }),
  },
  {
    id: "logbook",
    title: "Logbook and undo",
    group: "Transfers",
    keys: "Ctrl+Shift+Z",
    icon: "undo",
    run: () => openDialog({ type: "logbook" }),
  },

  {
    id: "newSite",
    title: "New site",
    group: "Places",
    keys: "Ctrl+N",
    icon: "server",
    run: () => openDialog({ type: "site", site: null }),
  },
  {
    id: "editSite",
    title: "Edit this site",
    group: "Places",
    when: () => !!siteOf(site()) && !siteOf(site())?.sample,
    run: () => openDialog({ type: "site", site: siteOf(site()) ?? null }),
  },
  { id: "import", title: "Import sites", group: "Places", icon: "import", run: () => openDialog({ type: "import" }) },
  { id: "practice", title: "Open the practice site", group: "Places", run: () => act.openPractice(side()) },
  {
    id: "reconnect",
    title: "Connect again",
    group: "Places",
    when: () => !!site(),
    run: () => {
      const s = site();
      if (s)
        attempt(async () => {
          await ipc.disconnect(s);
          await reconnect(s);
        });
    },
  },

  {
    id: "palette",
    title: "Search commands",
    group: "Ferrybox",
    keys: "Ctrl+K",
    icon: "search",
    run: () => openDialog({ type: "palette" }),
  },
  {
    id: "settings",
    title: "Settings",
    group: "Ferrybox",
    keys: "Ctrl+,",
    icon: "settings",
    run: () => openDialog({ type: "settings" }),
  },
  {
    id: "shortcuts",
    title: "Keyboard shortcuts",
    group: "Ferrybox",
    keys: "F1",
    icon: "question",
    run: () => openDialog({ type: "shortcuts" }),
  },
];

export const command = (id: string) => commands.find((c) => c.id === id) as Command;

export function keysOf(e: KeyboardEvent): string {
  if (isDelete(e)) return "Delete";
  const names: Record<string, string> = { " ": "Space", ArrowLeft: "Left", ArrowRight: "Right" };
  const key = names[e.key] ?? (e.key.length === 1 ? e.key.toUpperCase() : e.key);
  return [(isMod(e) || (e.ctrlKey && e.key === "Tab")) && "Ctrl", e.altKey && "Alt", e.shiftKey && "Shift", key]
    .filter(Boolean)
    .join("+");
}

const inField = (t: EventTarget | null) =>
  t instanceof HTMLElement && !!t.closest("input, textarea, select, [contenteditable]");

export function onKey(e: KeyboardEvent) {
  if (e.defaultPrevented || e.isComposing) return;
  const keys = keysOf(e);
  // The web view's own shortcuts would reload the page or open its search.
  if (["F3", "Ctrl+G", "Ctrl+P", "Ctrl+S", "Ctrl+Shift+R", "Ctrl+U", "F7"].includes(keys)) e.preventDefault();
  const dialog = get().dialog;
  if (dialog) {
    // The key can arrive before the focus has moved into the new dialog.
    if (keys === "Escape" && !(e.target instanceof HTMLElement && e.target.closest("[role=dialog]"))) {
      openDialog(null);
      if (dialog.type === "confirm") dialog.cancel?.();
    }
    if (keys === "Ctrl+R" || keys === "F5") e.preventDefault();
    return;
  }
  const c = commands.find((c) => c.keys === keys);
  if (!c) return;
  const plain = !isMod(e) && !e.altKey && !/^F\d/.test(e.key);
  // Right after a dialog closes the focus can be nowhere; that still means the file list.
  const inList = e.target === document.body || (e.target instanceof HTMLElement && !!e.target.closest("[data-grid]"));
  if (plain && (inField(e.target) || !inList)) return;
  if (inField(e.target) && ["Ctrl+A", "Alt+Left", "Alt+Right"].includes(keys)) return;
  e.preventDefault();
  if (!c.when || c.when()) c.run();
}
