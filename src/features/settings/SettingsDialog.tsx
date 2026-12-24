// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Waseem Anjum

import { useQuery, useQueryClient } from "@tanstack/react-query";
import { type ReactNode, useState } from "react";
import { Button, Check, Choice, cx, Dialog, Segments, TextField } from "@/components/ui";
import { Mark } from "@/components/ui/icons";
import { bytes, when } from "@/lib/format";
import { ipc, type Settings } from "@/lib/ipc";
import { attempt, closeDialog, saveSettings, toast, useStore } from "@/lib/store";
import { os, words } from "@/lib/system";
import { rules } from "../files/dialogs";

const pages = ["General", "Transfers", "Deliveries", "Trusted servers", "Your data", "About"] as const;

export function SettingsDialog({ page: first }: { page?: string }) {
  const [page, setPage] = useState<string>(first ?? "General");
  return (
    <Dialog title="Settings" onClose={closeDialog} width={760} tall>
      <div className="grid min-h-0 flex-1 grid-cols-[160px_1fr] gap-6">
        <nav aria-label="Settings pages" className="flex flex-col gap-0.5">
          {pages.map((p) => (
            <button
              key={p}
              type="button"
              aria-current={p === page ? "page" : undefined}
              onClick={() => setPage(p)}
              className={cx(
                "h-8 rounded-[5px] px-2.5 text-left hover:bg-hover",
                p === page && "bg-picked font-semibold",
              )}
            >
              {p}
            </button>
          ))}
        </nav>
        <div className="flex min-h-0 flex-col gap-5 overflow-auto pr-1 pb-1 pl-1">
          {page === "General" && <General />}
          {page === "Transfers" && <Transfers />}
          {page === "Deliveries" && <Deliveries />}
          {page === "Trusted servers" && <Trusted />}
          {page === "Your data" && <Data />}
          {page === "About" && <About />}
        </div>
      </div>
    </Dialog>
  );
}

function Line({ label, children }: { label: string; children: ReactNode }) {
  return (
    <div className="flex flex-col gap-1.5">
      <span className="font-medium">{label}</span>
      {children}
    </div>
  );
}

function General() {
  const s = useStore((x) => x.settings);
  return (
    <>
      <Line label="Appearance">
        <Segments<Settings["theme"]>
          label="Appearance"
          value={s.theme}
          onValue={(theme) => saveSettings({ theme })}
          options={[
            { value: "system", label: `Like ${words.system}` },
            { value: "light", label: "Light" },
            { value: "dark", label: "Dark" },
          ]}
        />
      </Line>
      <Check
        checked={s.showHidden}
        onChange={(showHidden) => saveSettings({ showHidden })}
        hint={
          os === "windows"
            ? "Names that start with a dot, and files Windows marks as hidden."
            : "Names that start with a dot."
        }
      >
        Show hidden files
      </Check>
      <Check
        checked={s.confirmDelete}
        onChange={(confirmDelete) => saveSettings({ confirmDelete })}
        hint="Deleting on a server always asks."
      >
        Ask before moving files to {words.toTrash}
      </Check>
      <TextField
        label="Editor"
        value={s.editor}
        placeholder={
          os === "windows"
            ? "Notepad for text, the usual program for documents"
            : "The usual text editor, or the usual program for documents"
        }
        onValue={(editor) => saveSettings({ editor })}
        hint={
          os === "windows"
            ? "Used by Edit. Choose an .exe file, such as VS Code."
            : "Used by Edit. Choose a program, such as VS Code."
        }
        end={
          <Button
            className="h-8"
            onClick={async () => {
              const p = await ipc.pickPath("editor");
              if (p) saveSettings({ editor: p });
            }}
          >
            Browse
          </Button>
        }
      />
    </>
  );
}

function NumberBox({
  label,
  value,
  hint,
  onSave,
}: {
  label: string;
  value: number;
  hint: string;
  onSave: (n: number) => void;
}) {
  const [text, setText] = useState(String(value));
  return (
    <TextField
      label={label}
      className="max-w-72"
      inputMode="numeric"
      value={text}
      onValue={(v) => setText(v.replace(/\D/g, "").slice(0, 8))}
      onBlur={() => onSave(Number(text) || 0)}
      onKeyDown={(e) => e.key === "Enter" && onSave(Number(text) || 0)}
      hint={hint}
    />
  );
}

function Transfers() {
  const s = useStore((x) => x.settings);
  return (
    <>
      <Choice
        label="If a file is already there"
        className="max-w-72"
        value={s.defaultRule}
        onValue={(defaultRule) => saveSettings({ defaultRule })}
        options={rules}
      />
      <Choice
        label="Transfers at once"
        className="max-w-72"
        value={String(s.parallel)}
        onValue={(v) => saveSettings({ parallel: Number(v) })}
        options={["1", "2", "3", "4", "6", "8", "10"].map((v) => ({ value: v, label: v }))}
        hint="A site can have a lower limit of its own."
      />
      <NumberBox
        label="Speed limit in KB per second"
        value={s.speedLimit}
        onSave={(speedLimit) => saveSettings({ speedLimit })}
        hint="Shared by all transfers. 0 means no limit."
      />
      <Check
        checked={s.keepTimes}
        onChange={(keepTimes) => saveSettings({ keepTimes })}
        hint="Comparing folders by date relies on this."
      >
        Keep the original dates of files
      </Check>
      <Check
        checked={s.verifyContent}
        onChange={(verifyContent) => saveSettings({ verifyContent })}
        hint="Reads each file back after copying, so it takes about twice as long. Sizes are always checked."
      >
        Compare the content after copying
      </Check>
      <Check
        checked={s.autoResume}
        onChange={(autoResume) => saveSettings({ autoResume })}
        hint="Otherwise they wait until you choose Resume."
      >
        Continue unfinished transfers when Ferrybox starts
      </Check>
    </>
  );
}

function Deliveries() {
  const s = useStore((x) => x.settings);
  const size = useQuery({ queryKey: ["kept"], queryFn: ipc.keptSize, staleTime: 0 });
  return (
    <>
      <p className="max-w-[60ch] text-soft">
        Before Ferrybox replaces or deletes a file, it copies the old version to {words.thisOne}. The Logbook puts it
        back.
      </p>
      <TextField
        label="Your name or business"
        className="max-w-72"
        value={s.business}
        onValue={(business) => saveSettings({ business: business.slice(0, 200) })}
        hint="Printed on the receipts you save for clients."
      />
      <Check
        checked={s.keepOld}
        onChange={(keepOld) => saveSettings({ keepOld })}
        hint="Without this, the Logbook lists changes but cannot undo them all."
      >
        Keep old versions
      </Check>
      <Choice
        label="How long"
        className="max-w-72"
        disabled={!s.keepOld}
        value={String(s.keepDays)}
        onValue={(v) => saveSettings({ keepDays: Number(v) })}
        options={[
          { value: "1", label: "1 day" },
          { value: "7", label: "7 days" },
          { value: "30", label: "30 days" },
          { value: "90", label: "90 days" },
          { value: "365", label: "1 year" },
        ]}
        hint="Counts for changes from now on. What is already kept stays until its date."
      />
      <NumberBox
        label="Largest file to keep, in MB"
        value={s.keepLargest}
        onSave={(keepLargest) => saveSettings({ keepLargest })}
        hint="Larger files are changed without an old version, which saves downloading them."
      />
      {size.data != null && (
        <p>
          Old versions take {bytes(size.data)} on {words.thisOne}. The oldest go first when they pass 5 GB.
        </p>
      )}
    </>
  );
}

function Trusted() {
  const client = useQueryClient();
  const q = useQuery({ queryKey: ["trusted"], queryFn: ipc.trusted, staleTime: 0 });
  if (!q.data) return null;
  if (!q.data.length)
    return <p className="text-soft">No servers yet. Ferrybox remembers a server's fingerprint once you accept it.</p>;
  return (
    <>
      <p className="max-w-[60ch] text-soft">Ferrybox warns you when one of these servers shows a different identity.</p>
      <ul className="flex flex-col divide-y divide-line">
        {q.data.map((k) => (
          <li key={`${k.kind}${k.host}${k.port}`} className="flex items-center gap-3 py-2">
            <div className="readable min-w-0 flex-1">
              <div className="font-semibold">
                {k.host}:{k.port}
              </div>
              <div className="manifest truncate text-soft" title={k.fingerprint}>
                {k.kind === "ssh" ? "SSH key" : "Certificate"} {k.fingerprint}
              </div>
              <div className="small text-soft">Accepted {when(k.added)}</div>
            </div>
            <Button
              aria-label={`Forget ${k.host}`}
              onClick={() =>
                attempt(() => ipc.forgetTrusted(k.host, k.port)).then(() =>
                  client.invalidateQueries({ queryKey: ["trusted"] }),
                )
              }
            >
              Forget
            </Button>
          </li>
        ))}
      </ul>
    </>
  );
}

function Data() {
  const dir = useStore((s) => s.start?.dataDir);
  return (
    <>
      <Line label="Where it is kept">
        <p className="manifest readable break-all text-soft">{dir}</p>
        <Button className="self-start" onClick={() => attempt(ipc.openDataFolder)}>
          {words.reveal}
        </Button>
      </Line>
      <Line label="Export everything">
        <p className="max-w-[60ch] text-soft">
          Sites, settings, trusted servers and the transfer list in one JSON file. Passwords are not included; they stay
          in {words.vault}.
        </p>
        <Button
          className="self-start"
          onClick={() =>
            attempt(async () => {
              const p = await ipc.exportData();
              if (p) toast("Export saved.", { hint: p });
            })
          }
        >
          Export data
        </Button>
      </Line>
      <Line label="Privacy">
        <p className="max-w-[60ch] text-soft">
          Ferrybox talks to the servers you add and to nothing else. It sends no usage data.
        </p>
      </Line>
    </>
  );
}

function About() {
  const start = useStore((s) => s.start);
  const [version, setVersion] = useState<string | null>(null);
  return (
    <>
      <div className="flex items-center gap-3">
        <Mark size={44} />
        <div>
          <div className="title">Ferrybox</div>
          <div className="text-soft">Version {start?.version}</div>
        </div>
      </div>
      <p className="max-w-[60ch] text-soft">
        Free and open source software for moving files and updating sites safely.
      </p>
      <div className="flex gap-2">
        {start?.updates && (
          <Button
            onClick={() =>
              attempt(async () => {
                const v = await ipc.updateCheck(false);
                setVersion(v);
                if (!v) toast("You have the latest version.");
              })
            }
          >
            Check for updates
          </Button>
        )}
        {version && (
          <Button look="solid" onClick={() => attempt(() => ipc.updateCheck(true))}>
            Install {version}
          </Button>
        )}
      </div>
      <div className="flex flex-wrap gap-2">
        <Button onClick={() => attempt(() => ipc.openLink("source"))}>Source on GitHub</Button>
        <Button onClick={() => attempt(() => ipc.openNotices(true))}>Licence</Button>
        <Button onClick={() => attempt(() => ipc.openNotices(false))}>Software and fonts by others</Button>
      </div>
      <div className="small flex flex-col items-start gap-1 text-soft">
        <p>
          Made by Waseem Anjum,{" "}
          <button type="button" className="text-water underline" onClick={() => attempt(() => ipc.openLink("maker"))}>
            fabwaseem.com
          </button>
        </p>
        <p>Copyright © 2026 Waseem Anjum. GNU Affero General Public License, version 3 only.</p>
      </div>
    </>
  );
}
