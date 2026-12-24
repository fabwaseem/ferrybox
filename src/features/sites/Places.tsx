// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Waseem Anjum

import { useState } from "react";
import { Button, cx, IconButton } from "@/components/ui";
import { Icon } from "@/components/ui/icons";
import { useSites } from "@/lib/data";
import { when } from "@/lib/format";
import { asError, LOCAL, type Site } from "@/lib/ipc";
import { openDialog, type Side, useStore, visit } from "@/lib/store";
import { os, words } from "@/lib/system";
import { askDeleteSite, openPractice } from "../commands/actions";
import { siteIcon } from "../panes/PaneView";

export const protocolName: Record<Site["protocol"], string> = { sftp: "SFTP", ftp: "FTP", s3: "S3", webdav: "WebDAV" };

function address(s: Site): string {
  if (s.sample) return `Practice files on ${words.thisOne}`;
  const who = s.user && s.protocol !== "s3" ? `${s.user}@` : "";
  if (s.protocol === "s3") return s.bucket || s.host.replace(/^https?:\/\//, "") || "Amazon S3";
  return `${who}${s.host.replace(/^https?:\/\//, "")}`;
}

export function Places({ side }: { side: Side }) {
  const sites = useSites();
  const home = useStore((s) => s.start?.home ?? "/");
  const [filter, setFilter] = useState("");
  const all = sites.data ?? [];
  const shown = all.filter((s) => `${s.name} ${s.host} ${s.user}`.toLowerCase().includes(filter.toLowerCase()));
  const row = "flex h-10 w-full min-w-0 items-center gap-3 rounded-[5px] px-3 text-left hover:bg-hover";
  return (
    <div data-body tabIndex={-1} className="flex min-h-0 flex-1 flex-col gap-4 overflow-auto p-5">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <h2 className="title">Where to?</h2>
        <div className="flex gap-2">
          <Button icon="import" onClick={() => openDialog({ type: "import" })}>
            Import sites
          </Button>
          <Button icon="plus" look="solid" onClick={() => openDialog({ type: "site", site: null })}>
            New site
          </Button>
        </div>
      </div>
      <button type="button" onClick={() => visit(side, LOCAL, home)} className={row}>
        <Icon name="pc" />
        <span className="font-semibold">{words.here}</span>
        <span className="manifest truncate text-soft">
          {os === "windows" ? "Your folders and drives" : "Your folders"}
        </span>
      </button>
      {sites.error ? (
        <p className="text-buoy">{asError(sites.error).message}</p>
      ) : (
        <div className="flex flex-col">
          {all.length > 8 && (
            <input
              aria-label="Find a site"
              placeholder="Find a site"
              value={filter}
              onChange={(e) => setFilter(e.target.value)}
              className="mb-2 h-8 rounded-[5px] border border-edge bg-sheet px-2.5"
            />
          )}
          {shown.map((s) => (
            <div key={s.id} className="group relative flex items-center">
              <button type="button" onClick={() => visit(side, s.id)} className={cx(row, "pr-24")}>
                <Icon
                  name={siteIcon(s.id)}
                  className={cx(s.tint === "stop" && "text-buoy", s.tint === "care" && "text-flag")}
                />
                <span className="max-w-[45%] shrink-0 truncate font-semibold">{s.name}</span>
                <span className="manifest min-w-0 flex-1 truncate text-soft">{address(s)}</span>
                <span
                  className="small shrink-0 text-soft group-focus-within:invisible group-hover:invisible"
                  title="Last used"
                >
                  {s.lastUsed ? when(s.lastUsed) : protocolName[s.protocol]}
                </span>
              </button>
              <div className="absolute right-2 flex opacity-0 focus-within:opacity-100 group-hover:opacity-100">
                {!s.sample && (
                  <IconButton
                    icon="edit"
                    label={`Edit ${s.name}`}
                    onClick={() => openDialog({ type: "site", site: s })}
                  />
                )}
                <IconButton icon="trash" label={`Delete ${s.name}`} onClick={() => askDeleteSite(s.id)} />
              </div>
            </div>
          ))}
          {all.length > 0 && !shown.length && <p className="px-3 text-soft">No site matches “{filter}”.</p>}
        </div>
      )}
      {sites.isSuccess && !all.some((s) => s.sample) && all.length < 3 && (
        <div className="flex flex-col items-start gap-3 rounded-[6px] bg-quay p-4">
          <p className="max-w-[56ch]">
            {all.length === 0 &&
              "No sites yet. Add your server, or bring your sites over from FileZilla, WinSCP or your SSH config. "}
            To look around first, open the practice site: sample files on {words.thisOne} that behave like a server.
          </p>
          <Button onClick={() => openPractice(side)}>Open the practice site</Button>
        </div>
      )}
    </div>
  );
}
