// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Waseem Anjum
import { useQuery } from "@tanstack/react-query";
import { Button, cx, Notice } from "@/components/ui";
import { count } from "@/lib/format";
import { asError, type Diff } from "@/lib/ipc";

const nothing: Record<Exclude<Diff["kind"], "lines">, string> = {
  equal: "The content is the same. Only the date differs.",
  lineEnds: "The text is the same. Only the line ends differ, as between Windows and Linux.",
  binary: "This is not a text file, so there are no lines to compare.",
  tooLarge: "One of the files is larger than 1 MB, too large to show here.",
};

/** Two versions of a text file, only the parts that differ. */
export function Difference({
  title,
  oldName,
  newName,
  id,
  load,
  onBack,
}: {
  title: string;
  oldName: string;
  newName: string;
  id: string;
  load: () => Promise<Diff>;
  onBack: () => void;
}) {
  const q = useQuery({ queryKey: ["difference", id], queryFn: load, staleTime: 0, gcTime: 0 });
  const d = q.data;
  const e = q.error && asError(q.error);
  return (
    <section aria-label={`Difference in ${title}`} className="flex min-h-0 flex-1 flex-col gap-3">
      <div className="flex items-center gap-3">
        <Button icon="back" data-first onClick={onBack}>
          Back to the list
        </Button>
        <span className="manifest min-w-0 flex-1 truncate font-semibold" title={title}>
          {title}
        </span>
        {d?.kind === "lines" && (
          <span className="small flex shrink-0 gap-3 text-soft">
            <span className="text-buoy">
              {count(d.removed, "line")} only in {oldName}
            </span>
            <span className="text-kelp">
              {count(d.added, "line")} only in {newName}
            </span>
          </span>
        )}
      </div>
      {q.isPending && <p role="status">Reading both files…</p>}
      {e && (
        <Notice tone="buoy">
          {e.message} {e.hint}
        </Notice>
      )}
      {d && d.kind !== "lines" && <p>{nothing[d.kind]}</p>}
      {d?.kind === "lines" && (
        // biome-ignore lint/a11y/noNoninteractiveTabindex: it scrolls, so the keyboard has to reach it
        <div tabIndex={0} className="min-h-0 flex-1 overflow-auto rounded-[6px] border border-line bg-deck py-1">
          <table className="readable w-full border-collapse font-mono text-[12px] leading-5">
            <caption className="sr-only">
              Lines that differ between {oldName} and {newName}
            </caption>
            <tbody>
              {d.lines.map((l, i) =>
                l.kind === "gap" ? (
                  // biome-ignore lint/suspicious/noArrayIndexKey: the list never changes
                  <tr key={i}>
                    <td colSpan={4} className="px-3 py-1 font-sans text-soft">
                      {l.text === "0" ? "Further down" : `${count(Number(l.text), "equal line")} left out`}
                    </td>
                  </tr>
                ) : (
                  <tr
                    // biome-ignore lint/suspicious/noArrayIndexKey: the list never changes
                    key={i}
                    className={cx(l.kind === "old" && "bg-buoy-bed", l.kind === "new" && "bg-kelp-bed")}
                  >
                    <td className="w-12 select-none px-2 text-right align-top text-soft">{l.old}</td>
                    <td className="w-12 select-none px-2 text-right align-top text-soft">{l.new}</td>
                    <td className="w-5 select-none text-center align-top">
                      <span aria-hidden>{l.kind === "old" ? "−" : l.kind === "new" ? "+" : ""}</span>
                      <span className="sr-only">
                        {l.kind === "old" ? `Only in ${oldName}` : l.kind === "new" ? `Only in ${newName}` : ""}
                      </span>
                    </td>
                    <td className="whitespace-pre-wrap break-all pr-3">{l.text || " "}</td>
                  </tr>
                ),
              )}
            </tbody>
          </table>
        </div>
      )}
    </section>
  );
}
