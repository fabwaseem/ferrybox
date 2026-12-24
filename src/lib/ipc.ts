// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Waseem Anjum
// The only place that talks to Rust. Types mirror the structs in src-tauri/src.
import { Channel, invoke } from "@tauri-apps/api/core";

export const LOCAL = 0;

export type ErrorKind =
  | "notFound"
  | "permissionDenied"
  | "alreadyExists"
  | "needPassword"
  | "authFailed"
  | "hostKeyUnknown"
  | "hostKeyChanged"
  | "certUntrusted"
  | "network"
  | "timeout"
  | "unsupported"
  | "sourceChanged"
  | "verifyFailed"
  | "conflict"
  | "invalid"
  | "noSpace"
  | "cancelled"
  | "internal";

export interface AppError {
  kind: ErrorKind;
  message: string;
  hint?: string;
  data?: Record<string, unknown>;
}

export type Protocol = "sftp" | "ftp" | "s3" | "webdav";
export type EntryKind = "file" | "dir" | "symlink" | "other";
export type Rule = "ask" | "overwrite" | "skip" | "keepBoth" | "newer" | "different";

export interface Entry {
  name: string;
  path: string;
  kind: EntryKind;
  linkDir: boolean;
  /** Marked as hidden by the system. */
  hidden?: boolean;
  size: number | null;
  mtime: number | null;
  mode: number | null;
  owner: string | null;
  group: string | null;
  etag: string | null;
}

export interface Caps {
  resumeUpload: boolean;
  chmod: boolean;
  presign: boolean;
  objectMetadata: boolean;
  setMtime: boolean;
  maxParallel: number;
}

export interface SiteConfig {
  protocol: Protocol;
  host: string;
  port: number;
  user: string;
  auth: "password" | "key" | "agent";
  keyPath: string;
  security: "explicit" | "implicit" | "none";
  preset: string;
  region: string;
  bucket: string;
  pathStyle: boolean;
  remoteDir: string;
  localDir: string;
  maxParallel: number;
  tint: string;
  sample: boolean;
}

export interface Site extends SiteConfig {
  id: number;
  name: string;
  hasSecret: boolean;
  lastUsed: number | null;
}

export interface Settings {
  theme: "system" | "light" | "dark";
  parallel: number;
  speedLimit: number;
  keepTimes: boolean;
  verifyContent: boolean;
  maxAttempts: number;
  defaultRule: Rule;
  showHidden: boolean;
  confirmDelete: boolean;
  autoResume: boolean;
  editor: string;
  welcomed: boolean;
  /** Keep what is replaced or deleted. */
  keepOld: boolean;
  keepDays: number;
  keepLargest: number;
  /** Who delivers, on receipts. */
  business: string;
}

export interface Start {
  settings: Settings;
  view: unknown;
  version: string;
  dataDir: string;
  home: string;
  snapLayouts: boolean;
  updates: boolean;
}

export type JobState =
  "queued" | "running" | "paused" | "conflict" | "failed" | "done" | "skipped" | "ready" | "cancelled";

export interface Job {
  id: number;
  batch: string;
  kind: "file" | "dir" | "mkdir" | "delete";
  srcSite: number;
  dstSite: number;
  srcPath: string;
  dstPath: string;
  name: string;
  size: number;
  done: number;
  state: JobState;
  message: string | null;
  attempts: number;
  finished: number | null;
  conflict: { source: Entry; target: Entry } | null;
}

export interface Active {
  id: number;
  name: string;
  kind: string;
  srcSite: number;
  dstSite: number;
  srcPath: string;
  dstPath: string;
  size: number;
  done: number;
  rate: number;
}

export interface Counts {
  queued: number;
  running: number;
  paused: number;
  conflict: number;
  failed: number;
  done: number;
  skipped: number;
  /** Waiting on the server for the rest of a delivery. */
  ready: number;
  cancelled: number;
  bytesLeft: number;
}

export interface Tick {
  active: Active[];
  counts: Counts;
  held: boolean;
  rate: number;
  changed: boolean;
  touched: [number, string][];
  blocked: { site: number; error: AppError }[];
  /** Transfers that stopped part of the way; only filled while nothing moves. */
  moored: Active[];
  /** Set while transfers wait for a lost connection to come back. */
  retrying: { count: number; inMs: number; message: string } | null;
  /** The delivery under way, or the last one. */
  delivery: Delivering | null;
}

/** How a web page answered. */
export interface Look {
  status: number | null;
  ms: number;
  well: boolean;
  problem: string | null;
}
export interface Delivering {
  trip: string;
  site: number;
  route: string | null;
  kind: "sync" | "undo";
  /** `loading`: nothing is visible yet. `off`: called off. */
  stage: "loading" | "switching" | "done" | "off";
  files: number;
  aboard: number;
  live: number;
  trouble: number;
  proven: number;
  web: string | null;
  before: Look | null;
  after: Look | null;
  undone: boolean;
}

export interface Edit {
  id: string;
  site: number;
  path: string;
  name: string;
  local: string;
  state: "synced" | "changed" | "uploading" | "conflict" | "failed";
  message: string | null;
  saves: number;
  updated: number;
}

export type AppEvent = { type: "tick"; data: Tick } | { type: "edits"; data: Edit[] };

export type SyncAction = "copyRight" | "copyLeft" | "deleteRight" | "deleteLeft" | "conflict" | "none";
export interface SyncRow {
  path: string;
  dir: boolean;
  left: Entry | null;
  right: Entry | null;
  action: SyncAction;
  reason: string;
  /** Somebody else changed it on the receiving side since the route last ran. */
  stranger: boolean;
  allowed: SyncAction[];
}
export interface SyncOptions {
  direction: "toRight" | "toLeft" | "both";
  compare: "time" | "size" | "content";
  delete: boolean;
  exclude: string[];
}
/** A fault that would only show once the files are live. */
export type Finding =
  | { kind: "case"; path: string; link: string; real: string }
  | { kind: "missing"; path: string; link: string }
  | { kind: "private"; path: string; why: string }
  | { kind: "empty"; path: string };
export interface Plan {
  id: string;
  rows: SyncRow[];
  same: number;
}

export interface Route {
  id: number;
  name: string;
  leftSite: number;
  left: string;
  rightSite: number;
  right: string;
  options: SyncOptions;
  /** A page to look at before and after a delivery. */
  web: string | null;
  lastRun: number | null;
}

export interface Trip {
  id: string;
  site: number;
  kind: "copy" | "sync" | "edit" | "delete" | "undo";
  route: string | null;
  undoes: string | null;
  undone: boolean;
  created: number;
  expires: number;
  added: number;
  replaced: number;
  deleted: number;
  folders: number;
  notKept: number;
  sample: string;
  /** Set for deliveries. */
  stage: Delivering["stage"] | null;
  note: string | null;
  web: string | null;
  before: Look | null;
  after: Look | null;
  finished: number | null;
  proven: number;
}
export interface Change {
  id: number;
  path: string;
  what: "add" | "replace" | "delete" | "mkdir" | "rmdir";
  size: number | null;
  kept: boolean;
  why: string | null;
  sha: string | null;
  newSize: number | null;
}
export interface Seen {
  path: string;
  state: "same" | "changed" | "missing" | "later";
}
export interface UndoRow extends Change {
  standing: "ready" | "changed" | "already" | "notKept";
}
export interface Diff {
  kind: "lines" | "equal" | "lineEnds" | "binary" | "tooLarge";
  lines: { kind: "same" | "old" | "new" | "gap"; old: number | null; new: number | null; text: string }[];
  removed: number;
  added: number;
}

export interface ObjectInfo {
  contentType: string | null;
  cacheControl: string | null;
  contentDisposition: string | null;
  contentEncoding: string | null;
  contentLanguage: string | null;
  storageClass: string | null;
  encryption: string | null;
  versionId: string | null;
  etag: string | null;
  size: number;
  user: Record<string, string>;
}

export interface Preview {
  kind: "image" | "video" | "audio" | "text" | "binary" | "tooLarge";
  url: string | null;
  token: string | null;
  text: string | null;
  truncated: boolean;
  size: number;
}

export interface Found {
  name: string;
  config: SiteConfig;
  hasPassword: boolean;
  note: string | null;
}

export interface TrustedKey {
  kind: "ssh" | "tls";
  host: string;
  port: number;
  fingerprint: string;
  added: number;
}

export interface FolderSize {
  files: number;
  folders: number;
  bytes: number;
}

export type Source = Partial<Entry> & { path: string };

export function asError(e: unknown): AppError {
  if (e && typeof e === "object" && "kind" in e && "message" in e) return e as AppError;
  return {
    kind: "internal",
    message: typeof e === "string" ? e : "Something unexpected happened.",
    hint: "Try again.",
  };
}

function listen<T>(on: (v: T) => void): Channel<T> {
  const c = new Channel<T>();
  c.onmessage = on;
  return c;
}
const quiet = () => {};
export const newOp = () => crypto.randomUUID();

export const ipc = {
  start: () => invoke<Start>("start"),
  ready: () => invoke<void>("ready"),
  saveSettings: (settings: Settings) => invoke<Settings>("save_settings", { settings }),
  saveView: (view: unknown) => invoke<void>("save_view", { view }),
  subscribe: (on: (e: AppEvent) => void) => invoke<void>("subscribe", { events: listen(on) }),
  cancelOp: (op: string) => invoke<void>("cancel_op", { op }),
  snapRect: (x: number, y: number, width: number, height: number) => invoke<void>("snap_rect", { x, y, width, height }),
  answerClose: (close: boolean) => invoke<void>("answer_close", { close }),
  openLink: (to: "maker" | "source") => invoke<void>("open_link", { to }),
  openNotices: (own: boolean) => invoke<void>("open_notices", { own }),
  openDataFolder: () => invoke<void>("open_data_folder"),
  pickPath: (kind: "folder" | "key" | "editor") => invoke<string | null>("pick_path", { kind }),
  exportData: () => invoke<string | null>("export_data"),
  updateCheck: (install: boolean) => invoke<string | null>("update_check", { install }),

  sites: () => invoke<Site[]>("list_sites"),
  saveSite: (id: number | null, name: string, config: SiteConfig, secret: string | null) =>
    invoke<Site>("save_site", { id, name, config, secret }),
  deleteSite: (id: number) => invoke<void>("delete_site", { id }),
  addSample: () => invoke<Site>("add_sample"),
  connect: (site: number) => invoke<{ caps: Caps; home: string }>("connect", { site }),
  disconnect: (site: number) => invoke<void>("disconnect", { site }),
  unlock: (site: number, secret: string, remember: boolean) => invoke<void>("unlock_site", { site, secret, remember }),
  trust: (site: number, fingerprint: string) => invoke<void>("trust_server", { site, fingerprint }),
  trusted: () => invoke<TrustedKey[]>("list_trusted"),
  forgetTrusted: (host: string, port: number) => invoke<void>("forget_trusted", { host, port }),
  importRead: (source: "filezilla" | "winscp" | "ssh", choose: boolean) =>
    invoke<Found[] | null>("import_read", { source, choose }),
  importApply: (picks: number[], passwords: boolean) =>
    invoke<{ added: number; problems: string[] }>("import_apply", { picks, passwords }),
  keyFileExists: (path: string) => invoke<boolean>("key_file_exists", { path }),

  list: (site: number, path: string) => invoke<{ path: string; entries: Entry[] }>("list_dir", { site, path }),
  makeDir: (site: number, dir: string, name: string) => invoke<string>("make_dir", { site, dir, name }),
  makeFile: (site: number, dir: string, name: string) => invoke<string>("make_file", { site, dir, name }),
  rename: (site: number, from: string, to: string) => invoke<void>("rename", { site, from, to }),
  /** With `keep`, files on a server go through the transfer list and into the logbook. */
  delete: (site: number, paths: string[], keep: boolean, op: string, on: (n: number) => void = quiet) =>
    invoke<number>("delete", { site, paths, keep, op, progress: listen(on) }),
  folderSize: (site: number, paths: string[], op: string, on: (s: FolderSize) => void = quiet) =>
    invoke<FolderSize>("folder_size", { site, paths, op, progress: listen(on) }),
  setMode: (
    site: number,
    paths: string[],
    mode: number,
    dirMode: number,
    recursive: boolean,
    op: string,
    on: (n: number) => void = quiet,
  ) => invoke<number>("set_mode", { site, paths, mode, dirMode, recursive, op, progress: listen(on) }),
  reveal: (path: string) => invoke<void>("reveal", { path }),
  objectInfo: (site: number, path: string) => invoke<ObjectInfo>("object_info", { site, path }),
  objectUpdate: (site: number, path: string, info: ObjectInfo) =>
    invoke<ObjectInfo>("object_update", { site, path, info }),
  presign: (site: number, paths: string[], seconds: number) => invoke<string[]>("presign", { site, paths, seconds }),

  transfer: (from: number, to: number, sources: Source[], dir: string, rule: Rule | null = null, storageClass = "") =>
    invoke<string>("transfer", {
      from,
      to,
      sources: sources.map((s) => ({ path: s.path, kind: s.kind, linkDir: s.linkDir, size: s.size })),
      dir,
      rule,
      storageClass,
    }),
  queuePage: (filter: string, offset: number, limit: number) => invoke<Job[]>("queue_page", { filter, offset, limit }),
  queueDo: (
    action: "pause" | "resume" | "retry" | "cancel" | "top" | "clear" | "hold" | "release" | "now",
    ids: number[] = [],
  ) => invoke<void>("queue_do", { action, ids }),
  queueDecide: (id: number, rule: Rule, all: boolean) => invoke<void>("queue_decide", { id, rule, all }),
  editOpen: (site: number, path: string) => invoke<Edit>("edit_open", { site, path }),
  openLocal: (path: string) => invoke<void>("open_local", { path }),
  editDo: (id: string, action: "show" | "upload" | "overwrite" | "reload" | "saveCopy" | "close" | "discard") =>
    invoke<void>("edit_do", { id, action }),
  dragOut: (site: number, paths: string[]) => invoke<void>("drag_out", { site, paths }),

  compare: (
    left: { site: number; path: string },
    right: { site: number; path: string },
    options: SyncOptions,
    op: string,
    on: (n: number) => void,
  ) =>
    invoke<Plan>("sync_compare", {
      leftSite: left.site,
      left: left.path,
      rightSite: right.site,
      right: right.path,
      options,
      op,
      progress: listen(on),
    }),
  syncCheck: (id: string, changes: [number, SyncAction][]) => invoke<Finding[]>("sync_check", { id, changes }),
  syncApply: (id: string, changes: [number, SyncAction][], slip: { note: string; web: string }) =>
    invoke<string[]>("sync_apply", { id, changes, slip }),
  routes: () => invoke<Route[]>("routes"),
  routeAdd: (r: Omit<Route, "id" | "lastRun" | "web">, plan: string | null) =>
    invoke<Route>("route_add", { ...r, plan }),
  routeChange: (id: number, name: string, options: SyncOptions) => invoke<Route>("route_change", { id, name, options }),
  routeDelete: (id: number) => invoke<void>("route_delete", { id }),
  routeCompare: (id: number, op: string, on: (n: number) => void) =>
    invoke<Plan>("route_compare", { id, op, progress: listen(on) }),
  difference: (old: { site: number; path: string }, now: { site: number; path: string }) =>
    invoke<Diff>("difference", { oldSite: old.site, old: old.path, newSite: now.site, new: now.path }),
  trips: (offset: number, limit: number) => invoke<Trip[]>("trips", { offset, limit }),
  tripChanges: (trip: string) => invoke<Change[]>("trip_changes", { trip }),
  tripDifference: (trip: string, change: number) => invoke<Diff>("trip_difference", { trip, change }),
  tripVerify: (trip: string, op: string, on: (n: number) => void) =>
    invoke<Seen[]>("trip_verify", { trip, op, progress: listen(on) }),
  tripReceipt: (trip: string) => invoke<string | null>("trip_receipt", { trip }),
  keptSize: () => invoke<number>("kept_size"),
  undoCheck: (trip: string, op: string) => invoke<UndoRow[]>("undo_check", { trip, op }),
  undoApply: (trip: string, picked: number[]) => invoke<string>("undo_apply", { trip, picked }),
  previewOpen: (site: number, path: string) => invoke<Preview>("preview_open", { site, path }),
  previewClose: (token: string) => invoke<void>("preview_close", { token }),
};
