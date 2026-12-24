// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Waseem Anjum
import { Tooltip } from "@base-ui/react/tooltip";
import { listen } from "@tauri-apps/api/event";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { useEffect } from "react";
import { Button, Dialog, IconButton } from "@/components/ui";
import { reconnect, refreshDir, siteName } from "@/lib/data";
import { enterPane } from "@/lib/focus";
import { type AppError, ipc } from "@/lib/ipc";
import { closeDialog, dropToast, openDialog, report, useStore } from "@/lib/store";
import { command, onKey } from "../commands/commands";
import { Palette } from "../commands/Palette";
import { Shortcuts } from "../commands/Shortcuts";
import {
  ConfirmDialog,
  CopyWithDialog,
  DeleteDialog,
  DetailsDialog,
  ModeDialog,
  NameDialog,
  ShareDialog,
} from "../files/dialogs";
import { LogbookDialog } from "../log/LogbookDialog";
import { fromOutside, useDrag } from "../panes/drag";
import { PaneView } from "../panes/PaneView";
import { PreviewDialog } from "../preview/PreviewDialog";
import { ConflictDialog } from "../queue/ConflictDialog";
import { Manifest } from "../queue/Manifest";
import { Strip } from "../queue/Strip";
import { SettingsDialog } from "../settings/SettingsDialog";
import { AccessProblem } from "../sites/AccessProblem";
import { ImportDialog } from "../sites/ImportDialog";
import { SiteDialog } from "../sites/SiteDialog";
import { RoutesDialog } from "../sync/RoutesDialog";
import { SyncDialog } from "../sync/SyncDialog";
import { TitleBar } from "./TitleBar";

const dark = matchMedia("(prefers-color-scheme: dark)");

function useTheme() {
  const theme = useStore((s) => s.settings.theme);
  useEffect(() => {
    const apply = () => {
      const on = theme === "dark" || (theme !== "light" && dark.matches);
      document.documentElement.dataset.theme = on ? "dark" : "light";
    };
    apply();
    getCurrentWindow()
      .setTheme(theme === "system" ? null : theme)
      .catch(() => {});
    dark.addEventListener("change", apply);
    return () => dark.removeEventListener("change", apply);
  }, [theme]);
}

export function App() {
  useTheme();
  const split = useStore((s) => s.split);
  const manifest = useStore((s) => s.manifest.open);
  const carrying = useDrag((d) => d.carrying !== null);
  const dialog = useStore((s) => s.dialog !== null);

  useEffect(() => {
    if (dialog) return;
    const t = setTimeout(() => {
      const { focus, dialog: now } = useStore.getState();
      if (!now && (!document.activeElement || document.activeElement === document.body)) {
        enterPane(focus);
      }
    }, 30);
    return () => clearTimeout(t);
  }, [dialog]);

  useEffect(() => {
    ipc
      .subscribe((e) => {
        if (e.type === "edits") useStore.setState({ edits: e.data });
        else {
          const t = e.data;
          useStore.setState((s) => ({ tick: t, jobsVersion: t.changed ? s.jobsVersion + 1 : s.jobsVersion }));
          for (const [site, path] of t.touched) refreshDir(site, path);
        }
      })
      .catch(report);
    window.addEventListener("keydown", onKey);
    const offs = [
      getCurrentWebview().onDragDropEvent((e) => fromOutside(e.payload)),
      listen("close-asked", () =>
        openDialog({
          type: "confirm",
          title: "Close while files are moving?",
          text: "Ferrybox saves how far each transfer got and can carry on next time.",
          action: "Close Ferrybox",
          run: () => ipc.answerClose(true),
          cancel: () => ipc.answerClose(false),
        }),
      ),
    ];
    return () => {
      window.removeEventListener("keydown", onKey);
      for (const o of offs) o.then((f) => f());
    };
  }, []);

  return (
    <Tooltip.Provider delay={500}>
      <div className="flex h-full flex-col">
        <TitleBar />
        <main className="flex min-h-0 flex-1" style={carrying ? { cursor: "grabbing" } : undefined}>
          <div className="min-w-0" style={{ width: `calc(${split * 100}% - 17px)` }}>
            <PaneView side="left" />
          </div>
          <Gutter />
          <div className="min-w-0 flex-1">
            <PaneView side="right" />
          </div>
        </main>
        <Strip />
        {manifest && <Manifest />}
      </div>
      <Carried />
      <CurrentDialog />
      <Toasts />
    </Tooltip.Provider>
  );
}

function Gutter() {
  const focus = useStore((s) => s.focus);
  const split = useStore((s) => s.split);
  const set = (v: number) => useStore.setState({ split: Math.max(0.22, Math.min(0.78, v)) });
  const copy = command("copy");
  return (
    // biome-ignore lint/a11y/noStaticElementInteractions: the separator inside takes the keyboard
    <div
      className="relative flex w-8.5 shrink-0 cursor-col-resize flex-col items-center gap-1 bg-quay pt-16"
      onPointerDown={(e) => {
        if (e.button !== 0 || (e.target as HTMLElement).closest("button")) return;
        const el = e.currentTarget;
        el.setPointerCapture(e.pointerId);
        const move = (m: PointerEvent) => set(m.clientX / window.innerWidth);
        el.addEventListener("pointermove", move);
        el.addEventListener("lostpointercapture", () => el.removeEventListener("pointermove", move), { once: true });
      }}
      onDoubleClick={(e) => !(e.target as HTMLElement).closest("button") && set(0.5)}
    >
      <IconButton
        icon={focus === "left" ? "toRight" : "toLeft"}
        label={focus === "left" ? "Copy selection to the right" : "Copy selection to the left"}
        keys={copy.keys}
        className="bg-deck"
        onClick={() => copy.when?.() && copy.run()}
      />
      <div
        role="separator"
        aria-label="Width of the panes"
        aria-orientation="vertical"
        aria-valuenow={Math.round(split * 100)}
        aria-valuemin={22}
        aria-valuemax={78}
        tabIndex={0}
        className="mt-1 h-10 w-1 rounded-full bg-line"
        onKeyDown={(e) => {
          if (e.key === "ArrowLeft") set(split - 0.02);
          if (e.key === "ArrowRight") set(split + 0.02);
        }}
      />
    </div>
  );
}

function Carried() {
  const { carrying, x, y, text, over } = useDrag();
  if (!carrying || !text) return null;
  return (
    <div
      className={`manifest float pointer-events-none fixed top-0 left-0 z-50 max-w-80 truncate rounded-[3px] px-2.5 py-1 ${over ? "font-semibold" : "text-soft"}`}
      style={{
        transform: `translate(${Math.min(x + 14, window.innerWidth - 330)}px, ${y + 12}px)`,
        transition: "none",
      }}
    >
      {text}
    </div>
  );
}

function AccessDialog({ site, error }: { site: number; error: AppError }) {
  return (
    <Dialog title={`Transfers with ${siteName(site)} are waiting`} onClose={closeDialog} width={560}>
      <AccessProblem
        site={site}
        error={error}
        onSolved={async () => {
          await ipc.connect(site);
          await reconnect(site);
          closeDialog();
        }}
      />
    </Dialog>
  );
}

function CurrentDialog() {
  const d = useStore((s) => s.dialog);
  if (!d) return null;
  switch (d.type) {
    case "site":
      return <SiteDialog site={d.site} protocol={d.protocol} />;
    case "import":
      return <ImportDialog />;
    case "settings":
      return <SettingsDialog page={d.page} />;
    case "shortcuts":
      return <Shortcuts />;
    case "palette":
      return <Palette />;
    case "access":
      return <AccessDialog site={d.site} error={d.error} />;
    case "name":
      return <NameDialog {...d} />;
    case "confirm":
      return <ConfirmDialog {...d} />;
    case "delete":
      return <DeleteDialog {...d} />;
    case "mode":
      return <ModeDialog {...d} />;
    case "details":
      return <DetailsDialog {...d} />;
    case "share":
      return <ShareDialog {...d} />;
    case "copyWith":
      return <CopyWithDialog {...d} />;
    case "preview":
      return <PreviewDialog side={d.side} path={d.path} />;
    case "conflicts":
      return <ConflictDialog />;
    case "sync":
      return <SyncDialog route={d.route} />;
    case "routes":
      return <RoutesDialog />;
    case "logbook":
      return <LogbookDialog trip={d.trip} />;
  }
}

function Toasts() {
  const toasts = useStore((s) => s.toasts);
  return (
    <section
      aria-label="Messages"
      aria-live="polite"
      className="pointer-events-none fixed bottom-20 left-4 z-50 flex w-90 flex-col items-start gap-2"
    >
      {toasts.map((t) => (
        <div
          key={t.id}
          role={t.tone === "buoy" ? "alert" : undefined}
          className="float pointer-events-auto flex max-w-full items-start gap-2 rounded-[8px] py-2 pr-1.5 pl-3.5"
        >
          <div className="readable min-w-0 py-1 break-words">
            <p className={t.tone === "buoy" ? "font-semibold text-buoy" : ""}>{t.text}</p>
            {t.hint && <p className="text-soft">{t.hint}</p>}
          </div>
          {t.action && (
            <Button
              look="quiet"
              className="font-semibold text-water"
              onClick={() => {
                t.action?.run();
                dropToast(t.id);
              }}
            >
              {t.action.label}
            </Button>
          )}
          <IconButton icon="close" label="Dismiss" onClick={() => dropToast(t.id)} />
        </div>
      ))}
    </section>
  );
}
