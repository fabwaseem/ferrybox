# Architecture

Ferrybox is a [Tauri 2](https://v2.tauri.app/) app. The window is React and TypeScript. Everything that touches files, the
network, the database or the keychain is Rust. The window may only listen to events, and move, minimise, maximise and close itself; it
reaches the rest through Ferrybox's own commands.

```
src/                     the window
  features/              one folder per part: panes, queue, sync, log, sites, settings ...
  components/ui/         buttons, dialogs, fields, icons
  lib/ipc.ts             every command and its types
  lib/system.ts          words, keys and paths that differ between systems
src-tauri/src/
  commands/              what the window can call; checks the input
  core/remote/           one file per protocol, all behind the Remote trait
  core/engine.rs         copies one file safely
  core/queue.rs          the list of transfers, and deliveries
  core/logbook.rs        old versions, undo, routes
  core/sync.rs           compares two folders
  core/preflight.rs      links, capital letters and private files
  core/sites.rs          saved sites, connections, the keychain
  db/                    SQLite and its migrations
  platform/              everything that belongs to one operating system
```

## One interface for every server

`Remote` in `core/remote/mod.rs` has list, stat, read, write, rename and so on, and `Caps` says what a server can do. This
computer is a `Remote` too, so a copy from server to server works like any other. Paths are always absolute and use `/`. On
Windows local ones look like `C:/work`.

## Copying one file

Data goes to `.name.<tag>.ferrypart` next to the target. Only a complete file of the right size, and optionally the same
content, is renamed over the target. Servers that cannot replace in one step keep the old file as `.ferryold` until the new
one is in place, and an interrupted swap is repaired on the next start.

Before continuing, Ferrybox checks that the source is unchanged and that the last 64 KB already sent match. Data the server
holds but never confirmed is read back and kept only as far as it equals the source. S3 uses multipart uploads, which appear
only when complete.

## The queue

Every transfer is a row in SQLite, written before work begins, so a crash loses nothing that was promised. Network faults
are tried again with growing pauses, for as long as there is progress.

## Deliveries

1. **Loading.** All files are staged next to their targets, read back and compared. Old versions are saved.
2. **Check.** If a target changed since the comparison, nothing goes live.
3. **Switching.** The plan is written down first, then files are renamed, pages last, then deletions. A crash here is
   finished on the next start.
4. **Afterwards.** The page is opened again, and the Logbook records checksums.

## Adding things

- **A protocol:** implement `Remote`, add it to `Connector` in `core/sites.rs`, and run the tests in `tests/transfers.rs`
  against it.
- **A database change:** add a step at the end of `MIGRATIONS` in `db/mod.rs`. Never edit one that was released.
- **Something for one operating system:** put it in `platform/` with an answer for the others, or hide it there.

Security decisions are in [SECURITY_DESIGN.md](SECURITY_DESIGN.md), the look in [DESIGN.md](DESIGN.md).
