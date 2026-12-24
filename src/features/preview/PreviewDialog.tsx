// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Waseem Anjum

import { useQuery } from "@tanstack/react-query";
import { useEffect, useMemo, useState } from "react";
import { Button, Dialog, IconButton, Notice } from "@/components/ui";
import { folderNow } from "@/lib/data";
import { isDir } from "@/lib/entries";
import { bytes, fullDate } from "@/lib/format";
import { asError, ipc, LOCAL } from "@/lib/ipc";
import { base } from "@/lib/paths";
import { closeDialog, type Side, setUi, useStore } from "@/lib/store";
import { words } from "@/lib/system";
import { edit } from "../commands/actions";

const languages: Record<string, string> = {
  js: "javascript",
  mjs: "javascript",
  cjs: "javascript",
  jsx: "javascript",
  ts: "typescript",
  tsx: "typescript",
  html: "xml",
  htm: "xml",
  xml: "xml",
  svg: "xml",
  vue: "xml",
  svelte: "xml",
  css: "css",
  scss: "scss",
  less: "less",
  json: "json",
  map: "json",
  md: "markdown",
  php: "php",
  py: "python",
  rb: "ruby",
  go: "go",
  rs: "rust",
  java: "java",
  cs: "csharp",
  c: "c",
  h: "c",
  cpp: "cpp",
  sh: "bash",
  bash: "bash",
  sql: "sql",
  yml: "yaml",
  yaml: "yaml",
  ini: "ini",
  toml: "ini",
  conf: "ini",
  env: "ini",
  diff: "diff",
  patch: "diff",
};

function Code({ name, text }: { name: string; text: string }) {
  const language = languages[name.split(".").pop()?.toLowerCase() ?? ""];
  const colored = useQuery({
    queryKey: ["code", name, text],
    enabled: !!language && text.length < 200_000,
    gcTime: 0,
    queryFn: async () =>
      (await import("highlight.js/lib/common")).default.highlight(text, { language: language as string }).value,
  });
  const lines = useMemo(
    () =>
      text
        .split("\n")
        .map((_, i) => i + 1)
        .join("\n"),
    [text],
  );
  const look = "whitespace-pre font-mono text-[12.5px] leading-[19px]";
  return (
    <div className="code flex min-h-0 flex-1 overflow-auto rounded-[6px] border border-line bg-deck">
      <pre
        aria-hidden="true"
        className={`sticky left-0 select-none border-line border-r bg-deck px-2.5 py-2 text-right text-soft ${look}`}
      >
        {lines}
      </pre>
      {colored.data ? (
        // biome-ignore lint/security/noDangerouslySetInnerHtml: highlight.js escapes the text and only adds its own spans
        <pre className={`readable px-3 py-2 ${look}`} dangerouslySetInnerHTML={{ __html: colored.data }} />
      ) : (
        <pre className={`readable px-3 py-2 ${look}`}>{text}</pre>
      )}
    </div>
  );
}

export function PreviewDialog({ side, path }: { side: Side; path: string }) {
  const f = folderNow(side);
  const site = f.tab.site ?? LOCAL;
  const files = f.rows.filter((e) => !isDir(e));
  const at = files.findIndex((e) => e.path === path);
  const e = files[at];
  const name = base(path);
  const [broken, setBroken] = useState(false);
  const q = useQuery({
    queryKey: ["preview", site, path, e?.mtime, e?.size],
    queryFn: () => ipc.previewOpen(site, path),
    gcTime: 0,
    staleTime: Number.POSITIVE_INFINITY,
  });
  const token = q.data?.token;
  useEffect(() => {
    setBroken(false);
    return () => {
      if (token) ipc.previewClose(token).catch(() => {});
    };
  }, [token]);
  const step = (by: number) => {
    const n = files[at + by];
    if (!n) return;
    setUi(f.tab.id, { selected: new Set([n.path]), cursor: n.path, anchor: n.path });
    useStore.setState({ dialog: { type: "preview", side, path: n.path } });
  };
  // biome-ignore lint/correctness/useExhaustiveDependencies: follows the file on show
  useEffect(() => {
    const on = (ev: KeyboardEvent) => {
      if (ev.target instanceof HTMLMediaElement) return;
      if (ev.key === "ArrowRight") step(1);
      if (ev.key === "ArrowLeft") step(-1);
      if (ev.key === " " && !(ev.target instanceof HTMLButtonElement)) {
        ev.preventDefault();
        closeDialog();
      }
    };
    window.addEventListener("keydown", on);
    return () => window.removeEventListener("keydown", on);
  }, [path, at]);
  const p = q.data;
  return (
    <Dialog
      title={name}
      onClose={closeDialog}
      width={980}
      tall
      footer={
        <>
          <span className="small mr-auto text-soft">
            {[bytes(e?.size ?? p?.size), e?.mtime ? fullDate(e.mtime) : ""].filter(Boolean).join(", ")}
            {p?.truncated && ". Showing the first 256 KB"}
          </span>
          <IconButton icon="back" label="Previous file" keys="Left" disabled={at <= 0} onClick={() => step(-1)} />
          <IconButton
            icon="forward"
            label="Next file"
            keys="Right"
            disabled={at < 0 || at >= files.length - 1}
            onClick={() => step(1)}
          />
          <Button
            icon="edit"
            onClick={() => {
              closeDialog();
              edit(side, e);
            }}
            disabled={!e}
          >
            Edit
          </Button>
        </>
      }
    >
      {q.error ? (
        <Notice tone="buoy">{asError(q.error).message}</Notice>
      ) : !p ? (
        <p className="text-soft" role="status">
          Opening…
        </p>
      ) : broken ? (
        <Notice tone="flag">
          This file is damaged, or in a format {words.system} cannot show here. Use Edit to open it in another program.
        </Notice>
      ) : p.kind === "image" && p.url ? (
        <div className="checks flex min-h-0 flex-1 items-center justify-center overflow-hidden rounded-[6px]">
          <img
            src={p.url}
            alt={name}
            onError={() => setBroken(true)}
            className="max-h-full max-w-full object-contain"
          />
        </div>
      ) : p.kind === "video" && p.url ? (
        // biome-ignore lint/a11y/useMediaCaption: the user's own file, there are no captions to offer
        <video
          src={p.url}
          controls
          onError={() => setBroken(true)}
          className="min-h-0 w-full flex-1 rounded-[6px] bg-quay"
        />
      ) : p.kind === "audio" && p.url ? (
        // biome-ignore lint/a11y/useMediaCaption: as above
        <audio src={p.url} controls onError={() => setBroken(true)} className="w-full" />
      ) : p.kind === "text" ? (
        p.text ? (
          <Code name={name} text={p.text} />
        ) : (
          <p className="text-soft">This file is empty.</p>
        )
      ) : (
        <Notice tone="plain" icon="file">
          {p.kind === "tooLarge"
            ? `This image is larger than 64 MB. Copy it to ${words.thisOne} to look at it.`
            : "There is no preview for this kind of file."}
        </Notice>
      )}
    </Dialog>
  );
}
