// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Waseem Anjum

import { useState } from "react";
import { Button, Check, Choice, Dialog, Notice, SecretField, Segments, TextField } from "@/components/ui";
import { reconnect, refreshSites } from "@/lib/data";
import { type AppError, asError, ipc, type Protocol, type Site, type SiteConfig } from "@/lib/ipc";
import { localPath } from "@/lib/paths";
import { activeTab, closeDialog, useStore, visit } from "@/lib/store";
import { os, words } from "@/lib/system";

export const presets: Record<
  string,
  { label: string; host: string; region: string; pathStyle: boolean; hint: string }
> = {
  aws: { label: "Amazon S3", host: "", region: "us-east-1", pathStyle: false, hint: "" },
  r2: {
    label: "Cloudflare R2",
    host: "https://ACCOUNT-ID.r2.cloudflarestorage.com",
    region: "auto",
    pathStyle: true,
    hint: "Replace ACCOUNT-ID with the account ID from your R2 overview page.",
  },
  b2: {
    label: "Backblaze B2",
    host: "https://s3.us-west-004.backblazeb2.com",
    region: "us-west-004",
    pathStyle: true,
    hint: "Use the endpoint shown next to your bucket. The access key is the keyID.",
  },
  wasabi: {
    label: "Wasabi",
    host: "https://s3.eu-central-1.wasabisys.com",
    region: "eu-central-1",
    pathStyle: true,
    hint: "Use the address of the region your bucket is in.",
  },
  minio: {
    label: "MinIO",
    host: "http://localhost:9000",
    region: "us-east-1",
    pathStyle: true,
    hint: "The API address, not the web console.",
  },
  other: { label: "Another S3 service", host: "https://", region: "us-east-1", pathStyle: true, hint: "" },
};

const fresh: SiteConfig = {
  protocol: "sftp",
  host: "",
  port: 22,
  user: "",
  auth: "password",
  keyPath: "",
  security: "explicit",
  preset: "",
  region: "",
  bucket: "",
  pathStyle: false,
  remoteDir: "",
  localDir: "",
  maxParallel: 4,
  tint: "none",
  sample: false,
};

export function SiteDialog({ site, protocol }: { site: Site | null; protocol?: Protocol }) {
  const [name, setName] = useState(site?.name ?? "");
  const [c, setC] = useState<SiteConfig>(() => {
    if (!site) return { ...fresh, protocol: protocol ?? "sftp" };
    const { id: _i, name: _n, hasSecret: _h, lastUsed: _l, ...rest } = site;
    return { ...rest, tint: rest.tint || "none" };
  });
  const [secret, setSecret] = useState("");
  const [forget, setForget] = useState(false);
  const [more, setMore] = useState(false);
  const [error, setError] = useState<AppError | null>(null);
  const [busy, setBusy] = useState(false);
  const put = (x: Partial<SiteConfig>) => setC((o) => ({ ...o, ...x }));

  const choose = (p: Protocol) => {
    const port = { sftp: 22, ftp: 21, s3: 443, webdav: 443 }[p];
    put({ protocol: p, port, host: p === "webdav" ? "https://" : "", auth: "password" });
    if (p === "s3") preset("aws");
  };
  const preset = (id: string) => {
    const p = presets[id];
    if (p) put({ preset: id, host: p.host, region: p.region, pathStyle: p.pathStyle });
  };

  const save = async (open: boolean) => {
    setBusy(true);
    setError(null);
    try {
      if (c.protocol === "sftp" && c.auth === "key" && c.keyPath && !(await ipc.keyFileExists(c.keyPath))) {
        throw {
          kind: "invalid",
          message: "There is no key file at that path.",
          hint: "Choose the file again.",
        } satisfies AppError;
      }
      const saved = await ipc.saveSite(site?.id ?? null, name, c, forget ? "" : secret || null);
      await refreshSites();
      reconnect(saved.id);
      closeDialog();
      if (open) {
        const side = useStore.getState().focus;
        const where =
          activeTab(side).site === 0 && activeTab(side === "left" ? "right" : "left").site === null
            ? side === "left"
              ? "right"
              : "left"
            : side;
        visit(where, saved.id);
        if (c.localDir) visit(where === "left" ? "right" : "left", 0, c.localDir);
      }
    } catch (e) {
      setError(asError(e));
    } finally {
      setBusy(false);
    }
  };

  const s3 = c.protocol === "s3";
  const plain = c.protocol === "ftp" && c.security === "none";
  const openHttp = (s3 || c.protocol === "webdav") && c.host.startsWith("http://");
  const secretLabel = s3
    ? "Secret access key"
    : c.auth === "key" && c.protocol === "sftp"
      ? "Passphrase of the key file"
      : "Password";
  return (
    <Dialog
      title={site ? `Edit ${site.name}` : "New site"}
      onClose={closeDialog}
      width={560}
      footer={
        <>
          <Button onClick={() => save(false)} busy={busy}>
            Save
          </Button>
          <Button look="solid" onClick={() => save(true)} busy={busy}>
            Save and connect
          </Button>
        </>
      }
    >
      <form
        className="flex flex-col gap-4"
        onSubmit={(e) => {
          e.preventDefault();
          save(true);
        }}
      >
        <Segments
          label="Protocol"
          value={c.protocol}
          onValue={choose}
          options={[
            { value: "sftp", label: "SFTP" },
            { value: "ftp", label: "FTP" },
            { value: "s3", label: "S3 storage" },
            { value: "webdav", label: "WebDAV" },
          ]}
        />
        <TextField
          label="Name"
          value={name}
          onValue={setName}
          placeholder={s3 ? "Client backups" : "Shop website"}
          hint="How it appears in Ferrybox. Optional."
        />

        {s3 ? (
          <>
            <Choice
              label="Service"
              value={c.preset || "other"}
              onValue={preset}
              options={Object.entries(presets).map(([value, p]) => ({ value, label: p.label }))}
              hint={presets[c.preset]?.hint}
            />
            {c.preset !== "aws" && <TextField label="Endpoint" value={c.host} onValue={(host) => put({ host })} />}
            <div className="grid grid-cols-2 gap-4">
              <TextField label="Region" value={c.region} onValue={(region) => put({ region })} />
              <TextField
                label="Bucket"
                value={c.bucket}
                onValue={(bucket) => put({ bucket })}
                hint="Leave empty to see all buckets."
              />
            </div>
            <TextField label="Access key" value={c.user} onValue={(user) => put({ user })} />
          </>
        ) : c.protocol === "webdav" ? (
          <>
            <TextField
              label="Address"
              value={c.host}
              onValue={(host) => put({ host })}
              hint="For example https://cloud.example.com/remote.php/dav/files/me"
            />
            <TextField label="User name" value={c.user} onValue={(user) => put({ user })} />
          </>
        ) : (
          <>
            <div className="grid grid-cols-[1fr_96px] gap-4">
              <TextField
                label="Server"
                value={c.host}
                onValue={(host) => put({ host })}
                placeholder="files.example.com"
                autoFocus={!site}
              />
              <TextField
                label="Port"
                inputMode="numeric"
                value={String(c.port || "")}
                onValue={(p) => put({ port: Math.min(65535, Number(p.replace(/\D/g, "")) || 0) })}
              />
            </div>
            <TextField label="User name" value={c.user} onValue={(user) => put({ user })} />
          </>
        )}

        {c.protocol === "ftp" && (
          <Choice
            label="Encryption"
            value={c.security}
            onValue={(security) =>
              put({ security, port: security === "implicit" ? 990 : c.port === 990 ? 21 : c.port })
            }
            options={[
              { value: "explicit", label: "TLS", hint: "FTPS, started with AUTH TLS. The usual choice." },
              { value: "implicit", label: "TLS from the start", hint: "Older FTPS servers, usually port 990." },
              { value: "none", label: "None", hint: "Plain FTP. Anyone on the way can read everything." },
            ]}
          />
        )}
        {plain && (
          <Notice tone="flag">
            Your password and files travel unencrypted. Use this only when the server offers nothing else.
          </Notice>
        )}
        {openHttp && !/\/\/(localhost|127\.0\.0\.1)/.test(c.host) && (
          <Notice tone="flag">This address is not encrypted. Use https:// if the server supports it.</Notice>
        )}

        {c.protocol === "sftp" && (
          <Segments
            label="Sign in with"
            value={c.auth}
            onValue={(auth) => put({ auth })}
            options={[
              { value: "password", label: "Password" },
              { value: "key", label: "Key file" },
              { value: "agent", label: "SSH agent" },
            ]}
          />
        )}
        {c.protocol === "sftp" && c.auth === "key" && (
          <TextField
            label="Key file"
            value={localPath(c.keyPath)}
            onValue={(keyPath) => put({ keyPath })}
            hint="OpenSSH, PEM and PuTTY keys work. Ferrybox reads the file when it connects and never copies it."
            end={
              <Button
                className="h-8"
                onClick={async () => {
                  const p = await ipc.pickPath("key");
                  if (p) put({ keyPath: p });
                }}
              >
                Browse
              </Button>
            }
          />
        )}
        {c.protocol === "sftp" && c.auth === "agent" ? (
          <p className="text-soft">
            {os === "windows"
              ? "Uses keys held by the Windows OpenSSH agent or Pageant."
              : "Uses keys held by your SSH agent."}
          </p>
        ) : (
          <SecretField
            label={secretLabel}
            value={secret}
            onValue={setSecret}
            disabled={forget}
            placeholder={site?.hasSecret ? "Saved. Type to replace it." : ""}
            hint={site?.hasSecret ? undefined : `Kept in ${words.vault}. Leave empty to be asked each time.`}
          />
        )}
        {site?.hasSecret && (
          <Check checked={forget} onChange={setForget}>
            Forget the saved one
          </Check>
        )}

        <button
          type="button"
          className="flex items-center gap-1 self-start rounded-[4px] font-medium text-water"
          aria-expanded={more}
          onClick={() => setMore(!more)}
        >
          {more ? "Fewer options" : "More options"}
        </button>
        {more && (
          <>
            <TextField
              label="Start folder on the server"
              value={c.remoteDir}
              onValue={(remoteDir) => put({ remoteDir })}
              placeholder="/srv/www"
            />
            <TextField
              label={`Start folder on ${words.thisOne}`}
              value={c.localDir}
              onValue={(localDir) => put({ localDir })}
              end={
                <Button
                  className="h-8"
                  onClick={async () => {
                    const p = await ipc.pickPath("folder");
                    if (p) put({ localDir: p });
                  }}
                >
                  Browse
                </Button>
              }
            />
            <div className="grid grid-cols-2 gap-4">
              <Choice
                label="Mark this site"
                value={c.tint || "none"}
                onValue={(tint) => put({ tint })}
                options={[
                  { value: "none", label: "No mark" },
                  { value: "care", label: "Take care" },
                  { value: "stop", label: "Live site" },
                ]}
                hint="Shows a reminder above its files."
              />
              <TextField
                label="Transfers at once"
                inputMode="numeric"
                value={String(c.maxParallel || "")}
                onValue={(v) => put({ maxParallel: Math.min(10, Number(v.replace(/\D/g, "")) || 0) })}
                hint="Lower it if the server drops connections."
              />
            </div>
            {s3 && (
              <Check
                checked={c.pathStyle}
                onChange={(pathStyle) => put({ pathStyle })}
                hint="Needed by most services other than Amazon."
              >
                Put the bucket name in the path
              </Check>
            )}
          </>
        )}
        {error && (
          <Notice tone="buoy">
            {error.message} {error.hint}
          </Notice>
        )}
        <button type="submit" hidden />
      </form>
    </Dialog>
  );
}
