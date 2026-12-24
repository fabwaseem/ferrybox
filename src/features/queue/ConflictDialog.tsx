// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Waseem Anjum
import { useQuery } from "@tanstack/react-query";
import { useEffect, useState } from "react";
import { Button, Check, Dialog } from "@/components/ui";
import { siteName } from "@/lib/data";
import { bytes, count, fullDate } from "@/lib/format";
import { type Entry, ipc, type Rule } from "@/lib/ipc";
import { attempt, closeDialog, useStore } from "@/lib/store";

export function ConflictDialog() {
  const version = useStore((s) => s.jobsVersion);
  const left = useStore((s) => s.tick.counts.conflict);
  const [all, setAll] = useState(false);
  const [busy, setBusy] = useState(false);
  const q = useQuery({
    queryKey: ["conflicts", version],
    queryFn: async () => (await ipc.queuePage("problems", 0, 50)).filter((j) => j.state === "conflict"),
    placeholderData: (p) => p,
  });
  const job = q.data?.[0];
  const finished = q.isSuccess && !q.isPlaceholderData && !job;
  useEffect(() => {
    if (finished) closeDialog();
  }, [finished]);
  if (!job?.conflict) return null;
  const { source, target } = job.conflict;
  const answer = async (rule: Rule) => {
    setBusy(true);
    await attempt(() => ipc.queueDecide(job.id, rule, all));
    await q.refetch();
    setBusy(false);
  };
  const card = (title: string, e: Entry, other: Entry) => (
    <div className="min-w-0 flex-1 rounded-[6px] bg-deck p-3">
      <h3 className="heading truncate">{title}</h3>
      <dl className="grid grid-cols-[auto_1fr] gap-x-3">
        <dt className="text-soft">Size</dt>
        <dd className={(e.size ?? 0) > (other.size ?? 0) ? "font-semibold" : ""}>{bytes(e.size)}</dd>
        <dt className="text-soft">Changed</dt>
        <dd className={(e.mtime ?? 0) > (other.mtime ?? 0) ? "font-semibold" : ""}>{fullDate(e.mtime)}</dd>
      </dl>
    </div>
  );
  return (
    <Dialog
      title={`${job.name} is already there`}
      onClose={closeDialog}
      width={560}
      description={job.message?.startsWith("A file with this name") ? undefined : (job.message ?? undefined)}
      footer={
        <>
          <Button busy={busy} onClick={() => answer("skip")}>
            Leave it
          </Button>
          <Button busy={busy} onClick={() => answer("keepBoth")}>
            Keep both
          </Button>
          <Button look="solid" busy={busy} onClick={() => answer("overwrite")}>
            Replace
          </Button>
        </>
      }
    >
      <p className="readable manifest break-all text-soft">{job.dstPath}</p>
      <div className="flex gap-3">
        {card(`New, from ${siteName(job.srcSite)}`, source, target)}
        {card(`Now on ${siteName(job.dstSite)}`, target, source)}
      </div>
      <Check checked={all} onChange={setAll}>
        Do the same for the rest of this copy
      </Check>
      {left > 1 && <p className="small text-soft">{count(left - 1, "more question")} after this one.</p>}
    </Dialog>
  );
}
