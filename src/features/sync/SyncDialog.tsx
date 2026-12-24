// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Waseem Anjum
import { useVirtualizer } from "@tanstack/react-virtual";
import { useEffect, useMemo, useRef, useState } from "react";
import { Button, Check, Choice, cx, Dialog, IconButton, Notice, Segments, TextField } from "@/components/ui";
import { FileIcon, Icon, type IconName } from "@/components/ui/icons";
import { folderNow, refreshRoutes, siteName, siteOf } from "@/lib/data";
import { bytes, count, when } from "@/lib/format";
import {
  type AppError,
  asError,
  type Entry,
  ipc,
  LOCAL,
  newOp,
  type Plan,
  type Route,
  type SyncAction,
  type SyncOptions,
  type SyncRow,
} from "@/lib/ipc";
import { localPath } from "@/lib/paths";
import { closeDialog, report, toast } from "@/lib/store";
import { Difference } from "../log/Difference";
import { AccessProblem, canSolve } from "../sites/AccessProblem";
import { Findings } from "./Findings";

const look: Record<SyncAction, [IconName, string, string]> = {
  copyRight: ["toRight", "Copy to the right", "text-water"],
  copyLeft: ["toLeft", "Copy to the left", "text-water"],
  deleteRight: ["trash", "Delete on the right", "text-buoy"],
  deleteLeft: ["trash", "Delete on the left", "text-buoy"],
  conflict: ["question", "Needs your choice", "text-flag"],
  none: ["minimize", "Leave alone", "text-soft"],
};

export type Kind = "all" | "copy" | "delete" | "conflict" | "none";
export const kindOf = (a: SyncAction): Kind =>
  a === "copyLeft" || a === "copyRight" ? "copy" : a === "deleteLeft" || a === "deleteRight" ? "delete" : a;

export function totals(rows: SyncRow[], actions: ReadonlyMap<number, SyncAction>) {
  const n = { copy: 0, delete: 0, conflict: 0, none: 0, bytes: 0, replaced: 0 };
  rows.forEach((r, i) => {
    const a = actions.get(i) ?? r.action;
    n[kindOf(a) as "copy"]++;
    if (a === "copyRight") n.bytes += r.left?.size ?? 0;
    if (a === "copyLeft") n.bytes += r.right?.size ?? 0;
    if (kindOf(a) === "copy" && r.left && r.right && !r.dir) n.replaced++;
  });
  return n;
}

export function SyncDialog({ route: given }: { route?: Route }) {
  const [route, setRoute] = useState(given);
  const [naming, setNaming] = useState<string | null>(null);
  const [diff, setDiff] = useState<{ r: SyncRow; act: SyncAction } | null>(null);
  const [left] = useState(() => folderNow("left"));
  const [right] = useState(() => folderNow("right"));
  const [options, setOptions] = useState<SyncOptions>(
    given?.options ?? { direction: "toRight", compare: "time", delete: false, exclude: [] },
  );
  const [exclude, setExclude] = useState(given ? given.options.exclude.join(", ") : "node_modules, .git");
  const [plan, setPlan] = useState<Plan | null>(null);
  const [actions, setActions] = useState<ReadonlyMap<number, SyncAction>>(new Map());
  const [show, setShow] = useState<Kind>("all");
  const [seen, setSeen] = useState(0);
  const [op, setOp] = useState<string | null>(null);
  const [error, setError] = useState<AppError | null>(null);
  const [sure, setSure] = useState(false);
  const [saved, setSaved] = useState(false);
  const [note, setNote] = useState("");
  const [web, setWeb] = useState(given?.web ?? "");
  // Known rules stay out of the way.
  const [ruling, setRuling] = useState(!given);
  const [sending, setSending] = useState(false);
  const running = useRef<string | null>(null);
  useEffect(
    () => () => {
      if (running.current) ipc.cancelOp(running.current).catch(() => {});
    },
    [],
  );

  const a = given ? { site: given.leftSite, path: given.left } : { site: left.tab.site ?? LOCAL, path: left.path };
  const b = given ? { site: given.rightSite, path: given.right } : { site: right.tab.site ?? LOCAL, path: right.path };
  const rules = (): SyncOptions => ({
    ...options,
    exclude: exclude
      .split(",")
      .map((s) => s.trim())
      .filter(Boolean),
  });
  const far = b.site === LOCAL ? a.site : b.site;
  const place = (x: typeof a) => `${siteName(x.site)}: ${x.site === LOCAL ? localPath(x.path) : x.path}`;

  const compare = async () => {
    const id = newOp();
    running.current = id;
    setOp(id);
    setError(null);
    setPlan(null);
    setSeen(0);
    setActions(new Map());
    setSure(false);
    setShow("all");
    try {
      let found: Plan;
      if (route) {
        // The rules belong to the route.
        if (JSON.stringify(rules()) !== JSON.stringify(route.options)) {
          setRoute(await ipc.routeChange(route.id, route.name, rules()));
          refreshRoutes();
        }
        found = await ipc.routeCompare(route.id, id, setSeen);
      } else found = await ipc.compare(a, b, rules(), id, setSeen);
      if (running.current === id) {
        setPlan(found);
        // The list needs the room now.
        if (found.rows.length) setRuling(false);
      }
    } catch (e) {
      const x = asError(e);
      if (x.kind !== "cancelled" && running.current === id) setError(x);
    } finally {
      if (running.current === id) {
        running.current = null;
        setOp(null);
      }
    }
  };
  // A saved route has nothing left to ask before it looks.
  // biome-ignore lint/correctness/useExhaustiveDependencies: once, when it opens
  useEffect(() => {
    if (given) compare();
  }, []);

  const saveRoute = async () => {
    if (!naming?.trim()) return;
    try {
      const r = await ipc.routeAdd(
        { name: naming, leftSite: a.site, left: a.path, rightSite: b.site, right: b.path, options: rules() },
        plan?.id ?? null,
      );
      setRoute(r);
      setNaming(null);
      refreshRoutes();
      setSaved(true);
    } catch (e) {
      report(e);
    }
  };
  const change = (o: Partial<SyncOptions>) => {
    setOptions((x) => ({ ...x, ...o }));
    // A preview made with other rules must not be applied.
    setPlan(null);
  };

  const n = useMemo(() => totals(plan?.rows ?? [], actions), [plan, actions]);
  const shown = useMemo(
    () =>
      (plan?.rows ?? [])
        .map((r, i) => ({ r, i, act: actions.get(i) ?? r.action }))
        .filter((x) => show === "all" || kindOf(x.act) === show),
    [plan, actions, show],
  );
  const work = n.copy + n.delete;
  const tint = [siteOf(a.site), siteOf(b.site)].find((s) => s?.tint === "stop");

  // Something goes to a server, so it goes live together.
  const target = [b, a].find(
    (x, i) =>
      x.site !== LOCAL &&
      (plan?.rows ?? []).some((r, at) => {
        const act = actions.get(at) ?? r.action;
        return act === (i ? "copyLeft" : "copyRight") || act === (i ? "deleteLeft" : "deleteRight");
      }),
  );
  const delivers = !!target;
  const oneByOne = target && siteOf(target.site)?.protocol === "s3";

  const apply = async () => {
    if (!plan) return;
    setSending(true);
    setError(null);
    try {
      await ipc.syncApply(plan.id, [...actions], delivers ? { note, web } : { note: "", web: "" });
      if (route) refreshRoutes();
      closeDialog();
      if (!delivers) toast(`${count(work, "change")} added to the transfers.`);
    } catch (e) {
      setError(asError(e));
    } finally {
      setSending(false);
    }
  };

  const others = (plan?.rows ?? []).filter((r) => r.stranger).length;
  const setAll = (act: SyncAction) => {
    const next = new Map(actions);
    for (const x of shown) if (x.r.allowed.includes(act)) next.set(x.i, act);
    setActions(next);
    setSure(false);
  };
  const leave = (path: string) => {
    const i = plan?.rows.findIndex((r) => r.path === path) ?? -1;
    if (i >= 0) setActions(new Map(actions).set(i, "none"));
  };
  if (diff) {
    const { r, act } = diff;
    const l = { name: siteName(a.site), site: a.site, path: r.left?.path ?? "" };
    const right = { name: siteName(b.site), site: b.site, path: r.right?.path ?? "" };
    const [old, now] = act === "copyLeft" ? [l, right] : [right, l];
    return (
      <Dialog title={route ? route.name : "Compare folders"} onClose={closeDialog} width={1080} tall>
        <Difference
          title={r.path}
          id={`${old.site}${old.path}|${now.site}${now.path}`}
          oldName={old.name}
          newName={now.name}
          load={() => ipc.difference(old, now)}
          onBack={() => setDiff(null)}
        />
      </Dialog>
    );
  }

  const newer = (plan?.rows ?? []).filter((r, i) => agesBack(r, actions.get(i) ?? r.action)).length;

  return (
    <Dialog
      title={route ? route.name : "Compare folders"}
      onClose={closeDialog}
      width={1080}
      tall
      footer={
        <>
          <span className="small mr-auto text-soft" role="status">
            {plan &&
              [
                n.copy > 0 &&
                  `${count(n.copy, "item")} to copy, ${bytes(n.bytes)}${n.replaced ? `, ${n.replaced} replaced` : ""}`,
                n.delete > 0 && `${count(n.delete, "item")} to delete`,
                n.conflict > 0 &&
                  `${n.conflict} ${n.conflict === 1 ? "needs" : "need"} your choice and will be left alone`,
              ]
                .filter(Boolean)
                .join(". ")}
            {newer > 0 && (
              <span className="text-flag">. {count(newer, "newer file")} would be replaced by an older one.</span>
            )}
          </span>
          {saved && (
            <span className="flex items-center gap-1.5 text-kelp" role="status">
              <Icon name="check" size={14} />
              Saved under Routes
            </span>
          )}
          {plan &&
            !route &&
            (naming === null ? (
              <Button
                icon="route"
                onClick={() => setNaming(siteOf(b.site)?.name ?? siteOf(a.site)?.name ?? "My route")}
              >
                Save as route
              </Button>
            ) : (
              <form
                className="flex items-center gap-2"
                onSubmit={(e) => {
                  e.preventDefault();
                  saveRoute();
                }}
              >
                <input
                  aria-label="Name of the route"
                  autoFocus
                  value={naming}
                  onChange={(e) => setNaming(e.target.value)}
                  onFocus={(e) => e.target.select()}
                  className="h-7 w-44 rounded-[5px] border border-edge bg-sheet px-2"
                />
                <Button type="submit" disabled={!naming.trim()}>
                  Save route
                </Button>
              </form>
            ))}
          {n.delete > 0 && (
            <Check checked={sure} onChange={setSure}>
              Yes, delete {count(n.delete, "item")}
            </Check>
          )}
          <Button
            look={n.delete ? "danger" : "solid"}
            busy={sending}
            disabled={!work || (n.delete > 0 && !sure)}
            onClick={apply}
          >
            {!work ? "Nothing to do" : target ? `Deliver ${count(work, "change")}` : `Apply ${count(work, "change")}`}
          </Button>
        </>
      }
    >
      {ruling ? (
        <div className="grid grid-cols-[1fr_auto_1fr] items-center gap-3">
          <Shore title={place(a)} />
          <Segments
            label="Direction"
            value={options.direction}
            onValue={(direction) => change({ direction, delete: direction === "both" ? false : options.delete })}
            options={[
              { value: "toLeft", label: "To the left" },
              { value: "both", label: "Both ways" },
              { value: "toRight", label: "To the right" },
            ]}
          />
          <Shore title={place(b)} />
        </div>
      ) : (
        <div className="flex items-center gap-3">
          <div className="min-w-0 flex-1">
            <p className="manifest flex min-w-0 items-center gap-2">
              <End title={place(a)} />
              <Icon name={options.direction} className="shrink-0 text-water" />
              <End title={place(b)} />
            </p>
            <p className="small truncate text-soft" title={inWords(options, exclude)}>
              {inWords(options, exclude)}
            </p>
          </div>
          <Button onClick={() => setRuling(true)}>Change the rules</Button>
          {op ? (
            <Button onClick={() => ipc.cancelOp(op)}>Stop</Button>
          ) : (
            <Button icon="compare" onClick={compare}>
              Compare again
            </Button>
          )}
        </div>
      )}
      <div className={cx("flex flex-wrap items-end gap-4", !ruling && "hidden")}>
        <Choice
          label="Files differ when"
          className="w-60"
          value={options.compare}
          onValue={(v) => change({ compare: v })}
          options={[
            { value: "time", label: "Size or date differ" },
            { value: "size", label: "Size differs", hint: "When dates are not kept." },
            { value: "content", label: "Content differs", hint: "Reads every file. Slow, and sure." },
          ]}
        />
        <TextField
          label="Leave out"
          className="w-64"
          value={exclude}
          onValue={(v) => {
            setExclude(v);
            setPlan(null);
          }}
        />
        <div className="pb-1.5">
          <Check
            checked={options.delete}
            disabled={options.direction === "both"}
            onChange={(v) => change({ delete: v })}
          >
            Delete what the {options.direction === "toLeft" ? "right" : "left"} side no longer has
          </Check>
        </div>
        <span className="flex-1" />
        {op ? (
          <Button className="h-8" onClick={() => ipc.cancelOp(op)}>
            Stop
          </Button>
        ) : (
          <Button className="h-8" look={plan ? "plain" : "solid"} icon="compare" onClick={compare}>
            {plan ? "Compare again" : "Compare"}
          </Button>
        )}
      </div>
      {others > 0 && (
        <Notice tone="flag">
          {count(others, "file")} changed on the other side since this route last ran, and not by you. Nothing happens
          to {others === 1 ? "it" : "them"} unless you choose.
        </Notice>
      )}
      {tint && <Notice tone="flag">{tint.name} is marked as a live site.</Notice>}
      {error && canSolve(error, far) && (
        <AccessProblem key={error.message} site={far} error={error} onSolved={compare} />
      )}
      {error && !canSolve(error, far) && (
        <Notice tone="buoy">
          {error.message} {error.hint}
        </Notice>
      )}
      {op && <p role="status">{count(seen, "item")} looked at…</p>}
      {!plan && !op && !error && (
        <p className="text-soft">Nothing changes until you have seen the list and applied it.</p>
      )}
      {plan && plan.rows.length === 0 && <p>The two folders match. {count(plan.same, "file")} compared.</p>}
      {plan && plan.rows.length > 0 && (
        <>
          <div className="flex items-center justify-between">
            <Segments<Kind>
              label="Show"
              value={show}
              onValue={setShow}
              options={[
                { value: "all", label: `All ${plan.rows.length}` },
                { value: "copy", label: `Copy ${n.copy}` },
                { value: "delete", label: `Delete ${n.delete}` },
                { value: "conflict", label: `Undecided ${n.conflict}` },
                { value: "none", label: `Left alone ${n.none}` },
              ]}
            />
            {show === "conflict" && n.conflict > 0 ? (
              <span className="flex items-center gap-2">
                For all of these, use
                <Button onClick={() => setAll("copyRight")}>{siteName(a.site)}</Button>
                <Button onClick={() => setAll("copyLeft")}>{siteName(b.site)}</Button>
              </span>
            ) : (
              <span className="small text-soft">
                {count(plan.same, "file")} already {plan.same === 1 ? "matches" : "match"}
              </span>
            )}
          </div>
          {target && <Findings plan={plan} actions={actions} onLeave={leave} />}
          <Rows
            shown={shown}
            sides={[place(a).split(": ")[0] ?? "", place(b).split(": ")[0] ?? ""]}
            onDiff={(r, act) => setDiff({ r, act })}
            onAct={(i, act) => {
              const next = new Map(actions);
              if (plan.rows[i]?.action === act) next.delete(i);
              else next.set(i, act);
              setActions(next);
              setSure(false);
            }}
          />
        </>
      )}
      {plan && target && (
        <div className="flex items-end gap-4 border-line border-t pt-3">
          <TextField
            label="What changed, for your records"
            className="flex-1"
            value={note}
            maxLength={500}
            placeholder="Spring menu and new opening hours"
            onValue={setNote}
          />
          <TextField
            label="Page to check before and after"
            className="w-64"
            value={web}
            placeholder="https://example.com"
            onValue={setWeb}
          />
          <p className="small w-64 pb-1 text-soft">
            {oneByOne
              ? "Each file is read back. S3 shows files one by one, so pages go last."
              : `Visitors see no change until every file is on ${siteName(target.site)} and read back.`}
          </p>
        </div>
      )}
    </Dialog>
  );
}

/** The rules of a route as a sentence. */
export function inWords(o: SyncOptions, exclude: string): string {
  const way = { toRight: "Copies to the right", toLeft: "Copies to the left", both: "Copies both ways" }[o.direction];
  const by = { time: "size or date differ", size: "the size differs", content: "the content differs" }[o.compare];
  const gone = o.delete
    ? `, and deletes what the ${o.direction === "toLeft" ? "right" : "left"} side no longer has`
    : "";
  return `${way} when ${by}${gone}.${exclude.trim() ? ` Leaves out ${exclude}.` : ""}`;
}

/** The site, and the end of the path, which tells folders apart. */
function ends(title: string): [string, string] {
  const cut = title.indexOf(": ");
  const path = title.slice(cut + 2);
  const parts = path.split(/(?<=[\\/])/);
  const short = parts.length > 4 ? `…${path.includes("\\") ? "\\" : "/"}${parts.slice(-3).join("")}` : path;
  return [title.slice(0, cut), short];
}

/** One side of the comparison. */
function Shore({ title }: { title: string }) {
  const [site, path] = ends(title);
  return (
    <div className="manifest min-w-0 rounded-[5px] bg-deck px-3 py-1" title={title}>
      <div className="truncate font-semibold">{site}</div>
      <div className="truncate text-soft">{path}</div>
    </div>
  );
}

/** The same on one line. */
function End({ title }: { title: string }) {
  const [site, path] = ends(title);
  return (
    <span className="min-w-0 truncate" title={title}>
      <span className="font-semibold">{site}</span> <span className="text-soft">{path}</span>
    </span>
  );
}

/** Copying would put an older file over a newer one. */
export const agesBack = (r: SyncRow, act: SyncAction) => {
  const gap = (r.left?.mtime ?? 0) - (r.right?.mtime ?? 0);
  if (!r.left?.mtime || !r.right?.mtime || r.dir) return false;
  return (act === "copyRight" && gap < -2000) || (act === "copyLeft" && gap > 2000);
};

const columns = "grid grid-cols-[minmax(0,1fr)_28px_165px_205px_165px] items-center gap-3 px-3";

function Rows({
  shown,
  sides,
  onAct,
  onDiff,
}: {
  onDiff: (r: SyncRow, act: SyncAction) => void;
  sides: [string, string];
  shown: { r: SyncRow; i: number; act: SyncAction }[];
  onAct: (i: number, a: SyncAction) => void;
}) {
  const box = useRef<HTMLDivElement>(null);
  const v = useVirtualizer({
    count: shown.length,
    getScrollElement: () => box.current,
    estimateSize: () => 30,
    overscan: 10,
  });
  const facts = (e: Entry | null, dir: boolean, strong: boolean) => (
    <span className={cx("truncate", strong ? "font-semibold" : "text-soft")}>
      {e ? (dir ? "Folder" : `${bytes(e.size)}, ${when(e.mtime)}`) : "Missing"}
    </span>
  );
  return (
    <section
      ref={box}
      aria-label="Differences"
      className="manifest min-h-[118px] flex-1 overflow-auto rounded-[6px] border border-line bg-deck"
    >
      <div className={cx(columns, "small sticky top-0 z-10 h-7 border-line border-b bg-deck text-soft")}>
        <span>File or folder</span>
        <span />
        <span className="truncate">On {sides[0]}</span>
        <span>What will happen</span>
        <span className="truncate">On {sides[1]}</span>
      </div>
      <ul style={{ height: v.getTotalSize() }} className="relative">
        {v.getVirtualItems().map((it) => {
          const x = shown[it.index];
          if (!x) return null;
          const { r, i, act } = x;
          const [icon, text, color] = look[act];
          return (
            <li
              key={i}
              className={cx(columns, "absolute inset-x-0 hover:bg-hover")}
              style={{ height: 30, transform: `translateY(${it.start}px)` }}
            >
              <span className="flex min-w-0 items-center gap-2" title={`${r.path}\n${r.reason}`}>
                <FileIcon name={r.path} dir={r.dir} />
                <span className={cx("truncate", act === "none" && "text-soft")}>{r.path}</span>
                {r.stranger && (
                  <span className="small flex shrink-0 items-center gap-1 text-flag">
                    <Icon name="warning" size={13} />
                    Changed by others
                  </span>
                )}
                {!r.stranger && agesBack(r, act) && (
                  <span className="small flex shrink-0 items-center gap-1 text-flag">
                    <Icon name="warning" size={13} />
                    Replaces a newer file
                  </span>
                )}
              </span>
              {r.left && r.right && !r.dir ? (
                <IconButton icon="diff" label={`See what is different in ${r.path}`} onClick={() => onDiff(r, act)} />
              ) : (
                <span />
              )}
              {facts(r.left, r.dir, act === "copyRight")}
              <span className={cx("flex items-center gap-1.5", color)}>
                <Icon name={icon} />
                <select
                  aria-label={`What to do with ${r.path}`}
                  value={act}
                  onChange={(e) => onAct(i, e.target.value as SyncAction)}
                  className="h-6 min-w-0 flex-1 rounded-[4px] border border-transparent bg-transparent hover:border-edge hover:bg-sheet"
                >
                  {[...new Set<SyncAction>([r.action, ...r.allowed, "none"])].map((o) => (
                    <option key={o} value={o} className="bg-sheet text-ink">
                      {look[o][1]}
                    </option>
                  ))}
                </select>
                <span className="sr-only">{text}</span>
              </span>
              {facts(r.right, r.dir, act === "copyLeft")}
            </li>
          );
        })}
      </ul>
    </section>
  );
}
