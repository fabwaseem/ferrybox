// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Waseem Anjum
import { useState } from "react";
import { Button, Dialog, IconButton, Notice } from "@/components/ui";
import { Icon } from "@/components/ui/icons";
import { refreshRoutes, siteName, useRoutes } from "@/lib/data";
import { when } from "@/lib/format";
import { asError, ipc, LOCAL, type Route } from "@/lib/ipc";
import { localPath } from "@/lib/paths";
import { attempt, closeDialog, openDialog, toast } from "@/lib/store";
import { command } from "../commands/commands";

const place = (site: number, path: string) => `${siteName(site)}: ${site === LOCAL ? localPath(path) : path}`;
const way: Record<Route["options"]["direction"], "toRight" | "toLeft" | "both"> = {
  toRight: "toRight",
  toLeft: "toLeft",
  both: "both",
};

export function RoutesDialog() {
  const q = useRoutes();
  const [asked, setAsked] = useState<number | null>(null);
  const compare = command("sync");
  const ready = !compare.when || compare.when();
  const rename = (r: Route) =>
    openDialog({
      type: "name",
      title: `Rename ${r.name}`,
      label: "Name",
      value: r.name,
      action: "Rename",
      run: async (name) => {
        await ipc.routeChange(r.id, name, r.options);
        await refreshRoutes();
      },
    });
  return (
    <Dialog
      title="Routes"
      onClose={closeDialog}
      width={760}
      description="A route is a pair of folders you sync again and again. It remembers how it left the server, so it notices when somebody else changed something there."
      footer={
        <>
          <span className="small mr-auto text-soft">
            {ready ? "" : "To add a route, open a folder on each side first."}
          </span>
          <Button icon="compare" disabled={!ready} onClick={compare.run}>
            Compare the open folders
          </Button>
        </>
      }
    >
      {q.error && <Notice tone="buoy">{asError(q.error).message}</Notice>}
      {q.data?.length === 0 && <p>No routes yet. Compare two folders, then choose “Save as route”.</p>}
      <ul className="flex flex-col divide-y divide-line">
        {q.data?.map((r) => (
          <li key={r.id} className="flex items-center gap-4 py-3">
            <div className="min-w-0 flex-1">
              <div className="truncate font-semibold">{r.name}</div>
              <div className="manifest flex min-w-0 items-center gap-2 text-soft">
                <span className="min-w-0 truncate" title={place(r.leftSite, r.left)}>
                  {place(r.leftSite, r.left)}
                </span>
                <Icon name={way[r.options.direction]} className="shrink-0" />
                <span className="min-w-0 truncate" title={place(r.rightSite, r.right)}>
                  {place(r.rightSite, r.right)}
                </span>
              </div>
              <div className="small text-soft">{r.lastRun ? `Last used ${when(r.lastRun)}` : "Not used yet"}</div>
            </div>
            {asked === r.id ? (
              <>
                <span>Delete this route? No files are touched.</span>
                <Button onClick={() => setAsked(null)}>Keep</Button>
                <Button
                  look="danger"
                  onClick={() =>
                    attempt(async () => {
                      await ipc.routeDelete(r.id);
                      await refreshRoutes();
                      toast(`Deleted the route ${r.name}.`);
                    })
                  }
                >
                  Delete
                </Button>
              </>
            ) : (
              <>
                <IconButton icon="edit" label={`Rename ${r.name}`} onClick={() => rename(r)} />
                <IconButton icon="trash" label={`Delete ${r.name}`} onClick={() => setAsked(r.id)} />
                <Button look="solid" icon="compare" onClick={() => openDialog({ type: "sync", route: r })}>
                  Check for changes
                </Button>
              </>
            )}
          </li>
        ))}
      </ul>
    </Dialog>
  );
}
