// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Waseem Anjum

import { useState } from "react";
import { Button, Check, Dialog, Notice } from "@/components/ui";
import { refreshSites } from "@/lib/data";
import { count } from "@/lib/format";
import { type AppError, asError, type Found, ipc } from "@/lib/ipc";
import { localPath } from "@/lib/paths";
import { closeDialog, toast } from "@/lib/store";
import { os, words } from "@/lib/system";
import { protocolName } from "./Places";

type SourceId = "filezilla" | "winscp" | "ssh";
const sources: { id: SourceId; name: string; text: string }[] = [
  { id: "filezilla", name: "FileZilla", text: "Reads sitemanager.xml from its usual folder." },
  {
    id: "winscp",
    name: "WinSCP",
    text:
      os === "windows"
        ? "Reads the sessions saved by WinSCP on this PC."
        : "WinSCP runs on Windows. Export its sessions there, then choose that file.",
  },
  {
    id: "ssh",
    name: "SSH config",
    text: `Reads the hosts in ${localPath(".ssh/config")} in your user folder. Keys are not opened.`,
  },
];

export function ImportDialog() {
  const [found, setFound] = useState<Found[] | null>(null);
  const [picks, setPicks] = useState<ReadonlySet<number>>(new Set());
  const [passwords, setPasswords] = useState(false);
  const [error, setError] = useState<AppError | null>(null);
  const [problems, setProblems] = useState<string[]>([]);
  const [busy, setBusy] = useState(false);

  const read = async (id: SourceId, choose: boolean) => {
    setBusy(true);
    setError(null);
    try {
      const f = await ipc.importRead(id, choose);
      if (f) {
        setFound(f);
        setPicks(new Set(f.map((_, i) => i)));
      }
    } catch (e) {
      setError(asError(e));
    } finally {
      setBusy(false);
    }
  };
  const apply = async () => {
    setBusy(true);
    try {
      const r = await ipc.importApply([...picks], passwords);
      await refreshSites();
      if (r.added) toast(`Added ${count(r.added, "site")}.`);
      if (r.problems.length) {
        setProblems(r.problems);
        setFound([]);
      } else closeDialog();
    } catch (e) {
      setError(asError(e));
    } finally {
      setBusy(false);
    }
  };

  const secrets = found?.filter((f, i) => f.hasPassword && picks.has(i)).length ?? 0;
  if (problems.length) {
    return (
      <Dialog
        title="Some sites were left out"
        onClose={closeDialog}
        footer={
          <Button look="solid" onClick={closeDialog}>
            Close
          </Button>
        }
      >
        <ul className="readable flex list-disc flex-col gap-1 pl-5">
          {problems.map((p) => (
            <li key={p}>{p}</li>
          ))}
        </ul>
      </Dialog>
    );
  }
  if (!found) {
    return (
      <Dialog
        title="Import sites"
        onClose={closeDialog}
        description="Ferrybox only looks at the program you pick, and only now."
      >
        <ul className="flex flex-col divide-y divide-line">
          {sources.map((s) => (
            <li key={s.id} className="flex items-center gap-3 py-3">
              <div className="min-w-0 flex-1">
                <div className="heading">{s.name}</div>
                <p className="text-soft">{s.text}</p>
              </div>
              <Button onClick={() => read(s.id, true)} disabled={busy}>
                Choose file
              </Button>
              {(s.id !== "winscp" || os === "windows") && (
                <Button look="solid" onClick={() => read(s.id, false)} disabled={busy} aria-label={`Look in ${s.name}`}>
                  Look
                </Button>
              )}
            </li>
          ))}
        </ul>
        {error && (
          <Notice tone="buoy">
            {error.message} {error.hint}
          </Notice>
        )}
      </Dialog>
    );
  }
  return (
    <Dialog
      title={found.length ? `Found ${count(found.length, "site")}` : "No sites found"}
      onClose={closeDialog}
      width={600}
      footer={
        <>
          <Button onClick={() => setFound(null)}>Back</Button>
          <Button look="solid" busy={busy} disabled={!picks.size} onClick={apply}>
            Add {count(picks.size, "site")}
          </Button>
        </>
      }
    >
      <div className="-mx-2 flex max-h-96 flex-col overflow-auto px-2">
        {found.map((f, i) => (
          <div key={`${f.name}-${f.config.host}-${f.config.user}`} className="border-line border-b py-2 last:border-0">
            <Check
              checked={picks.has(i)}
              onChange={(on) => {
                const n = new Set(picks);
                if (on) n.add(i);
                else n.delete(i);
                setPicks(n);
              }}
              hint={f.note}
            >
              <span className="font-semibold">{f.name}</span>{" "}
              <span className="manifest text-soft">
                {protocolName[f.config.protocol]} {f.config.user && `${f.config.user}@`}
                {f.config.host || f.config.preset}
              </span>
            </Check>
          </div>
        ))}
      </div>
      {secrets > 0 && (
        <Check
          checked={passwords}
          onChange={setPasswords}
          hint={`They move into ${words.vault}. Otherwise Ferrybox asks when you connect.`}
        >
          Also bring over {count(secrets, "saved password")}
        </Check>
      )}
      {error && <Notice tone="buoy">{error.message}</Notice>}
    </Dialog>
  );
}
