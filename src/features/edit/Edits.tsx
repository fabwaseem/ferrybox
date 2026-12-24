// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Waseem Anjum
import { Popover } from "@base-ui/react/popover";
import { useEffect, useRef, useState } from "react";
import { Button, cx } from "@/components/ui";
import { Icon } from "@/components/ui/icons";
import { siteName } from "@/lib/data";
import { type Edit, ipc } from "@/lib/ipc";
import { attempt, openDialog, toast, useStore } from "@/lib/store";

const text = (e: Edit): [string, string] => {
  switch (e.state) {
    case "synced":
      return [
        e.saves ? `Uploaded ${e.saves === 1 ? "once" : `${e.saves} times`}` : "Open, no changes yet",
        "text-soft",
      ];
    case "uploading":
      return ["Uploading", "text-ink"];
    case "changed":
      return [e.message ?? "Changed, not uploaded", "text-flag"];
    case "conflict":
      return [e.message ?? "Changed on the server too", "text-flag"];
    case "failed":
      return [e.message ?? "Not uploaded", "text-buoy"];
  }
};

export function Edits() {
  const edits = useStore((s) => s.edits);
  const [open, setOpen] = useState(false);
  const before = useRef<Map<string, Edit["state"]>>(new Map());
  const worry = edits.filter((e) => e.state === "conflict" || e.state === "failed" || e.state === "changed").length;

  useEffect(() => {
    for (const e of edits) {
      const was = before.current.get(e.id);
      if (was && was !== e.state) {
        if (e.state === "conflict") setOpen(true);
        if (e.state === "synced" && was === "uploading") toast(`Uploaded “${e.name}” to ${siteName(e.site)}.`);
        if (e.state === "failed")
          toast(`“${e.name}” was not uploaded.`, { hint: e.message ?? undefined, tone: "buoy" });
      }
    }
    before.current = new Map(edits.map((e) => [e.id, e.state]));
  }, [edits]);

  if (!edits.length) return null;
  const act = (e: Edit, a: Parameters<typeof ipc.editDo>[1]) => attempt(() => ipc.editDo(e.id, a));
  const close = (e: Edit) => {
    if (e.state === "synced") return act(e, "close");
    setOpen(false);
    openDialog({
      type: "confirm",
      title: `Stop editing ${e.name}?`,
      text: "Your last changes were not uploaded and will be lost.",
      action: "Discard changes",
      danger: true,
      run: () => ipc.editDo(e.id, "discard"),
    });
  };
  return (
    <Popover.Root open={open} onOpenChange={setOpen}>
      <Popover.Trigger
        className={cx("flex h-7 items-center gap-1.5 rounded-[5px] px-2 hover:bg-hover", worry > 0 && "text-flag")}
      >
        <Icon name={worry ? "warning" : "edit"} className={worry ? "" : "text-soft"} />
        Editing {edits.length}
      </Popover.Trigger>
      <Popover.Portal>
        <Popover.Positioner className="z-40" sideOffset={6} align="start">
          <Popover.Popup className="float max-h-[70vh] w-[440px] overflow-auto rounded-[10px] p-4 outline-none">
            <Popover.Title className="heading mb-2">Files you are editing</Popover.Title>
            <ul className="flex flex-col divide-y divide-line">
              {edits.map((e) => {
                const [t, color] = text(e);
                return (
                  <li key={e.id} className="flex flex-col gap-2 py-2.5">
                    <div>
                      <div className="truncate font-semibold">{e.name}</div>
                      <div className="manifest truncate text-soft" title={e.path}>
                        {siteName(e.site)} {e.path}
                      </div>
                      <p className={color} role="status">
                        {t}
                      </p>
                    </div>
                    <div className="flex flex-wrap gap-1.5">
                      {e.state === "conflict" ? (
                        <>
                          <Button look="solid" onClick={() => act(e, "saveCopy")}>
                            Upload as a copy
                          </Button>
                          <Button onClick={() => act(e, "overwrite")}>Replace theirs</Button>
                          <Button onClick={() => act(e, "reload")}>Take theirs</Button>
                        </>
                      ) : (
                        <>
                          {(e.state === "failed" || e.state === "changed") && (
                            <Button look="solid" onClick={() => act(e, "upload")}>
                              Upload now
                            </Button>
                          )}
                          <Button onClick={() => act(e, "show")}>Open again</Button>
                        </>
                      )}
                      <Button look="quiet" onClick={() => close(e)}>
                        Done
                      </Button>
                    </div>
                  </li>
                );
              })}
            </ul>
          </Popover.Popup>
        </Popover.Positioner>
      </Popover.Portal>
    </Popover.Root>
  );
}
