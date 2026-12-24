// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Waseem Anjum

import { Menu } from "@base-ui/react/menu";
import { listen } from "@tauri-apps/api/event";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { useEffect, useRef, useState } from "react";
import { cx, IconButton, Keys, menuItem, menuLine, menuPopup, Tip } from "@/components/ui";
import { Icon, Mark } from "@/components/ui/icons";
import { ipc } from "@/lib/ipc";
import { useStore } from "@/lib/store";
import { os } from "@/lib/system";
import { command } from "../commands/commands";
import { Edits } from "../edit/Edits";

const win = getCurrentWindow();

export function TitleBar() {
  return (
    <header
      data-tauri-drag-region
      className={cx(
        "flex h-9 shrink-0 items-center gap-1 bg-quay",
        // Room for the three buttons macOS draws itself.
        os === "mac" ? "pr-2 pl-20" : "pl-3",
      )}
    >
      <div className="pointer-events-none mr-2 flex items-center gap-2">
        <Mark />
        <span className="heading">Ferrybox</span>
      </div>
      <Bar id="newSite" text="New site" tip="Add a server or storage account" />
      <Bar id="sync" text="Compare" tip="Compare the two folders and sync them" />
      <Bar id="routes" text="Routes" tip="Folder pairs you sync again and again" />
      <Bar id="logbook" text="Logbook" tip="See what changed, and undo it" />
      <Edits />
      <div data-tauri-drag-region className="h-full flex-1" />
      <button
        type="button"
        onClick={command("palette").run}
        className="flex h-6.5 w-52 items-center gap-2 rounded-[5px] border border-line bg-deck px-2 text-soft hover:border-edge hover:text-ink"
      >
        <Icon name="search" size={14} />
        <span className="flex-1 text-left">Search</span>
        <Keys text="Ctrl+K" />
      </button>
      <div data-tauri-drag-region className="h-full flex-1" />
      <AppMenu />
      {os !== "mac" && <WindowButtons />}
    </header>
  );
}

function WindowButtons() {
  const snaps = useStore((s) => s.start?.snapLayouts ?? false);
  const [max, setMax] = useState(false);
  const [hover, setHover] = useState(false);
  const button = useRef<HTMLButtonElement>(null);

  useEffect(() => {
    // Windows 11 shows its snap menu only over a spot it knows as the maximise button.
    const place = () => {
      win
        .isMaximized()
        .then(setMax)
        .catch(() => {});
      const r = button.current?.getBoundingClientRect();
      if (!r || !snaps) return;
      const k = devicePixelRatio;
      ipc
        .snapRect(Math.round(r.x * k), Math.round(r.y * k), Math.round(r.width * k), Math.round(r.height * k))
        .catch(() => {});
    };
    place();
    window.addEventListener("resize", place);
    const off = listen<boolean>("max-hover", (e) => setHover(e.payload));
    return () => {
      window.removeEventListener("resize", place);
      off.then((f) => f());
    };
  }, [snaps]);

  const control = "flex h-9 w-11.5 items-center justify-center text-soft hover:text-ink";
  return (
    <div className="ml-1 flex">
      <button
        type="button"
        tabIndex={-1}
        aria-label="Minimise"
        className={cx(control, "hover:bg-hover")}
        onClick={() => win.minimize()}
      >
        <Icon name="minimize" />
      </button>
      <button
        ref={button}
        type="button"
        tabIndex={-1}
        aria-label={max ? "Restore" : "Maximise"}
        className={cx(control, "hover:bg-hover", hover && "bg-hover text-ink")}
        onClick={() => win.toggleMaximize()}
      >
        <Icon name={max ? "restore" : "maximize"} />
      </button>
      <button
        type="button"
        tabIndex={-1}
        aria-label="Close"
        className={cx(control, "hover:bg-[#c42b1c] hover:text-[#fff]")}
        onClick={() => win.close()}
      >
        <Icon name="close" />
      </button>
    </div>
  );
}

function Bar({ id, text, tip }: { id: string; text: string; tip: string }) {
  const c = command(id);
  // Re-render when a pane changes, because that decides what is possible.
  useStore((s) => s.panes);
  return (
    <Tip label={tip} keys={c.keys}>
      <button
        type="button"
        disabled={c.when && !c.when()}
        onClick={c.run}
        className="flex h-7 items-center gap-1.5 rounded-[5px] px-2 hover:bg-hover disabled:opacity-45 disabled:hover:bg-transparent"
      >
        {c.icon && <Icon name={c.icon} className="text-soft" />}
        {text}
      </button>
    </Tip>
  );
}

function AppMenu() {
  return (
    <Menu.Root>
      <Menu.Trigger render={<IconButton icon="more" label="Menu" />} />
      <Menu.Portal>
        <Menu.Positioner className="z-50" sideOffset={4} align="end">
          <Menu.Popup className={menuPopup}>
            {[
              ["import", "practice"],
              ["hidden", "manifest"],
              ["settings", "shortcuts"],
            ].map((g, i) => (
              <div key={g[0]}>
                {i > 0 && <div className={menuLine} />}
                {g.map(command).map((c) => (
                  <Menu.Item key={c.id} className={menuItem} onClick={() => setTimeout(c.run)}>
                    <span className="flex-1">{c.title}</span>
                    {c.keys && <Keys text={c.keys} />}
                  </Menu.Item>
                ))}
              </div>
            ))}
          </Menu.Popup>
        </Menu.Positioner>
      </Menu.Portal>
    </Menu.Root>
  );
}
