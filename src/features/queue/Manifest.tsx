// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Waseem Anjum

import { keepPreviousData, useQueries } from "@tanstack/react-query";
import { useVirtualizer } from "@tanstack/react-virtual";
import { useEffect, useRef, useState } from "react";
import { Button, cx, Segments } from "@/components/ui";
import { Icon, type IconName } from "@/components/ui/icons";
import { client, siteName } from "@/lib/data";
import { bytes, when } from "@/lib/format";
import { ipc, type Job, type JobState, LOCAL } from "@/lib/ipc";
import { localPath } from "@/lib/paths";
import { attempt, useStore } from "@/lib/store";
import { isDelete, isMod } from "@/lib/system";

const PAGE = 200;
const ROW = 28;

const states: Record<JobState, [string, IconName, string]> = {
  running: ["On its way", "both", "text-ink"],
  queued: ["Waiting", "more", "text-soft"],
  paused: ["Paused", "pause", "text-flag"],
  conflict: ["Needs an answer", "question", "text-flag"],
  failed: ["Failed", "warning", "text-buoy"],
  ready: ["Ready to go live", "check", "text-ink"],
  done: ["Arrived", "check", "text-kelp"],
  skipped: ["Skipped", "forward", "text-soft"],
  cancelled: ["Cancelled", "close", "text-soft"],
};

const place = (site: number, p: string) => (site === LOCAL ? localPath(p) : `${siteName(site)} ${p}`);

export function Manifest() {
  const { filter, height } = useStore((s) => s.manifest);
  const c = useStore((s) => s.tick.counts);
  const active = useStore((s) => s.tick.active);
  const version = useStore((s) => s.jobsVersion);
  const [picked, setPicked] = useState<ReadonlySet<number>>(new Set());
  const [anchor, setAnchor] = useState(0);
  const box = useRef<HTMLDivElement>(null);

  const total = {
    active: c.queued + c.running + c.paused + c.conflict + c.ready,
    problems: c.failed + c.conflict,
    finished: c.done + c.skipped + c.cancelled,
  }[filter];
  const v = useVirtualizer({
    count: total,
    getScrollElement: () => box.current,
    estimateSize: () => ROW,
    overscan: 10,
  });
  const items = v.getVirtualItems();
  const first = Math.floor((items[0]?.index ?? 0) / PAGE);
  const last = Math.floor((items.at(-1)?.index ?? 0) / PAGE);
  const numbers = Array.from({ length: last - first + 1 }, (_, i) => first + i);
  const pages = useQueries({
    queries: numbers.map((n) => ({
      queryKey: ["jobs", filter, n],
      queryFn: () => ipc.queuePage(filter, n * PAGE, PAGE),
      placeholderData: keepPreviousData,
    })),
  });
  // biome-ignore lint/correctness/useExhaustiveDependencies: `version` is the signal that rows changed
  useEffect(() => {
    client.invalidateQueries({ queryKey: ["jobs"] });
  }, [version]);
  // biome-ignore lint/correctness/useExhaustiveDependencies: a different list has different rows
  useEffect(() => setPicked(new Set()), [filter]);

  const at = (i: number): Job | undefined => pages[Math.floor(i / PAGE) - first]?.data?.[i % PAGE];
  const ids = [...picked];
  const act = (action: Parameters<typeof ipc.queueDo>[0], which = ids) => attempt(() => ipc.queueDo(action, which));
  const live = new Map(active.map((a) => [a.id, a]));

  return (
    <section aria-label="All transfers" className="flex shrink-0 flex-col bg-deck" style={{ height }}>
      <Grip />
      <div className="flex flex-wrap items-center gap-2 border-line border-b px-3 pb-1.5">
        <Segments
          label="Which transfers"
          value={filter}
          onValue={(f) => useStore.setState((s) => ({ manifest: { ...s.manifest, filter: f } }))}
          options={[
            { value: "active", label: `Under way ${c.queued + c.running + c.paused + c.conflict || ""}` },
            { value: "problems", label: `Problems ${c.failed + c.conflict || ""}` },
            { value: "finished", label: `Finished ${c.done + c.skipped + c.cancelled || ""}` },
          ]}
        />
        <span className="flex-1" />
        {filter !== "finished" && (
          <>
            {filter === "active" && (
              <>
                <Button look="quiet" icon="pause" disabled={!ids.length} onClick={() => act("pause")}>
                  Pause
                </Button>
                <Button look="quiet" icon="play" disabled={!ids.length} onClick={() => act("resume")}>
                  Resume
                </Button>
                <Button look="quiet" icon="up" disabled={!ids.length} onClick={() => act("top")}>
                  Send first
                </Button>
              </>
            )}
            {filter === "problems" && (
              <Button look="quiet" icon="retry" disabled={!c.failed} onClick={() => act("retry")}>
                {ids.length ? "Retry" : "Retry all"}
              </Button>
            )}
            <Button
              look="quiet"
              icon="close"
              disabled={!ids.length}
              onClick={() => act("cancel").then(() => setPicked(new Set()))}
            >
              {filter === "problems" ? "Remove" : "Cancel"}
            </Button>
          </>
        )}
        {filter === "finished" && (
          <Button look="quiet" icon="trash" disabled={!total} onClick={() => act("clear")}>
            Clear list
          </Button>
        )}
      </div>
      <div
        ref={box}
        role="listbox"
        aria-label="Transfers"
        aria-multiselectable="true"
        tabIndex={0}
        onKeyDown={(e) => {
          if (e.key === "a" && isMod(e)) {
            e.preventDefault();
            setPicked(new Set(pages.flatMap((p) => p.data?.map((j) => j.id) ?? [])));
          } else if (isDelete(e) && ids.length && filter !== "finished") {
            act("cancel").then(() => setPicked(new Set()));
          } else if (e.key === "ArrowDown" || e.key === "ArrowUp") {
            e.preventDefault();
            const to = Math.max(0, Math.min(total - 1, picked.size ? anchor + (e.key === "ArrowDown" ? 1 : -1) : 0));
            const j = at(to);
            if (j) {
              setAnchor(to);
              setPicked(new Set([j.id]));
              v.scrollToIndex(to);
            }
          }
        }}
        className="manifest min-h-0 flex-1 overflow-auto"
      >
        {total === 0 && (
          <p className="p-4 font-sans text-soft">
            {
              {
                active: "No transfers under way.",
                problems: "No problems.",
                finished: "Finished transfers are listed here.",
              }[filter]
            }
          </p>
        )}
        <div style={{ height: v.getTotalSize() }} className="relative">
          {items.map((i) => {
            const j = at(i.index);
            if (!j) return null;
            const now = live.get(j.id);
            const [text, icon, color] = states[now ? "running" : j.state];
            const size = now?.size || j.size;
            const done = now?.done ?? j.done;
            const on = picked.has(j.id);
            return (
              // biome-ignore lint/a11y/useKeyWithClickEvents: the list handles the keys
              <div
                key={j.id}
                role="option"
                aria-selected={on}
                onClick={(e) => {
                  if (e.shiftKey) {
                    const [a, b] = [Math.min(anchor, i.index), Math.max(anchor, i.index)];
                    const range = [];
                    for (let k = a; k <= b; k++) range.push(at(k)?.id ?? -1);
                    setPicked(new Set(range));
                    return;
                  }
                  setAnchor(i.index);
                  if (isMod(e)) {
                    const next = new Set(picked);
                    if (!next.delete(j.id)) next.add(j.id);
                    setPicked(next);
                  } else setPicked(new Set([j.id]));
                }}
                className={cx("absolute inset-x-0 flex items-center gap-3 px-3", on ? "bg-picked" : "hover:bg-hover")}
                style={{ height: ROW, transform: `translateY(${i.start}px)` }}
              >
                <Icon name={icon} size={14} className={cx("shrink-0", color)} />
                <span className="w-[24%] shrink-0 truncate font-semibold" title={j.name}>
                  {j.kind === "delete" ? `Delete ${j.name}` : j.name}
                </span>
                <span
                  className="min-w-0 flex-1 truncate text-soft"
                  title={j.message ?? `${place(j.srcSite, j.srcPath)}\n${place(j.dstSite, j.dstPath)}`}
                >
                  {j.message ? (
                    <span className={j.state === "failed" ? "text-buoy" : ""}>{j.message}</span>
                  ) : j.kind === "delete" ? (
                    place(j.dstSite, j.dstPath)
                  ) : (
                    <>
                      {place(j.srcSite, j.srcPath)} <Icon name="toRight" size={12} className="inline" />{" "}
                      {place(j.dstSite, j.dstPath)}
                    </>
                  )}
                </span>
                <span className="w-32 shrink-0 text-right text-soft">
                  {j.kind === "file"
                    ? done > 0 && done < size
                      ? `${bytes(done)} of ${bytes(size)}`
                      : bytes(size)
                    : ""}
                </span>
                <span className={cx("w-28 shrink-0 truncate", color)}>
                  {j.finished && filter === "finished" ? `${text} ${when(j.finished)}` : text}
                </span>
              </div>
            );
          })}
        </div>
      </div>
    </section>
  );
}

function Grip() {
  const set = (h: number) =>
    useStore.setState((s) => ({
      manifest: { ...s.manifest, height: Math.round(Math.max(120, Math.min(window.innerHeight * 0.6, h))) },
    }));
  const height = useStore((s) => s.manifest.height);
  return (
    <div
      role="separator"
      aria-label="Height of the transfer list"
      aria-orientation="horizontal"
      aria-valuenow={height}
      aria-valuemin={120}
      aria-valuemax={800}
      tabIndex={0}
      className="h-1.5 shrink-0 cursor-row-resize border-line border-t hover:bg-picked focus-visible:bg-picked"
      onKeyDown={(e) => {
        if (e.key === "ArrowUp") set(height + 16);
        if (e.key === "ArrowDown") set(height - 16);
      }}
      onPointerDown={(e) => {
        e.currentTarget.setPointerCapture(e.pointerId);
        const y0 = e.clientY;
        const el = e.currentTarget;
        const move = (m: PointerEvent) => set(height + y0 - m.clientY);
        el.addEventListener("pointermove", move);
        el.addEventListener("lostpointercapture", () => el.removeEventListener("pointermove", move), { once: true });
      }}
    />
  );
}
