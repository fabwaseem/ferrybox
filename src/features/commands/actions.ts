// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Waseem Anjum

import { folderNow, refreshDir, refreshSites, settle, siteOf } from "@/lib/data";
import { isDir } from "@/lib/entries";
import { count } from "@/lib/format";
import { type Entry, ipc, LOCAL, type Source } from "@/lib/ipc";
import { base, isInside, join, localPath, parent } from "@/lib/paths";
import {
  activeTab,
  attempt,
  go,
  leaveSite,
  openDialog,
  other,
  type Side,
  setUi,
  toast,
  useStore,
  visit,
} from "@/lib/store";
import { os, words } from "@/lib/system";

/** The list of drives on Windows is not a folder one can put things in. */
const noFolder = (site: number, path: string) => os === "windows" && site === LOCAL && path === "/";

const get = useStore.getState;
export const focused = () => get().focus;

const what = (es: { name: string }[]) => (es.length === 1 ? `“${es[0]?.name}”` : count(es.length, "item"));

/** The transfer strip shows at once what happens, so this needs no message. */
export async function copyTo(from: number, sources: Source[], to: number, dir: string) {
  await attempt(() => ipc.transfer(from, to, sources, dir));
}

/** Send the selection to the folder the other pane shows. */
export function copyAcross(side: Side, entries = folderNow(side).picked) {
  const here = folderNow(side);
  const there = folderNow(other(side));
  if (!entries.length || here.tab.site === null) return;
  if (there.tab.site === null || !there.path) {
    toast("Open a folder in the other pane first.");
    return;
  }
  copyTo(here.tab.site, entries, there.tab.site, there.path);
}

export async function moveInto(side: Side, entries: Entry[], dir: string) {
  const { tab } = folderNow(side);
  const site = tab.site;
  if (site === null) return;
  const moves = entries
    .filter((e) => parent(e.path) !== dir && !isInside(e.path, dir))
    .map((e) => [e.path, join(dir, e.name)] as const);
  if (!moves.length) return;
  const done: (readonly [string, string])[] = [];
  const refresh = () => {
    for (const p of new Set([dir, ...moves.map(([f]) => parent(f))])) refreshDir(site, p);
  };
  await attempt(async () => {
    for (const m of moves) {
      await ipc.rename(site, m[0], m[1]);
      done.push(m);
    }
  });
  refresh();
  if (done.length) {
    toast(`Moved ${count(done.length, "item")} to ${base(dir) || "the top folder"}.`, {
      action: {
        label: "Undo",
        run: () =>
          attempt(async () => {
            for (const [f, t] of done) await ipc.rename(site, t, f);
          }).then(refresh),
      },
    });
  }
}

export function openEntry(side: Side, e: Entry) {
  settle(side);
  if (isDir(e)) go(side, e.path);
  else openDialog({ type: "preview", side, path: e.path });
}

export function goUp(side: Side) {
  settle(side);
  const t = activeTab(side);
  if (t.site !== null && t.path && t.path !== "/") go(side, parent(t.path), "push", t.path);
}
export function goBack(side: Side) {
  const p = activeTab(side).back.at(-1);
  if (p) go(side, p, "back");
}
export function goForward(side: Side) {
  settle(side);
  const p = activeTab(side).forward.at(-1);
  if (p) go(side, p, "forward");
}

export function refresh(side: Side) {
  const { tab, path } = folderNow(side);
  if (tab.site !== null) refreshDir(tab.site, path);
}

export function askNew(side: Side, kind: "folder" | "file") {
  const { tab, path } = folderNow(side);
  const site = tab.site;
  if (site === null || !path) return;
  if (noFolder(site, path)) {
    toast("Open a drive first.");
    return;
  }
  openDialog({
    type: "name",
    title: kind === "folder" ? "New folder" : "New file",
    label: "Name",
    value: "",
    action: kind === "folder" ? "Create folder" : "Create file",
    run: async (name) => {
      const p = await (kind === "folder" ? ipc.makeDir : ipc.makeFile)(site, path, name);
      await refreshDir(site, path);
      setUi(tab.id, { selected: new Set([p]), cursor: p, anchor: p });
    },
  });
}

export function askRename(side: Side) {
  const { tab, path, picked } = folderNow(side);
  const e = picked[0];
  const site = tab.site;
  if (!e || picked.length !== 1 || site === null) return;
  if (noFolder(site, path)) {
    toast("Drives are renamed in Windows.");
    return;
  }
  openDialog({
    type: "name",
    title: `Rename ${e.name}`,
    label: "New name",
    value: e.name,
    action: "Rename",
    run: async (name) => {
      if (name === e.name) return;
      const to = join(path, name);
      await ipc.rename(site, e.path, to);
      await refreshDir(site, path);
      setUi(tab.id, { selected: new Set([to]), cursor: to, anchor: to });
      toast(`Renamed to “${name}”.`, {
        action: {
          label: "Undo",
          run: () => attempt(() => ipc.rename(site, to, e.path)).then(() => refreshDir(site, path)),
        },
      });
    },
  });
}

export function askDelete(side: Side) {
  const { tab, path, picked } = folderNow(side);
  if (!picked.length || tab.site === null || noFolder(tab.site, path)) return;
  // On this computer the trash is the safety net; a server has none.
  if (tab.site === LOCAL && !get().settings.confirmDelete) removeLocal(side, picked);
  else openDialog({ type: "delete", side, entries: picked });
}
export async function removeLocal(side: Side, entries: Entry[]) {
  const { path } = folderNow(side);
  const ok = await attempt(() =>
    ipc.delete(
      LOCAL,
      entries.map((e) => e.path),
      false,
      "local",
    ),
  );
  refreshDir(LOCAL, path);
  if (ok) toast(`Moved ${what(entries)} to ${words.toTrash}.`);
}

export async function edit(side: Side, e = folderNow(side).picked[0]) {
  const { tab } = folderNow(side);
  const site = tab.site;
  if (!e || isDir(e) || site === null) return;
  await attempt(async () => {
    if (site === LOCAL) await ipc.openLocal(e.path);
    else {
      await ipc.editOpen(site, e.path);
      toast(`Editing “${e.name}”.`, { hint: "Ferrybox uploads it each time you save." });
    }
  });
}

export function preview(side: Side) {
  const e = folderNow(side).picked[0];
  if (e && !isDir(e)) openDialog({ type: "preview", side, path: e.path });
}

export async function copyPaths(side: Side) {
  const { tab, picked, path } = folderNow(side);
  const list = (picked.length ? picked.map((e) => e.path) : [path]).map((p) => (tab.site === LOCAL ? localPath(p) : p));
  await navigator.clipboard.writeText(list.join("\n"));
  toast(list.length === 1 ? "Path copied." : `${list.length} paths copied.`);
}

export async function openPractice(side: Side = "right") {
  await attempt(async () => {
    const site = await ipc.addSample();
    await refreshSites();
    visit(side, site.id);
  });
}

export function askDeleteSite(id: number) {
  const s = siteOf(id);
  if (!s) return;
  openDialog({
    type: "confirm",
    title: `Delete the site ${s.name}?`,
    text: s.sample
      ? "The practice files stay in Ferrybox's data folder."
      : "Its saved password and waiting transfers go too. Files on the server are not touched.",
    action: "Delete site",
    danger: true,
    run: async () => {
      await ipc.deleteSite(id);
      leaveSite(id);
      await refreshSites();
    },
  });
}

/** Files dropped from another program. */
export function dropFiles(side: Side, dir: string | null, paths: string[]) {
  const { tab, path } = folderNow(side);
  const target = dir ?? path;
  if (tab.site === null || !target) {
    toast("Open a folder in this pane first.");
    return;
  }
  const sources = paths.map((p) => p.replaceAll("\\", "/")).filter((p) => tab.site !== LOCAL || parent(p) !== target);
  if (sources.length) {
    copyTo(
      LOCAL,
      sources.map((p) => ({ path: p })),
      tab.site,
      target,
    );
  }
}
