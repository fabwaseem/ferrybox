// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Waseem Anjum

import { Dialog } from "@base-ui/react/dialog";
import { useMemo, useState } from "react";
import { cx, Keys } from "@/components/ui";
import { Icon, type IconName } from "@/components/ui/icons";
import { useRoutes, useSites } from "@/lib/data";
import { LOCAL } from "@/lib/ipc";
import { closeDialog, openDialog, useStore, visit } from "@/lib/store";
import { words } from "@/lib/system";
import { siteIcon } from "../panes/PaneView";
import { commands } from "./commands";

interface Hit {
  id: string;
  title: string;
  note: string;
  keys?: string;
  icon?: IconName;
  run: () => void;
}

/** Letters in order, with a bonus for word starts. 0 means no match. */
export function score(text: string, words: string): number {
  const t = text.toLowerCase();
  let total = 1;
  for (const w of words.toLowerCase().split(/\s+/).filter(Boolean)) {
    const i = t.indexOf(w);
    if (i < 0) return 0;
    total += i === 0 ? 30 : /\W/.test(t[i - 1] ?? "") ? 20 : 5;
  }
  return total;
}

export function Palette() {
  const sites = useSites().data ?? [];
  const routes = useRoutes().data;
  const home = useStore((s) => s.start?.home ?? "/");
  const [text, setText] = useState("");
  const [at, setAt] = useState(0);
  const all = useMemo<Hit[]>(
    () => [
      ...sites.map((s) => ({
        id: `s${s.id}`,
        title: `Open ${s.name}`,
        note: s.host,
        icon: siteIcon(s.id) as IconName,
        run: () => visit(useStore.getState().focus, s.id),
      })),
      {
        id: "pc",
        title: `Open ${words.here}`,
        note: "",
        icon: "pc" as const,
        run: () => visit(useStore.getState().focus, LOCAL, home),
      },
      ...(routes ?? []).map((r) => ({
        id: `r${r.id}`,
        title: `Check ${r.name} for changes`,
        note: "Route",
        icon: "route" as const,
        run: () => openDialog({ type: "sync", route: r }),
      })),
      ...commands.filter((c) => c.id !== "palette" && (!c.when || c.when())).map((c) => ({ ...c, note: c.group })),
    ],
    [sites, routes, home],
  );
  const hits = useMemo(
    () =>
      text.trim()
        ? all
            .map((h) => ({ h, n: score(`${h.title} ${h.note}`, text) }))
            .filter((x) => x.n)
            .sort((a, b) => b.n - a.n)
            .map((x) => x.h)
        : all,
    [all, text],
  );
  const run = (h?: Hit) => {
    if (!h) return;
    closeDialog();
    // After the dialog gave the focus back.
    setTimeout(h.run);
  };
  return (
    <Dialog.Root open onOpenChange={(o) => !o && closeDialog()}>
      <Dialog.Portal>
        <Dialog.Backdrop className="scrim fixed inset-0 top-9 z-40" />
        <Dialog.Popup className="float -translate-x-1/2 fixed top-[14vh] left-1/2 z-40 flex max-h-[60vh] w-[560px] flex-col rounded-[10px] outline-none">
          <Dialog.Title className="sr-only">Search commands and sites</Dialog.Title>
          <div className="flex items-center gap-2.5 border-line border-b px-4">
            <Icon name="search" className="text-soft" />
            <input
              role="combobox"
              aria-expanded="true"
              aria-controls="hits"
              aria-activedescendant={hits[at] ? `hit-${hits[at].id}` : undefined}
              aria-label="Search commands and sites"
              placeholder="Search commands and sites"
              value={text}
              spellCheck={false}
              onChange={(e) => {
                setText(e.target.value);
                setAt(0);
              }}
              onKeyDown={(e) => {
                const by = { ArrowDown: 1, ArrowUp: -1 }[e.key];
                if (by && hits.length) {
                  e.preventDefault();
                  const to = (at + by + hits.length) % hits.length;
                  setAt(to);
                  document.getElementById(`hit-${hits[to]?.id}`)?.scrollIntoView({ block: "nearest" });
                }
                if (e.key === "Enter") run(hits[at]);
              }}
              className="h-11 flex-1 bg-transparent text-[15px] outline-none"
            />
          </div>
          <div id="hits" role="listbox" aria-label="Results" className="overflow-auto p-1.5">
            {hits.map((h, i) => (
              // biome-ignore lint/a11y/useKeyWithClickEvents: the search field handles the keys
              <div
                key={h.id}
                id={`hit-${h.id}`}
                role="option"
                aria-selected={i === at}
                onClick={() => run(h)}
                onPointerMove={() => i !== at && setAt(i)}
                className={cx("flex h-8 items-center gap-2.5 rounded-[5px] px-2.5", i === at && "bg-picked")}
              >
                <span className="w-4 text-soft">{h.icon && <Icon name={h.icon} />}</span>
                <span>{h.title}</span>
                <span className="manifest min-w-0 flex-1 truncate text-soft">{h.note}</span>
                {h.keys && <Keys text={h.keys} />}
              </div>
            ))}
            {!hits.length && <p className="p-3 text-soft">Nothing matches “{text}”.</p>}
          </div>
        </Dialog.Popup>
      </Dialog.Portal>
    </Dialog.Root>
  );
}
