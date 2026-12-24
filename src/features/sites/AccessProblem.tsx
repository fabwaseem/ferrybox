// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Waseem Anjum

import { useState } from "react";
import { Button, Check, Notice, SecretField, TextField } from "@/components/ui";
import { Icon } from "@/components/ui/icons";
import { siteName, siteOf } from "@/lib/data";
import { sameFingerprint } from "@/lib/format";
import { type AppError, asError, ipc, LOCAL } from "@/lib/ipc";
import { parent } from "@/lib/paths";
import { closeTab, go, openDialog, type Side, useStore } from "@/lib/store";
import { words } from "@/lib/system";

const solvable = ["needPassword", "authFailed", "hostKeyUnknown", "hostKeyChanged", "certUntrusted"];
/** The user can get past this without leaving what they are doing. */
export const canSolve = (e: AppError | null, site: number) => !!e && site !== LOCAL && solvable.includes(e.kind);

/**
 * Everything that can stand between the user and a site, with the way past it.
 * Shown inside the pane, and in a dialog when only the queue is affected.
 */
export function AccessProblem({
  site,
  error,
  onSolved,
  path,
  side,
}: {
  site: number;
  error: AppError;
  onSolved: () => unknown;
  path?: string;
  side?: Side;
}) {
  const [problem, setProblem] = useState<AppError | null>(null);
  const [busy, setBusy] = useState(false);
  const run = async (f: () => Promise<unknown>) => {
    setBusy(true);
    setProblem(null);
    try {
      await f();
      await onSolved();
    } catch (e) {
      setProblem(asError(e));
    } finally {
      setBusy(false);
    }
  };
  const name = siteName(site);
  const again = (
    <Button look="solid" busy={busy} onClick={() => run(async () => {})}>
      Try again
    </Button>
  );
  const settings = site !== LOCAL && !siteOf(site)?.sample && (
    <Button onClick={() => openDialog({ type: "site", site: siteOf(site) ?? null })}>Site settings</Button>
  );
  const note = problem && (
    <Notice tone="buoy">
      {problem.message} {problem.hint}
    </Notice>
  );

  if (error.kind === "needPassword") {
    return <Unlock site={site} error={error} busy={busy} run={run} note={note} />;
  }
  if (error.kind === "hostKeyUnknown" || error.kind === "hostKeyChanged" || error.kind === "certUntrusted") {
    return <Identity site={site} error={error} busy={busy} run={run} note={note} />;
  }
  if (error.kind === "authFailed") {
    return (
      <div className="flex max-w-[62ch] flex-col gap-4">
        <Head title={`${name} did not let you in`} error={error} />
        {siteOf(site)?.auth === "password" || siteOf(site)?.protocol !== "sftp" ? (
          <Unlock site={site} error={error} busy={busy} run={run} note={note} bare />
        ) : (
          <div className="flex gap-2">
            {again}
            {settings}
          </div>
        )}
      </div>
    );
  }
  const folder =
    (error.kind === "notFound" || error.kind === "permissionDenied" || error.kind === "invalid") &&
    path &&
    path !== "/" &&
    side;
  return (
    <div className="flex max-w-[62ch] flex-col gap-4">
      <Head title={folder ? "This folder cannot be opened" : `No connection to ${name}`} error={error} />
      {note}
      <div className="flex flex-wrap gap-2">
        {again}
        {folder && <Button onClick={() => go(side, parent(path))}>Go up one folder</Button>}
        {!folder && settings}
        {side && <Button onClick={() => closeTab(side, useStore.getState().panes[side].active)}>Close tab</Button>}
      </div>
    </div>
  );
}

function Head({ title, error }: { title: string; error: AppError }) {
  return (
    <div className="readable flex flex-col gap-1" role="alert">
      <h2 className="title">{title}</h2>
      <p>{error.message}</p>
      {error.hint && <p className="text-soft">{error.hint}</p>}
    </div>
  );
}

interface Part {
  site: number;
  error: AppError;
  busy: boolean;
  run: (f: () => Promise<unknown>) => void;
  note: React.ReactNode;
}

function Unlock({ site, error, busy, run, note, bare }: Part & { bare?: boolean }) {
  const [secret, setSecret] = useState("");
  const [keep, setKeep] = useState(true);
  const what = (error.data?.what as string) ?? (siteOf(site)?.protocol === "s3" ? "secret" : "password");
  const label = { secret: "Secret access key", passphrase: "Passphrase of the key file" }[what] ?? "Password";
  return (
    <form
      className="flex max-w-80 flex-col gap-4"
      onSubmit={(e) => {
        e.preventDefault();
        run(() => ipc.unlock(site, secret, keep));
      }}
    >
      {!bare && <Head title={siteName(site)} error={error} />}
      <SecretField label={label} value={secret} onValue={setSecret} autoFocus={!bare} />
      <Check checked={keep} onChange={setKeep} hint={`Stored in ${words.vault}.`}>
        Remember it on {words.thisOne}
      </Check>
      {note}
      <div className="flex gap-2">
        <Button type="submit" look="solid" busy={busy} disabled={!secret}>
          Connect
        </Button>
        {!siteOf(site)?.sample && (
          <Button onClick={() => openDialog({ type: "site", site: siteOf(site) ?? null })}>Site settings</Button>
        )}
      </div>
    </form>
  );
}

function Identity({ site, error, busy, run, note }: Part) {
  const d = (error.data ?? {}) as {
    host?: string;
    algorithm?: string;
    fingerprint?: string;
    previous?: string;
    reason?: string;
  };
  const changed = error.kind === "hostKeyChanged" || !!d.previous;
  const [sure, setSure] = useState(false);
  const cert = error.kind === "certUntrusted";
  // S3 and WebDAV certificates are judged by the system and cannot be accepted here.
  const fingerprint = d.fingerprint;
  return (
    <div className="flex max-w-[66ch] flex-col gap-4">
      <Head
        title={
          changed
            ? `Stop: ${d.host} looks different`
            : cert
              ? `Is this really ${d.host ?? siteName(site)}?`
              : `First visit to ${d.host}`
        }
        // The box below says it in full.
        error={changed ? { ...error, hint: undefined } : error}
      />
      {changed && (
        <div className="readable flex gap-3 rounded-[6px] border border-buoy p-3">
          <Icon name="warning" className="mt-0.5 shrink-0 text-buoy" />
          <div className="flex flex-col gap-1.5">
            <p>
              <strong>It may be harmless.</strong> The server was reinstalled, moved, or given a new{" "}
              {cert ? "certificate" : "key"}.
            </p>
            <p>
              <strong>It may be an attack.</strong> Someone between you and the server could read your password and
              files.
            </p>
            <p>Ask the owner of the server before you continue.</p>
            <p className="text-soft">Ferrybox stopped before signing in. No password or file has been sent.</p>
          </div>
        </div>
      )}
      {fingerprint && (
        <dl className="readable grid grid-cols-[auto_1fr] gap-x-4 gap-y-1.5 rounded-[6px] bg-quay p-3">
          {d.algorithm && (
            <>
              <dt className="text-soft">Key type</dt>
              <dd>{d.algorithm}</dd>
            </>
          )}
          {d.previous && (
            <>
              <dt className="text-soft">Before</dt>
              <dd className="manifest break-all">{d.previous}</dd>
            </>
          )}
          <dt className="text-soft">{changed ? "Now" : "Fingerprint"}</dt>
          <dd className="manifest break-all font-semibold">{fingerprint}</dd>
        </dl>
      )}
      {fingerprint && <Compare fingerprint={fingerprint} algorithm={cert ? undefined : d.algorithm} />}
      {changed && (
        <Check checked={sure} onChange={setSure}>
          I checked with the owner of the server, and the change is expected
        </Check>
      )}
      {note}
      <div className="flex gap-2">
        {fingerprint && (
          <Button
            look={changed ? "danger" : "solid"}
            busy={busy}
            disabled={changed && !sure}
            onClick={() => run(() => ipc.trust(site, fingerprint))}
          >
            {changed ? "Trust the new identity" : "Trust and connect"}
          </Button>
        )}
        <Button onClick={() => run(async () => {})} busy={busy}>
          Try again
        </Button>
      </div>
    </div>
  );
}

/** Comparing 43 characters by eye goes wrong, so Ferrybox does it. */
function Compare({ fingerprint, algorithm }: { fingerprint: string; algorithm?: string }) {
  const [given, setGiven] = useState("");
  const same = sameFingerprint(given, fingerprint);
  const file = /ed25519/.test(algorithm ?? "") ? "ed25519" : /ecdsa/.test(algorithm ?? "") ? "ecdsa" : "rsa";
  return (
    <div className="flex flex-col gap-1.5">
      <TextField
        label="Compare with the fingerprint your host gave you"
        value={given}
        onValue={setGiven}
        placeholder="Paste it here"
        hint={
          algorithm
            ? `Your host's help pages list it. On the server itself: ssh-keygen -lf /etc/ssh/ssh_host_${file}_key.pub`
            : "Your host can tell you the SHA-256 fingerprint of its certificate."
        }
      />
      {given.trim() && (
        <p role="status" className={same ? "flex gap-1.5 text-kelp" : "flex gap-1.5 text-buoy"}>
          <Icon name={same ? "check" : "warning"} className="mt-0.5 shrink-0" />
          {same ? "They match. This is the right server." : "They do not match. Do not connect."}
        </p>
      )}
    </div>
  );
}
