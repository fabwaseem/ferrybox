// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Waseem Anjum
import { count } from "@/lib/format";
import type { Delivering, Look } from "@/lib/ipc";

export const underWay = (d: Delivering | null): d is Delivering => d?.stage === "loading" || d?.stage === "switching";

/** The page worked until this delivery. */
export const broke = (x: { before: Look | null; after: Look | null } | null) =>
  !!x?.after?.problem && x.before?.well === true;

export const pageSays = (l: Look) => l.problem ?? `Answers well, in ${l.ms} ms.`;

/** One sentence on where a delivery stands. */
export function deliveryLine(d: Delivering, site: string): string {
  const back = d.kind === "undo";
  if (d.stage === "loading") {
    const visible = `Visitors of ${site} see no change yet.`;
    if (d.trouble) return `${count(d.trouble, "file")} held up. ${visible}`;
    return `${d.aboard} of ${count(d.files, "file")} ready. ${visible}`;
  }
  if (d.stage === "switching") return back ? `Putting ${site} back…` : `Going live on ${site}…`;
  if (d.stage === "off") return `The delivery to ${site} was called off. Nothing changed there.`;
  if (broke(d)) return `${d.after?.problem} It answered well before this ${back ? "undo" : "delivery"}.`;
  const proof = d.proven ? ` ${count(d.proven, "file")} read back and equal.` : "";
  const page = d.after ? ` ${d.after.problem ?? "The page answers well."}` : "";
  return `${back ? `${site} is back as it was.` : `Live on ${site}.`}${proof}${page}`;
}
