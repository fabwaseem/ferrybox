// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Waseem Anjum

import { Dialog, Keys } from "@/components/ui";
import { closeDialog } from "@/lib/store";
import { os } from "@/lib/system";
import { commands } from "./commands";

const more: [string, string][] = [
  ["Move the selection", "Up / Down"],
  ["Select a range", "Shift+Up / Down"],
  ["Add to the selection", os === "mac" ? "Alt+Space" : "Ctrl+Space"],
  ["Jump to a name", "Start typing"],
  ["Open a folder or preview", "Enter"],
  ["Clear selection and filter", "Escape"],
];

export function Shortcuts() {
  const groups = ["Files", "Go", "Transfers", "Places", "Ferrybox"].map(
    (g) => [g, commands.filter((c) => c.group === g && c.keys).map((c) => [c.title, c.keys ?? ""] as const)] as const,
  );
  return (
    <Dialog title="Keyboard shortcuts" onClose={closeDialog} width={760}>
      {/* biome-ignore lint/a11y/noNoninteractiveTabindex: the list scrolls, so the keyboard has to reach it */}
      <section tabIndex={0} aria-label="All shortcuts" className="columns-2 gap-8">
        {[...groups, ["In a file list", more] as const]
          .filter(([, l]) => l.length)
          .map(([g, list]) => (
            <section key={g} className="mb-4 break-inside-avoid">
              <h3 className="heading mb-1">{g}</h3>
              <dl>
                {list.map(([title, keys]) => (
                  <div key={title} className="flex h-7 items-center justify-between gap-3 border-line border-b">
                    <dt>{title}</dt>
                    <dd>
                      <Keys text={keys} />
                    </dd>
                  </div>
                ))}
              </dl>
            </section>
          ))}
      </section>
    </Dialog>
  );
}
