// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Waseem Anjum
import { useEffect, useRef, useState } from "react";
import { Button, cx, IconButton } from "@/components/ui";
import { siteName } from "@/lib/data";
import { bytes, count, rate, left as timeLeft } from "@/lib/format";
import { type Active, type Delivering, ipc, LOCAL } from "@/lib/ipc";
import { activeTab, attempt, openDialog, useStore } from "@/lib/store";

import { broke, deliveryLine, underWay } from "./delivery";

const LANES = 4;

/** Which way a file travels across the strip. */
export function heading(
  a: Pick<Active, "srcSite" | "dstSite">,
  left: number | null,
  right: number | null,
): "right" | "left" {
  if (a.srcSite === left && a.dstSite !== left) return "right";
  if (a.srcSite === right && a.dstSite !== right) return "left";
  if (a.dstSite === left && a.srcSite !== left) return "left";
  if (a.dstSite === right && a.srcSite !== right) return "right";
  // Neither end is on screen: uploads go right, downloads go left.
  return a.srcSite === 0 ? "right" : "left";
}

function Crossing({ a, to, moored }: { a: Active; to: "right" | "left"; moored?: boolean }) {
  const share = a.size > 0 ? Math.min(1, a.done / a.size) : 0;
  const at = to === "right" ? share : 1 - share;
  const remove = a.kind === "delete";
  return (
    <li
      className="relative h-6"
      aria-label={`${a.name}, ${moored ? "stopped at " : ""}${Math.floor(share * 100)} percent, to ${siteName(a.dstSite)}`}
    >
      <div
        className={cx("wake absolute inset-x-0 bottom-0.5 h-0.5", to === "left" && "back")}
        style={{ "--at": share } as React.CSSProperties}
      />
      <div
        className={cx(
          "crate small absolute top-0.5 flex h-5 items-center gap-2 rounded-[2px] px-4",
          moored && "moored",
        )}
        style={{ "--at": at } as React.CSSProperties}
        title={`${a.srcPath || a.dstPath}\n${bytes(a.done)} of ${bytes(a.size)}  ${rate(a.rate)}`}
      >
        <span className="min-w-0 flex-1 truncate font-semibold">
          {remove ? "Deleting " : ""}
          {a.name}
        </span>
        {a.kind === "file" && a.size > 0 && <span>{Math.floor(share * 100)}%</span>}
      </div>
    </li>
  );
}

/** The first sentence of the reason, with the name of the server when the line is down. */
function why(message: string, job?: Active): string {
  const first = message.split(/(?<=\.) /)[0] ?? "";
  if (!job || !/connection was lost|could not be reached/.test(first)) return first;
  return `No connection to ${siteName(job.dstSite === LOCAL ? job.srcSite : job.dstSite)}.`;
}

export function Strip() {
  const tick = useStore((s) => s.tick);
  const open = useStore((s) => s.manifest.open);
  const left = useStore((s) => activeTab("left", s).site);
  const right = useStore((s) => activeTab("right", s).site);
  const { active, counts: c, held, blocked, retrying, moored, delivery } = tick;
  const fresh = delivery && (underWay(delivery) || (c.done > 0 && !(delivery as Delivering).undone)) ? delivery : null;
  const loading = delivery?.stage === "loading" ? delivery : null;
  const alarm = fresh?.stage === "done" && broke(fresh);
  const shown = active.slice(0, LANES);

  // Lanes stay for a moment, or the strip would jump between small files.
  const [lanes, setLanes] = useState(2);
  const timer = useRef<ReturnType<typeof setTimeout>>(undefined);
  // The first lane of a stopped strip says why; the crates stay where they stopped.
  const want = Math.max(2, shown.length || moored.length + 1);
  useEffect(() => {
    clearTimeout(timer.current);
    if (want >= lanes) setLanes(want);
    else timer.current = setTimeout(() => setLanes(want), 1500);
    return () => clearTimeout(timer.current);
  }, [want, lanes]);

  const open_ = c.queued + c.running + c.paused;
  const waiting = c.queued + c.paused;
  const needs = blocked[0];
  const idle =
    loading && !held && (loading.trouble > 0 || !open_)
      ? deliveryLine(loading, siteName(loading.site))
      : held && open_ > 0
        ? `${count(open_, "transfer")} waiting. ${bytes(c.bytesLeft)} to go.`
        : c.failed > 0
          ? `${count(c.failed, "transfer")} did not finish.`
          : c.paused > 0
            ? `${count(c.paused, "transfer")} paused.`
            : c.queued > 0
              ? needs
                ? ""
                : retrying
                  ? `${why(retrying.message, moored[0])} Trying again in ${Math.max(1, Math.ceil(retrying.inMs / 1000))} s. Your files are safe.`
                  : `${count(c.queued, "transfer")} about to start.`
              : c.conflict > 0 && !loading
                ? `${count(c.conflict, "transfer")} ${c.conflict === 1 ? "needs" : "need"} your answer.`
                : fresh
                  ? deliveryLine(fresh, siteName(fresh.site))
                  : c.done > 0
                    ? `All ${count(c.done, "transfer")} arrived.`
                    : "Nothing on the water. Drag files across, or select them and press F5.";

  return (
    <section aria-label="Transfers" className="flex shrink-0 items-stretch border-line border-t bg-quay" data-strip>
      <Quay name={siteName(left)} load={loading?.site === left ? loading : null} />
      <div className="channel relative min-w-0 flex-1 px-0 py-2">
        {shown.length > 0 ? (
          <ul className="flex flex-col" style={{ minHeight: lanes * 24 }}>
            {shown.map((a) => (
              <Crossing key={a.id} a={a} to={heading(a, left, right)} />
            ))}
          </ul>
        ) : (
          <div className="flex flex-col justify-center" style={{ minHeight: lanes * 24 }}>
            <div className="flex h-6 items-center px-3" role="status">
              {idle && (
                <span
                  className={cx(
                    "manifest truncate rounded-[3px] px-1",
                    alarm ? "bg-buoy-bed font-semibold text-buoy" : "bg-channel",
                  )}
                  title={idle}
                >
                  {idle}
                </span>
              )}
            </div>
            {moored.length > 0 && (
              <ul className="flex flex-col">
                {moored.map((a) => (
                  <Crossing key={a.id} a={a} to={heading(a, left, right)} moored />
                ))}
              </ul>
            )}
          </div>
        )}
      </div>
      <Quay name={siteName(right)} load={loading?.site === right ? loading : null} />
      <div className="flex min-w-48 items-center justify-end gap-1 border-line border-l px-2">
        {needs && (
          <Button
            look="plain"
            icon="warning"
            className="text-flag"
            onClick={() => openDialog({ type: "access", site: needs.site, error: needs.error })}
          >
            {siteName(needs.site)} needs you
          </Button>
        )}
        {c.conflict > 0 && (
          <Button icon="question" className="text-flag" onClick={() => openDialog({ type: "conflicts" })}>
            {count(c.conflict, "question")}
          </Button>
        )}
        {active.length > 0 && (
          <div className="small min-w-24 px-1 text-right text-soft" role="status">
            <div className="text-ink">{rate(tick.rate) || "Starting"}</div>
            <div className="whitespace-nowrap">
              {[
                timeLeft(c.bytesLeft, tick.rate),
                waiting + active.length > LANES && `${waiting + active.length - LANES} more`,
              ]
                .filter(Boolean)
                .join(", ")}
            </div>
          </div>
        )}
        {c.done > 0 && !open_ && !c.failed && !c.conflict && !needs && !underWay(delivery) && (
          <Button
            icon="undo"
            look={alarm ? "danger" : undefined}
            onClick={() => openDialog({ type: "logbook", trip: fresh?.trip })}
          >
            See or undo
          </Button>
        )}
        {retrying && !held && !active.length && !needs && (
          <Button icon="retry" onClick={() => attempt(() => ipc.queueDo("now"))}>
            Try now
          </Button>
        )}
        {c.failed > 0 && !active.length && !open && (
          <Button icon="retry" onClick={() => attempt(() => ipc.queueDo("retry"))}>
            Retry
          </Button>
        )}
        {open_ > 0 &&
          (held ? (
            <Button look="solid" icon="play" onClick={() => attempt(() => ipc.queueDo("release"))}>
              Resume
            </Button>
          ) : (
            <IconButton icon="pause" label="Pause all transfers" onClick={() => attempt(() => ipc.queueDo("hold"))} />
          ))}
        <IconButton
          icon={open ? "chevronDown" : "chevronUp"}
          label={open ? "Hide all transfers" : "Show all transfers"}
          keys="Ctrl+J"
          aria-expanded={open}
          onClick={() => useStore.setState((s) => ({ manifest: { ...s.manifest, open: !s.manifest.open } }))}
        />
      </div>
    </section>
  );
}

const PILE = 10;

/** Where the crates land. Files of a delivery pile up here until all may go live. */
function Quay({ name, load }: { name: string; load: Delivering | null }) {
  const full = load ? Math.floor((load.aboard / Math.max(1, load.files)) * PILE) : 0;
  return (
    <div className="manifest flex w-28 shrink-0 flex-col justify-center gap-1 border-line bg-deck px-2.5 first:border-r">
      <span className="truncate font-semibold" title={name}>
        {name}
      </span>
      {load && (
        <>
          <span className="flex gap-px" aria-hidden>
            {Array.from({ length: PILE }, (_, i) => (
              <span
                // biome-ignore lint/suspicious/noArrayIndexKey: places in a pile
                key={i}
                className={cx("h-2 flex-1 rounded-[1px]", i < full ? "bg-signal" : "bg-line")}
              />
            ))}
          </span>
          <span className="small truncate text-soft">
            {load.aboard} of {load.files} ready
          </span>
        </>
      )}
    </div>
  );
}
