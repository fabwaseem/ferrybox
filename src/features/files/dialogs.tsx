// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Waseem Anjum

import { useQuery } from "@tanstack/react-query";
import { useEffect, useRef, useState } from "react";
import { BareCheck, Button, Check, Choice, Dialog, inputClass, Notice, TextField } from "@/components/ui";
import { capsOf, folderNow, refreshDir, siteName, siteOf } from "@/lib/data";
import { isDir } from "@/lib/entries";
import { bytes, count, fullDate, modeText, octal, parseMode } from "@/lib/format";
import {
  type AppError,
  asError,
  type Entry,
  type FolderSize,
  ipc,
  LOCAL,
  newOp,
  type ObjectInfo,
  type Rule,
} from "@/lib/ipc";
import { localPath } from "@/lib/paths";
import { activeTab, attempt, closeDialog, type DialogState, other, type Side, toast, useStore } from "@/lib/store";
import { words } from "@/lib/system";
import { removeLocal } from "../commands/actions";

type Of<T extends DialogState["type"]> = Extract<DialogState, { type: T }>;

/** Run a cancellable job, stop it when the dialog goes away. */
function useJob() {
  const [busy, setBusy] = useState(false);
  const [done, setDone] = useState(0);
  const [error, setError] = useState<AppError | null>(null);
  const op = useRef<string | null>(null);
  const stop = () => {
    if (op.current) ipc.cancelOp(op.current).catch(() => {});
  };
  // biome-ignore lint/correctness/useExhaustiveDependencies: only when the dialog closes
  useEffect(() => stop, []);
  const run = async (f: (op: string, on: (n: number) => void) => Promise<unknown>) => {
    op.current = newOp();
    setBusy(true);
    setError(null);
    setDone(0);
    try {
      await f(op.current, setDone);
      return true;
    } catch (e) {
      setError(asError(e));
      return false;
    } finally {
      op.current = null;
      setBusy(false);
    }
  };
  return { busy, done, error, run, stop };
}

const names = (es: Entry[]) => (es.length === 1 ? (es[0]?.name ?? "") : count(es.length, "item"));

export function NameDialog({ title, label, value, action, run }: Of<"name">) {
  const [name, setName] = useState(value);
  const [error, setError] = useState<AppError | null>(null);
  const [busy, setBusy] = useState(false);
  const submit = async () => {
    setBusy(true);
    setError(null);
    try {
      await run(name.trim());
      closeDialog();
    } catch (e) {
      setError(asError(e));
      setBusy(false);
    }
  };
  return (
    <Dialog
      title={title}
      onClose={closeDialog}
      width={420}
      footer={
        <>
          <Button onClick={closeDialog}>Cancel</Button>
          <Button look="solid" onClick={submit} busy={busy} disabled={!name.trim()}>
            {action}
          </Button>
        </>
      }
    >
      <form
        onSubmit={(e) => {
          e.preventDefault();
          if (name.trim()) submit();
        }}
      >
        <TextField
          label={label}
          value={name}
          onValue={setName}
          autoFocus
          onFocus={(e) => {
            const dot = value.lastIndexOf(".");
            e.target.setSelectionRange(0, dot > 0 ? dot : value.length);
          }}
          error={error && `${error.message} ${error.hint ?? ""}`}
        />
      </form>
    </Dialog>
  );
}

export function ConfirmDialog({ title, text, action, danger, run, cancel }: Of<"confirm">) {
  const [busy, setBusy] = useState(false);
  const no = () => {
    closeDialog();
    cancel?.();
  };
  return (
    <Dialog
      title={title}
      onClose={no}
      width={440}
      description={text}
      footer={
        <>
          <Button onClick={no}>Cancel</Button>
          <Button
            look={danger ? "danger" : "solid"}
            data-first={danger ? undefined : true}
            busy={busy}
            onClick={async () => {
              setBusy(true);
              await attempt(async () => {
                await run();
                closeDialog();
              });
              setBusy(false);
            }}
          >
            {action}
          </Button>
        </>
      }
    />
  );
}

export function DeleteDialog({ side, entries }: Of<"delete">) {
  const site = activeTab(side).site ?? LOCAL;
  const local = site === LOCAL;
  const job = useJob();
  const folders = entries.filter((e) => e.kind === "dir").length;
  const keeps = useStore((s) => s.settings.keepOld);
  const [keep, setKeep] = useState(keeps);
  const go = async () => {
    if (local) {
      closeDialog();
      return removeLocal(side, entries);
    }
    const { path } = folderNow(side);
    const ok = await job.run((op, on) =>
      ipc.delete(
        site,
        entries.map((e) => e.path),
        keep,
        op,
        on,
      ),
    );
    refreshDir(site, path);
    if (ok) {
      closeDialog();
      if (!keep) toast(`Deleted ${names(entries)} from ${siteName(site)}.`);
    }
  };
  return (
    <Dialog
      title={local ? `Move ${names(entries)} to ${words.toTrash}?` : `Delete ${names(entries)} from ${siteName(site)}?`}
      onClose={closeDialog}
      width={460}
      footer={
        <>
          <Button onClick={job.busy ? job.stop : closeDialog}>{job.busy ? "Stop" : "Cancel"}</Button>
          <Button look={local ? "solid" : "danger"} busy={job.busy} onClick={go}>
            {local ? `Move to ${words.trash}` : keep ? "Delete" : "Delete for good"}
          </Button>
        </>
      }
    >
      {!local && (
        <>
          <p>
            {keep
              ? `Each file is copied to ${words.thisOne} before it goes. To put things back, open the Logbook.`
              : `${siteName(site)} has no recycle bin, so this cannot be undone.`}
            {folders > 0 && " Everything inside the folders goes too."}
          </p>
          <Check checked={keep} onChange={setKeep} hint="Takes longer, because the files are downloaded first.">
            Keep a copy so this can be undone
          </Check>
        </>
      )}
      {entries.length > 1 && (
        <ul className="manifest max-h-40 overflow-auto rounded-[6px] bg-deck px-3 py-2">
          {entries.slice(0, 200).map((e) => (
            <li key={e.path} className="truncate">
              {e.name}
            </li>
          ))}
          {entries.length > 200 && <li className="text-soft">and {entries.length - 200} more</li>}
        </ul>
      )}
      {job.busy && (
        <p role="status">
          {count(job.done, "item")} {keep ? "found" : "deleted"} so far.
        </p>
      )}
      {job.error && (
        <Notice tone="buoy">
          {job.error.message} {job.error.hint}
        </Notice>
      )}
    </Dialog>
  );
}

const who = [
  ["Owner", 6],
  ["Group", 3],
  ["Everyone", 0],
] as const;
const can = [
  ["Read", 4],
  ["Write", 2],
  ["Run or open", 1],
] as const;

function ModeGrid({ mode, onMode, label }: { mode: number; onMode: (m: number) => void; label: string }) {
  const [text, setText] = useState(octal(mode));
  // biome-ignore lint/correctness/useExhaustiveDependencies: typing "7" must not be rewritten to "007" while typing
  useEffect(() => {
    if (parseMode(text) !== mode) setText(octal(mode));
  }, [mode]);
  return (
    <fieldset className="grid grid-cols-[1fr_repeat(3,84px)] items-center gap-y-2">
      <legend className="sr-only">{label}</legend>
      <label className="flex items-center gap-2">
        <span className="sr-only">{label} as a number</span>
        <input
          value={text}
          inputMode="numeric"
          maxLength={4}
          aria-invalid={parseMode(text) === null}
          onChange={(e) => {
            setText(e.target.value);
            const m = parseMode(e.target.value);
            if (m !== null) onMode(m);
          }}
          className={`${inputClass} max-w-20`}
        />
      </label>
      {can.map(([n]) => (
        <span key={n} className="small text-soft">
          {n}
        </span>
      ))}
      {who.map(([w, shift]) => (
        <div key={w} className="contents">
          <span>{w}</span>
          {can.map(([c, bit]) => (
            <BareCheck
              key={c}
              label={`${w}: ${c.toLowerCase()}`}
              checked={(mode & (bit << shift)) !== 0}
              onChange={() => onMode(mode ^ (bit << shift))}
            />
          ))}
        </div>
      ))}
    </fieldset>
  );
}

export function ModeDialog({ side, entries }: Of<"mode">) {
  const site = activeTab(side).site ?? LOCAL;
  const first = entries[0];
  const dirs = entries.some((e) => e.kind === "dir");
  const [mode, setMode] = useState((first?.mode ?? 0o644) & 0o7777);
  const [inside, setInside] = useState(false);
  const [fileMode, setFileMode] = useState(0o644);
  const job = useJob();
  const go = async () => {
    const { path } = folderNow(side);
    const paths = entries.map((e) => e.path);
    // With "inside", folders get the mode above and files get their own.
    const ok = await job.run((op, on) => ipc.setMode(site, paths, inside ? fileMode : mode, mode, inside, op, on));
    refreshDir(site, path);
    if (ok) {
      closeDialog();
      toast(`Permissions changed for ${names(entries)}.`);
    }
  };
  return (
    <Dialog
      title={`Permissions of ${names(entries)}`}
      onClose={closeDialog}
      width={460}
      footer={
        <>
          <Button onClick={job.busy ? job.stop : closeDialog}>{job.busy ? "Stop" : "Cancel"}</Button>
          <Button look="solid" busy={job.busy} onClick={go}>
            Change permissions
          </Button>
        </>
      }
    >
      <ModeGrid mode={mode} onMode={setMode} label={inside ? "Folders" : "Permissions"} />
      {dirs && (
        <Check checked={inside} onChange={setInside} hint="Links are left alone.">
          Also change everything inside
        </Check>
      )}
      {inside && (
        <>
          <h3 className="heading">Files inside get</h3>
          <ModeGrid mode={fileMode} onMode={setFileMode} label="Files" />
        </>
      )}
      {job.busy && <p role="status">{count(job.done, "item")} changed so far.</p>}
      {job.error && (
        <Notice tone="buoy">
          {job.error.message} {job.error.hint}
        </Notice>
      )}
    </Dialog>
  );
}

export const storageClasses = [
  { value: "", label: "Standard" },
  { value: "STANDARD_IA", label: "Standard, infrequent access" },
  { value: "INTELLIGENT_TIERING", label: "Intelligent tiering" },
  { value: "ONEZONE_IA", label: "One zone, infrequent access" },
  { value: "GLACIER_IR", label: "Glacier, instant retrieval" },
  { value: "GLACIER", label: "Glacier, flexible retrieval" },
  { value: "DEEP_ARCHIVE", label: "Glacier Deep Archive" },
];

export const rules: { value: Rule; label: string; hint?: string }[] = [
  { value: "ask", label: "Ask me" },
  { value: "overwrite", label: "Replace it" },
  { value: "newer", label: "Replace it if mine is newer" },
  { value: "different", label: "Replace it if size or date differ" },
  { value: "keepBoth", label: "Keep both", hint: "The new one gets a number." },
  { value: "skip", label: "Leave it alone" },
];

export function CopyWithDialog({ side, entries }: Of<"copyWith">) {
  const from = folderNow(side);
  const to = folderNow(other(side));
  const [rule, setRule] = useState<Rule>("ask");
  const [dir, setDir] = useState(to.path);
  const [cls, setCls] = useState("");
  const [error, setError] = useState<AppError | null>(null);
  const ready = to.tab.site !== null && !!to.path;
  return (
    <Dialog
      title={`Copy ${names(entries)}`}
      onClose={closeDialog}
      footer={
        <>
          <Button onClick={closeDialog}>Cancel</Button>
          <Button
            look="solid"
            disabled={!ready}
            onClick={async () => {
              try {
                await ipc.transfer(
                  from.tab.site ?? LOCAL,
                  to.tab.site ?? LOCAL,
                  entries,
                  dir.replaceAll("\\", "/"),
                  rule,
                  cls,
                );
                closeDialog();
              } catch (e) {
                setError(asError(e));
              }
            }}
          >
            Copy to {ready ? siteName(to.tab.site) : "other side"}
          </Button>
        </>
      }
    >
      {!ready && <Notice tone="flag">Open a folder in the other pane first.</Notice>}
      <TextField
        label={`Folder on ${siteName(to.tab.site)}`}
        value={dir}
        onValue={setDir}
        hint="Created if it does not exist."
      />
      <Choice label="If a file is already there" value={rule} onValue={setRule} options={rules} />
      {siteOf(to.tab.site)?.protocol === "s3" && (
        <Choice
          label="Storage class"
          value={cls}
          onValue={setCls}
          options={storageClasses}
          hint="Not every service has all of these. The service refuses the ones it does not know."
        />
      )}
      {error && (
        <Notice tone="buoy">
          {error.message} {error.hint}
        </Notice>
      )}
    </Dialog>
  );
}

const day = 86_400;
const lengths = [
  { value: "3600", label: "1 hour" },
  { value: String(12 * 3600), label: "12 hours" },
  { value: String(day), label: "1 day" },
  { value: String(3 * day), label: "3 days" },
  { value: String(7 * day), label: "7 days", hint: "The longest S3 allows." },
];

export function ShareDialog({ side, entries }: Of<"share">) {
  const site = activeTab(side).site ?? LOCAL;
  const [time, setTime] = useState(String(day));
  const links = useQuery({
    queryKey: ["share", site, time, entries.map((e) => e.path)],
    queryFn: () =>
      ipc.presign(
        site,
        entries.map((e) => e.path),
        Number(time),
      ),
    gcTime: 0,
    staleTime: Number.POSITIVE_INFINITY,
  });
  const text = links.data?.join("\n") ?? "";
  return (
    <Dialog
      title={`Share ${names(entries)}`}
      onClose={closeDialog}
      width={560}
      description="Anyone with the link can download the file until it runs out. A link cannot be taken back early, except by changing the access key."
      footer={
        <Button
          look="solid"
          icon="copy"
          disabled={!text}
          onClick={async () => {
            await navigator.clipboard.writeText(text);
            toast(entries.length === 1 ? "Link copied." : `${entries.length} links copied.`);
          }}
        >
          Copy {entries.length === 1 ? "link" : "links"}
        </Button>
      }
    >
      <Choice label="Works for" value={time} onValue={setTime} options={lengths} className="max-w-56" />
      {links.error ? (
        <Notice tone="buoy">{asError(links.error).message}</Notice>
      ) : (
        <textarea
          readOnly
          aria-label="Links"
          value={text}
          rows={5}
          className="readable manifest w-full resize-none break-all rounded-[5px] border border-edge bg-sheet p-2.5"
        />
      )}
    </Dialog>
  );
}

export function DetailsDialog({ side, entries }: Of<"details">) {
  const site = activeTab(side).site ?? LOCAL;
  const e = entries.length === 1 ? entries[0] : undefined;
  const folders = entries.filter(isDir);
  const [size, setSize] = useState<FolderSize | null>(null);
  const job = useJob();
  const s3 = !!capsOf(site)?.objectMetadata && !!e && !isDir(e);
  const files = entries.filter((x) => !isDir(x));
  const own = files.reduce((n, x) => n + (x.size ?? 0), 0);
  const measure = () =>
    job.run(async (op) =>
      setSize(
        await ipc.folderSize(
          site,
          folders.map((f) => f.path),
          op,
          setSize,
        ),
      ),
    );
  const facts: [string, string][] = e
    ? [
        ["Path", site === LOCAL ? localPath(e.path) : e.path],
        ["Kind", { file: "File", dir: "Folder", symlink: "Link", other: "Special file" }[e.kind]],
        ["Changed", fullDate(e.mtime)],
      ]
    : [["Selected", count(entries.length, "item")]];
  if (e?.mode != null) facts.push(["Access", `${modeText(e.mode)} (${octal(e.mode)})`]);
  if (e?.owner) facts.push(["Owner", [e.owner, e.group].filter(Boolean).join(", group ")]);
  if (files.length) facts.push(["Size", `${bytes(own)} (${own.toLocaleString()} bytes)`]);
  return (
    <Dialog title={names(entries)} onClose={closeDialog} width={s3 ? 600 : 480}>
      <dl className="readable grid grid-cols-[96px_1fr] gap-x-4 gap-y-1.5">
        {facts.map(([k, v]) => (
          <div key={k} className="contents">
            <dt className="text-soft">{k}</dt>
            <dd className="break-all">{v}</dd>
          </div>
        ))}
        {folders.length > 0 && (
          <>
            <dt className="text-soft">Inside</dt>
            <dd className="flex items-center gap-3">
              {size && (
                <span role="status">
                  {bytes(size.bytes)} in {count(size.files, "file")} and {count(size.folders, "folder")}
                </span>
              )}
              {job.busy ? (
                <Button onClick={job.stop}>Stop</Button>
              ) : (
                !size && <Button onClick={measure}>Add up the size</Button>
              )}
            </dd>
          </>
        )}
      </dl>
      {job.error && job.error.kind !== "cancelled" && <Notice tone="buoy">{job.error.message}</Notice>}
      {s3 && e && <ObjectDetails site={site} side={side} entry={e} />}
    </Dialog>
  );
}

const heads: [keyof ObjectInfo, string, string][] = [
  ["contentType", "Content type", "image/jpeg"],
  ["cacheControl", "Cache control", "public, max-age=31536000"],
  ["contentDisposition", "Content disposition", "attachment"],
  ["contentEncoding", "Content encoding", "gzip"],
  ["contentLanguage", "Content language", "en"],
];

function ObjectDetails({ site, side, entry }: { site: number; side: Side; entry: Entry }) {
  const q = useQuery({
    queryKey: ["object", site, entry.path],
    queryFn: () => ipc.objectInfo(site, entry.path),
    staleTime: 0,
    gcTime: 0,
  });
  const [draft, setDraft] = useState<ObjectInfo | null>(null);
  const [rows, setRows] = useState<{ id: number; k: string; v: string }[] | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<AppError | null>(null);
  if (q.error) return <Notice tone="buoy">{asError(q.error).message}</Notice>;
  if (!q.data) return <p className="text-soft">Reading details…</p>;
  const info = draft ?? q.data;
  const meta = rows ?? Object.entries(q.data.user).map(([k, v], id) => ({ id, k, v }));
  const changed = draft !== null || rows !== null;
  const save = async () => {
    setBusy(true);
    setError(null);
    try {
      const user = Object.fromEntries(meta.filter((m) => m.k.trim()).map((m) => [m.k.trim(), m.v]));
      await ipc.objectUpdate(site, entry.path, { ...info, user });
      setDraft(null);
      setRows(null);
      await q.refetch();
      refreshDir(site, folderNow(side).path);
      toast("Details saved.");
    } catch (e) {
      setError(asError(e));
    } finally {
      setBusy(false);
    }
  };
  return (
    <div className="flex flex-col gap-4 border-line border-t pt-4">
      <Choice
        label="Storage class"
        value={info.storageClass && info.storageClass !== "STANDARD" ? info.storageClass : ""}
        onValue={(v) => setDraft({ ...info, storageClass: v || "STANDARD" })}
        options={storageClasses}
        className="max-w-72"
      />
      <div className="grid grid-cols-2 gap-4">
        {heads.map(([k, label, example]) => (
          <TextField
            key={k}
            label={label}
            placeholder={example}
            value={(info[k] as string | null) ?? ""}
            onValue={(v) => setDraft({ ...info, [k]: v || null })}
          />
        ))}
      </div>
      <h3 className="heading">Your own metadata</h3>
      {meta.map((m) => (
        <div key={m.id} className="flex gap-2">
          <input
            aria-label="Name"
            value={m.k}
            spellCheck={false}
            onChange={(e) => setRows(meta.map((x) => (x === m ? { ...m, k: e.target.value } : x)))}
            className={`${inputClass} max-w-48`}
          />
          <input
            aria-label={`Value of ${m.k || "new entry"}`}
            value={m.v}
            spellCheck={false}
            onChange={(e) => setRows(meta.map((x) => (x === m ? { ...m, v: e.target.value } : x)))}
            className={inputClass}
          />
          <Button className="h-8" onClick={() => setRows(meta.filter((x) => x !== m))}>
            Remove
          </Button>
        </div>
      ))}
      <Button className="self-start" icon="plus" onClick={() => setRows([...meta, { id: Date.now(), k: "", v: "" }])}>
        Add an entry
      </Button>
      {(q.data.versionId || q.data.encryption) && (
        <p className="small readable break-all text-soft">
          {q.data.encryption && `Encrypted with ${q.data.encryption}. `}
          {q.data.versionId && `Version ${q.data.versionId}.`}
        </p>
      )}
      {error && (
        <Notice tone="buoy">
          {error.message} {error.hint}
        </Notice>
      )}
      {changed && (
        <div className="flex gap-2">
          <Button look="solid" busy={busy} onClick={save}>
            Save details
          </Button>
          <Button
            onClick={() => {
              setDraft(null);
              setRows(null);
            }}
          >
            Undo changes
          </Button>
        </div>
      )}
    </div>
  );
}
