// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Waseem Anjum

import { QueryClient, useQuery } from "@tanstack/react-query";
import { useMemo } from "react";
import { arrange } from "./entries";
import { asError, type Entry, ipc, LOCAL, type Site } from "./ipc";
import { activeTab, type Side, setTab, tabUi, useStore } from "./store";
import { words } from "./system";

export const client = new QueryClient({
  defaultOptions: {
    queries: { retry: false, refetchOnWindowFocus: false, staleTime: 5 * 60_000, networkMode: "always" },
  },
});

export const useSites = () => useQuery({ queryKey: ["sites"], queryFn: ipc.sites });
export const useRoutes = () => useQuery({ queryKey: ["routes"], queryFn: ipc.routes, staleTime: 0 });
export const refreshRoutes = () => client.invalidateQueries({ queryKey: ["routes"] });
export const siteOf = (id: number | null): Site | undefined =>
  client.getQueryData<Site[]>(["sites"])?.find((s) => s.id === id);

export function siteName(id: number | null): string {
  if (id === LOCAL) return words.here;
  if (id === null) return "Choose a place";
  return siteOf(id)?.name ?? "Deleted site";
}

export function useConnection(site: number | null) {
  return useQuery({
    queryKey: ["connect", site],
    queryFn: () => ipc.connect(site ?? LOCAL),
    enabled: site !== null,
    staleTime: Number.POSITIVE_INFINITY,
    gcTime: Number.POSITIVE_INFINITY,
  });
}
export const capsOf = (site: number | null) =>
  client.getQueryData<Awaited<ReturnType<typeof ipc.connect>>>(["connect", site])?.caps;

const dirQuery = (site: number, path: string) => ({
  queryKey: ["dir", site, path],
  queryFn: async () => (await ipc.list(site, path)).entries,
});

/** The folder shown in a pane, connected, sorted and filtered. */
export function useFolder(side: Side) {
  const tab = useStore((s) => activeTab(side, s));
  const sort = useStore((s) => s.panes[side].sort);
  const filter = useStore((s) => tabUi(tab.id, s).filter);
  const hidden = useStore((s) => s.settings.showHidden);
  const conn = useConnection(tab.site);
  const path = tab.path || conn.data?.home || "";
  const dir = useQuery({
    ...dirQuery(tab.site ?? LOCAL, path),
    enabled: tab.site !== null && conn.isSuccess && path !== "",
  });
  const rows = useMemo(
    () => (dir.data ? arrange(dir.data, sort, filter, hidden) : []),
    [dir.data, sort, filter, hidden],
  );
  const failed = conn.error ?? dir.error;
  return {
    tab,
    path,
    rows,
    total: dir.data?.length ?? 0,
    caps: conn.data?.caps,
    loading: tab.site !== null && !failed && !dir.data,
    connecting: conn.isPending,
    refreshing: dir.isFetching && !!dir.data,
    error: failed ? asError(failed) : null,
  };
}

/** The same rows, for actions that run outside a component. */
export function folderNow(side: Side) {
  const s = useStore.getState();
  const tab = activeTab(side, s);
  const home = client.getQueryData<{ home: string }>(["connect", tab.site])?.home ?? "";
  const path = tab.path || home;
  const all = client.getQueryData<Entry[]>(["dir", tab.site, path]) ?? [];
  const ui = tabUi(tab.id, s);
  const rows = arrange(all, s.panes[side].sort, ui.filter, s.settings.showHidden);
  return { tab, path, rows, picked: rows.filter((e) => ui.selected.has(e.path)) };
}

/** Before leaving "home" implicitly, write its real path into the tab. */
export function settle(side: Side) {
  const { tab, path } = folderNow(side);
  if (tab.site !== null && !tab.path && path) setTab(side, tab.id, { path });
}

export const refreshDir = (site: number, path: string) => client.invalidateQueries({ queryKey: ["dir", site, path] });
export async function reconnect(site: number) {
  await client.resetQueries({ queryKey: ["connect", site] });
  await client.invalidateQueries({ queryKey: ["dir", site] });
}
export const refreshSites = () => client.invalidateQueries({ queryKey: ["sites"] });
