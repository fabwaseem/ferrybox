// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Waseem Anjum
import { keepPreviousData, useQuery } from "@tanstack/react-query";
import { useState } from "react";
import { Button, Notice } from "@/components/ui";
import { Icon } from "@/components/ui/icons";
import { count } from "@/lib/format";
import { type Finding, ipc, type Plan, type SyncAction } from "@/lib/ipc";

/** What is wrong, in words that say what to change. */
export function inPlainWords(f: Finding): string {
  switch (f.kind) {
    case "case":
      return `links to ${f.link}, but the file is called ${f.real.split("/").pop()}. Most servers tell capital letters apart.`;
    case "missing":
      return `links to ${f.link}, which will not be there.`;
    case "private":
      return `would be public. ${f.why}`;
    case "empty":
      return "is empty here and has content on the server.";
  }
}

/** A look at the cargo before it leaves. Says nothing when nothing is wrong. */
export function Findings({
  plan,
  actions,
  onLeave,
}: {
  plan: Plan;
  actions: ReadonlyMap<number, SyncAction>;
  onLeave: (path: string) => void;
}) {
  const q = useQuery({
    queryKey: ["check", plan.id, [...actions]],
    queryFn: () => ipc.syncCheck(plan.id, [...actions]),
    placeholderData: keepPreviousData,
    staleTime: 0,
    gcTime: 0,
  });
  // On a low window the list of changes needs the room more.
  const [open, setOpen] = useState(window.innerHeight >= 680);
  if (!q.data?.length) return null;
  return (
    <Notice tone="flag">
      <button
        type="button"
        aria-expanded={open}
        onClick={() => setOpen(!open)}
        className="flex w-full items-center justify-between gap-3 text-left font-semibold"
      >
        {count(q.data.length, "thing")} to look at before this goes live
        <Icon name={open ? "chevronUp" : "chevronDown"} />
      </button>
      {open && (
        <>
          {/* biome-ignore lint/a11y/noNoninteractiveTabindex: it scrolls, so the keyboard has to reach it */}
          <ul tabIndex={0} aria-label="To look at" className="mt-1 max-h-24 overflow-auto">
            {q.data.map((f) => (
              <li key={JSON.stringify(f)} className="flex items-center gap-3 py-0.5">
                <span className="min-w-0 flex-1">
                  <span className="manifest font-semibold">{f.path}</span> {inPlainWords(f)}
                </span>
                {(f.kind === "private" || f.kind === "empty") && (
                  <Button className="mr-1 shrink-0" onClick={() => onLeave(f.path)}>
                    Leave out
                  </Button>
                )}
              </li>
            ))}
          </ul>
        </>
      )}
    </Notice>
  );
}
