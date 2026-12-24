// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Waseem Anjum

import { useInfiniteQuery, useQuery, useQueryClient } from "@tanstack/react-query";
import { useVirtualizer } from "@tanstack/react-virtual";
import { useEffect, useRef, useState } from "react";
import { BareCheck, Button, cx, Dialog, IconButton, Notice } from "@/components/ui";
import { FileIcon } from "@/components/ui/icons";
import { siteName, siteOf } from "@/lib/data";
import { bytes, count, when } from "@/lib/format";
import { asError, type Change, ipc, LOCAL, newOp, type Seen, type Trip, type UndoRow } from "@/lib/ipc";
import { base } from "@/lib/paths";
import { attempt, closeDialog, report, toast, useStore } from "@/lib/store";
import { words } from "@/lib/system";
import { broke, pageSays } from "../queue/delivery";
import { AccessProblem, canSolve } from "../sites/AccessProblem";
import { Difference } from "./Difference";

const PAGE = 100;

export function tripTitle(t: Trip): string {
  const n = t.added + t.replaced + t.deleted;
  const what = n === 1 ? base(t.sample) : n ? count(n, "file") : count(t.folders, "folder");
  if (t.note) return t.note;
  const verb = { sync: "Delivered", edit: "Edited", delete: "Deleted", undo: "Undo of", copy: "Copied" }[t.kind];
  return `${verb} ${what}`;
}

export const tally = (t: Trip) =>
  [
    t.replaced && `${t.replaced.toLocaleString()} replaced`,
    t.added && `${t.added.toLocaleString()} added`,
    t.deleted && `${t.deleted.toLocaleString()} deleted`,
    !t.replaced && !t.added && !t.deleted && count(t.folders, "folder"),
  ]
    .filter(Boolean)
    .join(", ");

/** What undoing does to one file, in the words of the person who asks. */
export function effect(r: Pick<Change, "what"> & { standing?: UndoRow["standing"] }): string {
  if (r.standing === "already") return "Already as before";
  if (r.standing === "notKept") return "No old version";
  return {
    add: "Is removed again",
    replace: "Old version comes back",
    delete: "Comes back",
    mkdir: "Is removed if empty",
    rmdir: "Comes back",
  }[r.what];
}

export function LogbookDialog({ trip }: { trip?: string }) {
  const version = useStore((s) => s.jobsVersion);
  const client = useQueryClient();
  const q = useInfiniteQuery({
    queryKey: ["trips"],
    queryFn: ({ pageParam }) => ipc.trips(pageParam, PAGE),
    initialPageParam: 0,
    getNextPageParam: (last, all) => (last.length === PAGE ? all.length * PAGE : undefined),
    staleTime: 0,
  });
  // biome-ignore lint/correctness/useExhaustiveDependencies: a finished transfer adds to the list
  useEffect(() => {
    client.invalidateQueries({ queryKey: ["trips"] });
  }, [version, client]);
  const trips = q.data?.pages.flat() ?? [];
  const [picked, setPicked] = useState(trip);
  const at = trips.find((t) => t.id === picked) ?? trips[0];
  const step = (by: number) => {
    const i = trips.findIndex((t) => t.id === at?.id) + by;
    const to = trips[i];
    if (!to) return;
    setPicked(to.id);
    document.getElementById(`trip-${to.id}`)?.focus();
  };
  return (
    <Dialog title="Logbook" onClose={closeDialog} width={1080} tall>
      {q.error && <Notice tone="buoy">{asError(q.error).message}</Notice>}
      {q.isSuccess && !trips.length && (
        <div className="readable flex max-w-[60ch] flex-col gap-2 py-6">
          <p className="font-semibold">Nothing has been changed yet.</p>
          <p className="text-soft">
            From the first file you copy, sync, edit or delete, Ferrybox writes down what changed. It keeps the old
            version of every replaced or deleted file on {words.thisOne}, so you can put things back.
          </p>
        </div>
      )}
      {at && (
        <div className="grid min-h-0 flex-1 grid-cols-[290px_minmax(0,1fr)] gap-5">
          <div role="listbox" aria-label="Changes by time" className="-ml-2 min-h-0 overflow-auto pr-1">
            {trips.map((t) => (
              <div
                key={t.id}
                id={`trip-${t.id}`}
                role="option"
                aria-selected={t.id === at.id}
                tabIndex={t.id === at.id ? 0 : -1}
                data-first={t.id === at.id || undefined}
                onClick={() => setPicked(t.id)}
                onKeyDown={(e) => {
                  const by = { ArrowDown: 1, ArrowUp: -1 }[e.key];
                  if (!by) return;
                  e.preventDefault();
                  step(by);
                }}
                className={cx(
                  "flex cursor-default flex-col rounded-[6px] px-2.5 py-1.5",
                  t.id === at.id ? "bg-picked" : "hover:bg-hover",
                )}
              >
                <span className="truncate font-semibold">{tripTitle(t)}</span>
                <span className={cx("small truncate", t.id !== at.id && "text-soft")}>
                  {t.route ?? siteName(t.site)}, {when(t.created)}
                  {t.undone && ", undone"}
                  {broke(t) && !t.undone && ", page broke"}
                </span>
              </div>
            ))}
            {q.hasNextPage && (
              <Button className="m-2" busy={q.isFetchingNextPage} onClick={() => q.fetchNextPage()}>
                Show older ones
              </Button>
            )}
          </div>
          <TripView key={at.id} trip={at} />
        </div>
      )}
    </Dialog>
  );
}

/** The value once it has stayed the same for a moment. */
function useSettled<T>(value: T, ms: number): T {
  const [settled, setSettled] = useState(value);
  useEffect(() => {
    const t = setTimeout(() => setSettled(value), ms);
    return () => clearTimeout(t);
  }, [value, ms]);
  return settled;
}

function TripView({ trip }: { trip: Trip }) {
  const gone = trip.site !== LOCAL && !siteOf(trip.site);
  // A trip that is still under way grows. Asking the server waits until it stops.
  const size = trip.added + trip.replaced + trip.deleted + trip.folders;
  const settled = useSettled(size, 800);
  const changes = useQuery({
    queryKey: ["trip", trip.id, trip.undone, size],
    queryFn: () => ipc.tripChanges(trip.id),
    staleTime: 0,
  });
  const check = useQuery({
    queryKey: ["undo", trip.id, settled],
    queryFn: ({ signal }) => {
      const op = newOp();
      signal.addEventListener("abort", () => ipc.cancelOp(op).catch(() => {}));
      return ipc.undoCheck(trip.id, op);
    },
    enabled: !gone,
    staleTime: 0,
    gcTime: 0,
  });
  const [ticked, setTicked] = useState<ReadonlySet<number> | null>(null);
  const [diff, setDiff] = useState<Change | null>(null);
  const [busy, setBusy] = useState(false);

  const rows: (Change & { standing?: UndoRow["standing"] })[] = check.data ?? changes.data ?? [];
  const chosen = ticked ?? new Set(check.data?.filter((r) => r.standing === "ready").map((r) => r.id));
  const changed = check.data?.filter((r) => r.standing === "changed") ?? [];
  const overwritten = changed.filter((r) => chosen.has(r.id)).length;
  const files = rows.filter((r) => chosen.has(r.id) && r.what !== "mkdir" && r.what !== "rmdir").length;
  const can = size === settled && check.data?.some((r) => r.standing === "ready" || r.standing === "changed");
  const site = siteName(trip.site);

  if (diff) {
    return (
      <Difference
        title={diff.path}
        id={`${trip.id}/${diff.id}`}
        oldName="the old version"
        newName={`${site} now`}
        load={() => ipc.tripDifference(trip.id, diff.id)}
        onBack={() => setDiff(null)}
      />
    );
  }
  const undo = async () => {
    setBusy(true);
    try {
      await ipc.undoApply(trip.id, [...chosen]);
      closeDialog();
      toast(files ? `Putting ${count(files, "file")} back on ${site}.` : `Putting things back on ${site}.`);
    } catch (e) {
      report(e);
      // The server moved on, so look again.
      setTicked(null);
      check.refetch();
    } finally {
      setBusy(false);
    }
  };
  const e = check.error && asError(check.error);
  return (
    <section aria-label="What changed" className="flex min-h-0 min-w-0 flex-col gap-3">
      <div>
        <h3 className="heading readable line-clamp-2 break-words" title={tripTitle(trip)}>
          {tripTitle(trip)}
        </h3>
        <p className="text-soft">
          {site}, {when(trip.created)}: {tally(trip)}
        </p>
      </div>
      {trip.stage && <Proof trip={trip} gone={gone} onLooked={check.refetch} />}
      {gone && <Notice tone="flag">This site was deleted, so these changes cannot be undone from here.</Notice>}
      {e && canSolve(e, trip.site) && (
        <AccessProblem key={e.message} site={trip.site} error={e} onSolved={check.refetch} />
      )}
      {e && e.kind !== "cancelled" && !canSolve(e, trip.site) && (
        <Notice tone="buoy">
          <p>
            {e.message} {e.hint}
          </p>
          <Button className="mt-2" onClick={() => check.refetch()}>
            Look again
          </Button>
        </Notice>
      )}
      {trip.notKept > 0 && (
        <Notice tone="flag">
          {count(trip.notKept, "file")} cannot be put back, because no old version was kept. The reason is in the list.
        </Notice>
      )}
      {changed.length > 0 && (
        <Notice tone="flag">
          {count(changed.length, "file")} changed again after this. They are left alone unless you tick them.
        </Notice>
      )}
      <ChangeRows
        rows={rows}
        chosen={chosen}
        ready={!!check.data}
        onDiff={setDiff}
        onTick={(id) => {
          const next = new Set(chosen);
          if (!next.delete(id)) next.add(id);
          setTicked(next);
        }}
      />
      <div className="flex items-center gap-4">
        <p className="small min-w-0 flex-1 text-soft">
          {overwritten > 0 && (
            <span className="text-flag">{count(overwritten, "newer version")} will be replaced and kept in turn. </span>
          )}
          Old versions stay on {words.thisOne} until {when(trip.expires)}.
        </p>
        <Button
          look="solid"
          icon="undo"
          busy={busy || (check.isFetching && !gone)}
          disabled={!chosen.size || !can}
          onClick={undo}
        >
          {check.isFetching
            ? `Looking at ${site}`
            : check.data && !can
              ? "Nothing to undo"
              : files
                ? `Undo ${count(files, "file")}`
                : "Undo"}
        </Button>
      </div>
    </section>
  );
}

/** What shows that a delivery arrived: read back, page checked, on paper if wanted. */
function Proof({ trip, gone, onLooked }: { trip: Trip; gone: boolean; onLooked: () => unknown }) {
  const [seen, setSeen] = useState<Seen[] | null>(null);
  const [looking, setLooking] = useState<{ op: string; n: number } | null>(null);
  const running = useRef<string | null>(null);
  useEffect(
    () => () => {
      if (running.current) ipc.cancelOp(running.current).catch(() => {});
    },
    [],
  );
  const verify = async () => {
    const op = newOp();
    running.current = op;
    setSeen(null);
    setLooking({ op, n: 0 });
    try {
      setSeen(await ipc.tripVerify(trip.id, op, (n) => setLooking({ op, n })));
      onLooked();
    } catch (e) {
      if (asError(e).kind !== "cancelled") report(e);
    } finally {
      running.current = null;
      setLooking(null);
    }
  };
  const receipt = () =>
    attempt(async () => {
      const at = await ipc.tripReceipt(trip.id);
      if (at) toast("Receipt saved. It opens in any browser and prints.");
    });
  const bad = seen?.filter((s) => s.state === "changed" || s.state === "missing") ?? [];
  const same = seen?.filter((s) => s.state === "same").length ?? 0;
  const later = seen?.filter((s) => s.state === "later").length ?? 0;
  return (
    <div className="flex flex-col gap-2 border-line border-y py-2.5">
      <dl className="grid grid-cols-[max-content_minmax(0,1fr)] gap-x-4 gap-y-0.5">
        <dt className="text-soft">Delivered</dt>
        <dd>
          {trip.finished
            ? trip.proven === 0
              ? "No file was sent, only removed"
              : `${count(trip.proven, "file")} read back from the server and equal to yours`
            : trip.stage === "off"
              ? "Called off"
              : "Not finished yet"}
        </dd>
        {trip.web && trip.after && (
          <>
            <dt className="text-soft">Page</dt>
            <dd className={cx("truncate", trip.after.problem && "text-buoy")} title={trip.web}>
              {pageSays(trip.after)} {broke(trip) && "It answered well before. "}
              <span className="text-soft">{trip.web}</span>
            </dd>
          </>
        )}
      </dl>
      {trip.proven > 0 && trip.finished && (
        <div className="flex items-center gap-2">
          {looking ? (
            <Button onClick={() => ipc.cancelOp(looking.op)}>
              Stop, {looking.n} of {trip.proven} read
            </Button>
          ) : (
            <Button icon="retry" disabled={gone} onClick={verify}>
              Is it still as delivered?
            </Button>
          )}
          <Button icon="receipt" onClick={receipt}>
            Save receipt
          </Button>
          <span role="status" className={cx("min-w-0 flex-1", bad.length ? "text-buoy" : "text-kelp")}>
            {seen &&
              !bad.length &&
              `Yes. ${count(same, "file")} unchanged${later ? `, ${later} delivered again since` : ""}.`}
            {bad.length > 0 && (
              <span className="block truncate" title={bad.map((b) => b.path).join("\n")}>
                {bad.length === 1
                  ? `No. ${bad[0]?.path} ${bad[0]?.state === "missing" ? "is missing" : "was changed"}.`
                  : `No. ${bad.length} files were changed or are missing.`}
              </span>
            )}
          </span>
        </div>
      )}
    </div>
  );
}

const columns = "grid grid-cols-[24px_minmax(0,1fr)_70px_190px_28px] items-center gap-2 px-3";

function ChangeRows({
  rows,
  chosen,
  ready,
  onTick,
  onDiff,
}: {
  rows: (Change & { standing?: UndoRow["standing"] })[];
  chosen: ReadonlySet<number>;
  ready: boolean;
  onTick: (id: number) => void;
  onDiff: (c: Change) => void;
}) {
  const box = useRef<HTMLDivElement>(null);
  const v = useVirtualizer({
    count: rows.length,
    getScrollElement: () => box.current,
    estimateSize: () => 30,
    overscan: 10,
  });
  return (
    <div ref={box} className="manifest min-h-0 flex-1 overflow-auto rounded-[6px] border border-line bg-deck">
      <div className={cx(columns, "small sticky top-0 z-10 h-7 border-line border-b bg-deck text-soft")}>
        <span />
        <span>File or folder</span>
        <span className="text-right">Old size</span>
        <span>If you undo this</span>
        <span />
      </div>
      <ul style={{ height: v.getTotalSize() }} className="relative">
        {v.getVirtualItems().map((it) => {
          const r = rows[it.index];
          if (!r) return null;
          const dir = r.what === "mkdir" || r.what === "rmdir";
          const possible = r.standing === "ready" || r.standing === "changed";
          return (
            <li
              key={r.id}
              className={cx(columns, "absolute inset-x-0 hover:bg-hover")}
              style={{ height: 30, transform: `translateY(${it.start}px)` }}
            >
              {ready && possible ? (
                <BareCheck label={`Undo ${r.path}`} checked={chosen.has(r.id)} onChange={() => onTick(r.id)} />
              ) : (
                <span />
              )}
              <span className="flex min-w-0 items-center gap-2" title={r.path}>
                <FileIcon name={r.path} dir={dir} />
                <span className="truncate">{r.path}</span>
              </span>
              <span className="text-right text-soft">
                {r.what === "replace" || r.what === "delete" ? bytes(r.size) : ""}
              </span>
              <span
                className={cx(
                  "truncate",
                  possible || !ready ? "" : "text-soft",
                  r.standing === "changed" && "text-flag",
                )}
                title={r.why ?? undefined}
              >
                {r.standing === "changed" ? "Changed again since" : (r.why ?? effect(r))}
              </span>
              {r.kept && !dir ? (
                <IconButton icon="diff" label={`See what is different in ${base(r.path)}`} onClick={() => onDiff(r)} />
              ) : (
                <span />
              )}
            </li>
          );
        })}
      </ul>
    </div>
  );
}
