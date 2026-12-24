// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Waseem Anjum

import { ContextMenu } from "@base-ui/react/context-menu";
import { useVirtualizer } from "@tanstack/react-virtual";
import { memo, type ReactNode, useEffect, useRef, useState } from "react";
import { Button, cx, IconButton, Keys, menuItem, menuLine, menuPopup } from "@/components/ui";
import { FileIcon, Icon } from "@/components/ui/icons";
import { reconnect, siteName, siteOf, useFolder, useSites } from "@/lib/data";
import { isDir, pick, type SortKey } from "@/lib/entries";
import { bytes, count, fullDate, modeText, when } from "@/lib/format";
import { type Entry, LOCAL } from "@/lib/ipc";
import { crumbs, localPath } from "@/lib/paths";
import { closeTab, go, openTab, type Side, setPane, setUi, tabUi, useStore } from "@/lib/store";
import { isDelete, isMod, os, words } from "@/lib/system";
import * as act from "../commands/actions";
import { command } from "../commands/commands";
import { AccessProblem } from "../sites/AccessProblem";
import { Places } from "../sites/Places";
import { startDrag, useDrag } from "./drag";

const ROW = 26;

export function PaneView({ side }: { side: Side }) {
  const focused = useStore((s) => s.focus === side);
  const f = useFolder(side);
  useSites();
  const site = siteOf(f.tab.site);
  const over = useDrag((d) => d.over?.side === side && !d.over.dir);
  return (
    <section
      aria-label={side === "left" ? "Left pane" : "Right pane"}
      data-pane={side}
      onPointerDownCapture={() => useStore.setState({ focus: side })}
      onFocusCapture={() => useStore.setState({ focus: side })}
      className="pane relative flex h-full min-w-0 flex-col bg-deck"
    >
      <Tabs side={side} focused={focused} />
      {site?.tint && site.tint !== "none" && (
        <div
          className={cx("small px-3 py-0.5", site.tint === "stop" ? "bg-buoy-bed text-buoy" : "bg-flag-bed text-flag")}
        >
          {site.tint === "stop" ? "Live site. Changes here are public." : "Take care with this site."}
        </div>
      )}
      {f.tab.site === null ? (
        <Places side={side} />
      ) : (
        <>
          <PathBar side={side} path={f.path} busy={f.refreshing} />
          <FilterBar id={f.tab.id} shown={f.rows.length} />
          {f.error ? (
            <Question focused={focused}>
              <AccessProblem
                site={f.tab.site}
                error={f.error}
                onSolved={() => reconnect(f.tab.site ?? LOCAL)}
                path={f.path}
                side={side}
              />
            </Question>
          ) : f.loading ? (
            <Loading text={f.connecting ? `Connecting to ${siteName(f.tab.site)}` : "Reading folder"} />
          ) : (
            <Files
              side={side}
              rows={f.rows}
              total={f.total}
              id={f.tab.id}
              mode={!!f.caps?.chmod}
              focused={focused}
              path={f.path}
            />
          )}
          <Status rows={f.rows} total={f.total} id={f.tab.id} ready={!f.error && !f.loading} />
        </>
      )}
      {over && <div className="pointer-events-none absolute inset-0 z-10 border-2 border-water" />}
    </section>
  );
}

/** Something to answer before the folder opens. The focus moves here, so keyboard and screen reader users notice it. */
function Question({ focused, children }: { focused: boolean; children: ReactNode }) {
  const box = useRef<HTMLDivElement>(null);
  // biome-ignore lint/correctness/useExhaustiveDependencies: only when the question appears
  useEffect(() => {
    if (focused && (!document.activeElement || document.activeElement === document.body)) box.current?.focus();
  }, []);
  return (
    <div
      ref={box}
      role="group"
      aria-label="Before this folder opens"
      tabIndex={-1}
      data-body
      className="flex-1 overflow-auto p-5"
    >
      {children}
    </div>
  );
}

function Loading({ text }: { text: string }) {
  const [late, setLate] = useState(false);
  useEffect(() => {
    // Quick answers should not flash a message.
    const t = setTimeout(() => setLate(true), 250);
    return () => clearTimeout(t);
  }, []);
  return (
    <div className="flex-1 p-5 text-soft" role="status">
      {late && `${text}…`}
    </div>
  );
}

function Tabs({ side, focused }: { side: Side; focused: boolean }) {
  const pane = useStore((s) => s.panes[side]);
  const move = (by: number) => {
    const i = pane.tabs.findIndex((t) => t.id === pane.active) + by;
    const t = pane.tabs[(i + pane.tabs.length) % pane.tabs.length];
    if (t) {
      setPane(side, () => ({ active: t.id }));
      document.getElementById(`tab-${t.id}`)?.focus();
    }
  };
  return (
    <div className="flex h-8 shrink-0 items-end gap-0.5 bg-quay pl-1.5">
      <div role="tablist" aria-label="Open places" className="flex min-w-0 items-end gap-0.5">
        {pane.tabs.map((t) => {
          const on = t.id === pane.active;
          const local = t.path.split("/").pop();
          const name = t.site === LOCAL && local ? local : siteName(t.site);
          return (
            <div
              key={t.id}
              className={cx(
                "group flex h-7 min-w-0 max-w-52 items-center rounded-t-[6px]",
                on ? "bg-deck" : "text-soft hover:bg-hover",
                on && focused && "shadow-[inset_0_2px_0_var(--water)]",
              )}
            >
              <button
                type="button"
                role="tab"
                id={`tab-${t.id}`}
                aria-selected={on}
                aria-keyshortcuts="Delete"
                tabIndex={on ? 0 : -1}
                title={
                  t.site === null ? undefined : `${siteName(t.site)} ${t.site === LOCAL ? localPath(t.path) : t.path}`
                }
                onClick={() => setPane(side, () => ({ active: t.id }))}
                onAuxClick={(e) => e.button === 1 && closeTab(side, t.id)}
                onKeyDown={(e) => {
                  if (e.key === "ArrowRight") move(1);
                  if (e.key === "ArrowLeft") move(-1);
                  if (isDelete(e)) closeTab(side, t.id);
                }}
                className="manifest flex h-full min-w-0 items-center gap-1.5 rounded-t-[6px] pr-1 pl-2.5"
              >
                <Icon name={t.site === LOCAL ? "pc" : t.site === null ? "plus" : siteIcon(t.site)} size={14} />
                <span className={cx("truncate", on && "font-semibold")}>{name}</span>
              </button>
              {/* For the mouse. The keyboard closes a tab with Delete or Ctrl+W. */}
              <span
                aria-hidden
                data-close
                title={`Close ${name}`}
                onMouseUp={(e) => e.button === 0 && closeTab(side, t.id)}
                className={cx(
                  "mr-1 rounded-[3px] p-0.5 text-soft hover:bg-hover hover:text-ink",
                  !on && "opacity-0 group-hover:opacity-100",
                )}
              >
                <Icon name="close" size={12} />
              </span>
            </div>
          );
        })}
      </div>
      <IconButton icon="plus" label="New tab" keys="Ctrl+T" onClick={() => openTab(side)} className="mb-0.5 size-6" />
    </div>
  );
}

export function siteIcon(id: number) {
  const p = siteOf(id)?.protocol;
  return p === "s3" ? "cloud" : p === "webdav" ? "globe" : "server";
}

function PathBar({ side, path, busy }: { side: Side; path: string; busy: boolean }) {
  const tab = useStore((s) => s.panes[side].tabs.find((t) => t.id === s.panes[side].active));
  const [typing, setTyping] = useState<string | null>(null);
  const local = tab?.site === LOCAL;
  useEffect(() => {
    const on = (e: Event) => (e as CustomEvent<Side>).detail === side && setTyping(local ? localPath(path) : path);
    window.addEventListener("type-path", on);
    return () => window.removeEventListener("type-path", on);
  }, [side, path, local]);
  const list = crumbs(path, local ? words.here : siteName(tab?.site ?? null));
  const shown = list.length > 5 ? [list[0], null, ...list.slice(-3)] : list;
  const jump = (p: string) => {
    if (tab && !tab.path) act.refresh(side);
    go(side, p);
  };
  return (
    <div className="flex h-9 shrink-0 items-center gap-0.5 border-line border-b px-1.5">
      <IconButton
        icon="back"
        label="Go back"
        keys="Alt+Left"
        disabled={!tab?.back.length}
        onClick={() => act.goBack(side)}
      />
      <IconButton
        icon="forward"
        label="Go forward"
        keys="Alt+Right"
        disabled={!tab?.forward.length}
        onClick={() => act.goForward(side)}
      />
      <IconButton
        icon="up"
        label="Go up one folder"
        keys="Backspace"
        disabled={path === "/" || !path}
        onClick={() => act.goUp(side)}
      />
      {typing !== null ? (
        <input
          // biome-ignore lint/a11y/noAutofocus: the user just asked to type here
          autoFocus
          aria-label="Path"
          value={typing}
          spellCheck={false}
          onFocus={(e) => e.target.select()}
          onChange={(e) => setTyping(e.target.value)}
          onBlur={() => setTyping(null)}
          onKeyDown={(e) => {
            if (e.key === "Escape") setTyping(null);
            if (e.key === "Enter") {
              const t = typing
                .trim()
                .replace(/^"|"$/g, "")
                .replaceAll(local ? "\\" : "\0", "/");
              setTyping(null);
              const clean = t.length > 1 ? t.replace(/\/+$/, "") : t;
              if (clean) go(side, local || clean.startsWith("/") ? clean || "/" : `/${clean}`);
            }
          }}
          className="readable mx-1 h-7 min-w-0 flex-1 rounded-[5px] border border-water bg-sheet px-2 outline-none"
        />
      ) : (
        <nav
          aria-label="Folder path"
          onDoubleClick={(e) => e.target === e.currentTarget && setTyping(local ? localPath(path) : path)}
          className="manifest mx-1 flex min-w-0 flex-1 items-center self-stretch overflow-hidden"
        >
          {shown.map((c, i) =>
            c ? (
              <span
                key={c.path}
                className={cx("flex items-center", i === shown.length - 1 ? "max-w-[65%] shrink-0" : "min-w-6")}
              >
                {i > 0 && <span className="px-0.5 text-soft">/</span>}
                <button
                  type="button"
                  data-dir={c.path}
                  aria-current={i === shown.length - 1 ? "location" : undefined}
                  onClick={() => jump(c.path)}
                  className={cx(
                    "truncate rounded-[4px] px-1 hover:bg-hover",
                    i === shown.length - 1 ? "font-semibold" : "text-soft",
                  )}
                >
                  {c.label}
                </button>
              </span>
            ) : (
              <span key="gap" className="px-0.5 text-soft">
                / …
              </span>
            ),
          )}
        </nav>
      )}
      <IconButton
        icon="filter"
        label="Filter this folder"
        keys="Ctrl+F"
        onClick={() => tab && setUi(tab.id, { filtering: !tabUi(tab.id).filtering, filter: "" })}
      />
      <IconButton icon="newFolder" label="New folder" keys="F7" onClick={() => act.askNew(side, "folder")} />
      <IconButton icon="refresh" label="Refresh" keys="Ctrl+R" aria-busy={busy} onClick={() => act.refresh(side)} />
    </div>
  );
}

function FilterBar({ id, shown }: { id: string; shown: number }) {
  const ui = useStore((s) => tabUi(id, s));
  if (!ui.filtering) return null;
  const close = () => setUi(id, { filtering: false, filter: "" });
  return (
    <div className="flex items-center gap-2 border-line border-b px-2 py-1">
      <Icon name="filter" className="text-soft" />
      <input
        // biome-ignore lint/a11y/noAutofocus: opened on request to type in
        autoFocus
        aria-label="Filter this folder"
        placeholder="Part of a name, or *.jpg"
        value={ui.filter}
        spellCheck={false}
        onChange={(e) => setUi(id, { filter: e.target.value })}
        onKeyDown={(e) => {
          if (e.key === "Escape") close();
          if (e.key === "Enter" || e.key === "ArrowDown") {
            e.preventDefault();
            e.currentTarget.closest("[data-pane]")?.querySelector<HTMLElement>("[data-grid]")?.focus();
          }
        }}
        className="h-6 min-w-0 flex-1 bg-transparent outline-none"
      />
      <span className="small text-soft">{count(shown, "match", "matches")}</span>
      <IconButton icon="close" label="Close filter" onClick={close} className="size-6" />
    </div>
  );
}

const heads: { key: SortKey; label: string; className?: string }[] = [
  { key: "name", label: "Name", className: "pl-8" },
  { key: "size", label: "Size", className: "justify-end" },
  { key: "mtime", label: "Changed", className: "col-date" },
  { key: "mode", label: "Access", className: "col-mode" },
];

const Row = memo(function Row({
  e,
  on,
  cursor,
  mode,
  bright,
  top,
  index,
  target,
}: {
  e: Entry;
  on: boolean;
  cursor: boolean;
  mode: boolean;
  bright: boolean;
  top: number;
  index: number;
  target: boolean;
}) {
  const dir = isDir(e);
  return (
    <div
      role="row"
      id={`r-${e.path}`}
      aria-rowindex={index + 2}
      aria-selected={on}
      data-index={index}
      data-dir={dir ? e.path : undefined}
      className={cx(
        "cols absolute inset-x-0 items-center",
        !mode && "no-mode",
        on ? (bright ? "bg-picked" : "bg-picked-dim") : "hover:bg-hover",
        cursor && bright && "outline-1 -outline-offset-1 outline-water",
        target && "outline-2 -outline-offset-2 outline-water",
      )}
      style={{ height: ROW, transform: `translateY(${top}px)` }}
    >
      <span role="gridcell" className="flex min-w-0 items-center gap-2 pr-2 pl-2.5" title={e.name}>
        <FileIcon name={e.name} dir={dir} link={e.kind === "symlink"} />
        <span className="truncate">{e.name}</span>
      </span>
      <span role="gridcell" className="pr-3 text-right text-soft">
        {dir ? "" : bytes(e.size)}
      </span>
      <span role="gridcell" className="col-date truncate text-soft" title={e.mtime ? fullDate(e.mtime) : undefined}>
        {when(e.mtime)}
      </span>
      {mode && (
        <span role="gridcell" className="col-mode truncate text-soft">
          {modeText(e.mode)}
        </span>
      )}
    </div>
  );
});

function Files({
  side,
  rows,
  total,
  id,
  mode,
  focused,
  path,
}: {
  side: Side;
  rows: Entry[];
  total: number;
  id: string;
  mode: boolean;
  focused: boolean;
  path: string;
}) {
  const scroller = useRef<HTMLDivElement>(null);
  const ui = useStore((s) => tabUi(id, s));
  const sort = useStore((s) => s.panes[side].sort);
  const overDir = useDrag((d) => (d.over?.side === side ? d.over.dir : null));
  const typed = useRef({ text: "", at: 0 });
  const v = useVirtualizer({
    count: rows.length,
    getScrollElement: () => scroller.current,
    estimateSize: () => ROW,
    overscan: 12,
  });
  const at = rows.findIndex((r) => r.path === ui.cursor);

  // biome-ignore lint/correctness/useExhaustiveDependencies: only a new folder or cursor should scroll
  useEffect(() => {
    if (at >= 0) v.scrollToIndex(at);
    else if (!ui.cursor) scroller.current?.scrollTo(0, 0);
  }, [path, ui.cursor]);
  // Focus follows the active pane, but never leaves a field the user is typing in.
  // biome-ignore lint/correctness/useExhaustiveDependencies: opening a folder should bring the focus back too
  useEffect(() => {
    const a = document.activeElement;
    if (focused && (!a || a === document.body || a.closest("[data-pane]")) && !a?.matches("input"))
      scroller.current?.focus({ preventScroll: true });
  }, [focused, path]);

  const choose = (to: number, how: "one" | "range" | "toggle" | "move") => setUi(id, pick(rows, ui, to, how));
  const indexOf = (t: EventTarget) =>
    Number((t as HTMLElement).closest<HTMLElement>("[data-index]")?.dataset.index ?? -1);

  const onKeyDown = (e: React.KeyboardEvent) => {
    const page = Math.max(1, Math.floor((scroller.current?.clientHeight ?? 0) / ROW) - 2);
    const steps: Record<string, number> = {
      ArrowDown: at + 1,
      ArrowUp: Math.max(0, at - 1),
      PageDown: at + page,
      PageUp: Math.max(0, at - page),
      Home: 0,
      End: rows.length - 1,
    };
    const to = steps[e.key];
    if (to !== undefined && !e.altKey) {
      e.preventDefault();
      choose(to, e.shiftKey ? "range" : isMod(e) ? "move" : "one");
    } else if (e.key === "Enter" && !e.altKey) {
      const r = rows[at];
      if (r) act.openEntry(side, r);
    } else if (e.key === "Escape") {
      setUi(id, { selected: new Set(), filter: "", filtering: false });
    } else if (e.key === " " && (os === "mac" ? e.altKey : e.ctrlKey)) {
      e.preventDefault();
      choose(at, "toggle");
    } else if (e.key.length === 1 && e.key !== " " && !e.ctrlKey && !e.altKey && !e.metaKey) {
      const now = performance.now();
      const t = typed.current;
      t.text = now - t.at < 800 ? t.text + e.key.toLowerCase() : e.key.toLowerCase();
      t.at = now;
      const from = t.text.length === 1 ? at + 1 : Math.max(0, at);
      for (let i = 0; i < rows.length; i++) {
        const k = (from + i) % rows.length;
        if (rows[k]?.name.toLowerCase().startsWith(t.text)) {
          choose(k, "one");
          break;
        }
      }
    }
  };

  return (
    <ContextMenu.Root>
      <div className={cx("cols small shrink-0 border-line border-b text-soft", !mode && "no-mode")}>
        {heads
          .filter((h) => mode || h.key !== "mode")
          .map((h) => {
            const on = sort.key === h.key;
            return (
              <button
                key={h.key}
                type="button"
                aria-label={`Sort by ${h.label.toLowerCase()}${on ? (sort.down ? ", now descending" : ", now ascending") : ""}`}
                onClick={() =>
                  setPane(side, (p) => ({
                    sort: { key: h.key, down: on ? !p.sort.down : h.key !== "name" && h.key !== "mode" },
                  }))
                }
                className={cx("flex h-6 items-center gap-1 pr-3 hover:text-ink", h.className, on && "text-ink")}
              >
                {h.label}
                {on && <Icon name={sort.down ? "chevronDown" : "chevronUp"} size={12} />}
              </button>
            );
          })}
      </div>
      <ContextMenu.Trigger
        render={
          // biome-ignore lint/a11y/useAriaPropsSupportedByRole: both roles may have a name
          // biome-ignore lint/a11y/noStaticElementInteractions: a grid, or a group while the folder is empty
          <div
            ref={scroller}
            role={rows.length ? "grid" : "group"}
            tabIndex={0}
            data-grid
            aria-label={`Files in ${path}`}
            aria-multiselectable={rows.length ? true : undefined}
            aria-rowcount={rows.length ? rows.length + 1 : undefined}
            aria-activedescendant={at >= 0 ? `r-${ui.cursor}` : undefined}
            onKeyDown={onKeyDown}
            onContextMenuCapture={(e) => {
              const i = indexOf(e.target);
              const r = rows[i];
              if (r && !ui.selected.has(r.path)) choose(i, "one");
              if (!r) setUi(id, { selected: new Set() });
            }}
            onPointerDown={(e) => {
              if (e.button !== 0) return;
              const i = indexOf(e.target);
              const r = rows[i];
              if (!r) {
                // The scrollbar is part of this element too.
                if (e.nativeEvent.offsetX < e.currentTarget.clientWidth) setUi(id, { selected: new Set() });
                return;
              }
              const kept = ui.selected.has(r.path);
              if (e.shiftKey) choose(i, "range");
              else if (isMod(e)) choose(i, "toggle");
              else if (!kept) choose(i, "one");
              else {
                // Dragging several files starts on a chosen one, so wait for the release.
                const x = e.clientX;
                const y = e.clientY;
                window.addEventListener(
                  "pointerup",
                  (u) => Math.hypot(u.clientX - x, u.clientY - y) < 6 && choose(i, "one"),
                  { once: true },
                );
              }
              startDrag(e, side, () => {
                const now = tabUi(id).selected;
                return rows.filter((x) => now.has(x.path));
              });
            }}
            onDoubleClick={(e) => {
              const r = rows[indexOf(e.target)];
              if (r) act.openEntry(side, r);
            }}
            className="manifest relative min-h-0 flex-1 overflow-y-auto overflow-x-hidden outline-none"
          />
        }
      >
        <div style={{ height: v.getTotalSize() }} className="relative">
          {v.getVirtualItems().map((i) => {
            const e = rows[i.index];
            return (
              e && (
                <Row
                  key={e.path}
                  e={e}
                  index={i.index}
                  top={i.start}
                  on={ui.selected.has(e.path)}
                  cursor={e.path === ui.cursor}
                  bright={focused}
                  mode={mode}
                  target={overDir === e.path}
                />
              )
            );
          })}
        </div>
        {rows.length === 0 && <Empty side={side} id={id} total={total} filter={ui.filter} />}
      </ContextMenu.Trigger>
      <FileMenu side={side} />
    </ContextMenu.Root>
  );
}

function Empty({ side, id, total, filter }: { side: Side; id: string; total: number; filter: string }) {
  const text: [string, ReactNode] = filter
    ? [
        `Nothing here matches “${filter}”.`,
        <Button key="b" onClick={() => setUi(id, { filter: "", filtering: false })}>
          Clear filter
        </Button>,
      ]
    : total > 0
      ? [
          `${count(total, "hidden item")} in this folder.`,
          <Button key="b" onClick={() => command("hidden").run()}>
            Show hidden files
          </Button>,
        ]
      : [
          "This folder is empty. Drop files here to copy them in.",
          <Button key="b" icon="newFolder" onClick={() => act.askNew(side, "folder")}>
            New folder
          </Button>,
        ];
  return (
    <div className="flex flex-col items-start gap-3 p-5 font-sans text-soft">
      <p>{text[0]}</p>
      {text[1]}
    </div>
  );
}

const menu = [
  ["preview", "edit", "copy", "copyWith"],
  ["rename", "delete", "mode", "share", "details"],
  ["copyPath", "reveal"],
  ["newFolder", "newFile", "refresh"],
];

function FileMenu({ side }: { side: Side }) {
  return (
    <ContextMenu.Portal>
      <ContextMenu.Positioner className="z-50">
        <ContextMenu.Popup className={menuPopup}>
          <MenuItems side={side} />
        </ContextMenu.Popup>
      </ContextMenu.Positioner>
    </ContextMenu.Portal>
  );
}

function MenuItems({ side }: { side: Side }) {
  // Mounted when the menu opens, so the checks see the current selection.
  useState(() => useStore.setState({ focus: side }));
  const groups = menu.map((g) => g.map(command).filter((c) => !c.when || c.when())).filter((g) => g.length);
  return groups.map((g, i) => (
    <div key={g[0]?.id}>
      {i > 0 && <div className={menuLine} />}
      {g.map((c) => (
        <ContextMenu.Item
          key={c.id}
          onClick={() => setTimeout(c.run)}
          className={cx(menuItem, c.id === "delete" && "text-buoy")}
        >
          <span className="w-4">{c.icon && <Icon name={c.icon} />}</span>
          <span className="flex-1">{c.title}</span>
          {c.keys && <Keys text={c.keys} />}
        </ContextMenu.Item>
      ))}
    </div>
  ));
}

function Status({ rows, total, id, ready }: { rows: Entry[]; total: number; id: string; ready: boolean }) {
  const selected = useStore((s) => tabUi(id, s).selected);
  const picked = rows.filter((r) => selected.has(r.path));
  const hidden = total - rows.length;
  const size = picked.reduce((n, e) => n + (e.size ?? 0), 0);
  return (
    <div className="small flex h-6 shrink-0 items-center gap-3 border-line border-t px-3 text-soft" role="status">
      {ready &&
        (picked.length ? (
          <span className="text-ink">
            {count(picked.length, "item")} selected{size > 0 && `, ${bytes(size)}`}
          </span>
        ) : (
          <span>{count(rows.length, "item")}</span>
        ))}
      {ready && hidden > 0 && <span>{hidden} not shown</span>}
    </div>
  );
}
