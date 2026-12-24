// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Waseem Anjum
const UNITS = ["B", "KB", "MB", "GB", "TB", "PB"];

export function bytes(n: number | null | undefined): string {
  if (n == null) return "";
  let i = 0;
  let v = n;
  while (v >= 1000 && i < UNITS.length - 1) {
    v /= 1024;
    i++;
  }
  // Three digits at most, so columns stay easy to compare.
  if (i > 0 && i < UNITS.length - 1 && Number(v.toFixed(v < 10 ? 1 : 0)) >= 1000) {
    v /= 1024;
    i++;
  }
  return `${i === 0 ? v : v.toFixed(v < 10 ? 1 : 0)} ${UNITS[i]}`;
}

export const rate = (n: number) => (n > 0 ? `${bytes(n)}/s` : "");

export function when(ms: number | null | undefined, now = Date.now()): string {
  if (ms == null) return "";
  const d = new Date(ms);
  const day = d.toLocaleDateString(undefined, { day: "numeric", month: "short" });
  if (d.getFullYear() !== new Date(now).getFullYear()) return `${day} ${d.getFullYear()}`;
  return `${day} ${d.toLocaleTimeString(undefined, { hour: "2-digit", minute: "2-digit" })}`;
}

export function fullDate(ms: number | null | undefined): string {
  return ms == null ? "Unknown" : new Date(ms).toLocaleString();
}

export function left(bytesLeft: number, perSecond: number): string {
  if (perSecond <= 0 || bytesLeft <= 0) return "";
  const s = Math.ceil(bytesLeft / perSecond);
  if (s < 60) return `${s} s left`;
  if (s < 3600) return `${Math.round(s / 60)} min left`;
  if (s < 86_400) return `${Math.floor(s / 3600)} h ${Math.round((s % 3600) / 60)} min left`;
  return "more than a day left";
}

export const count = (n: number, one: string, many = `${one}s`) => `${n.toLocaleString()} ${n === 1 ? one : many}`;

export function modeText(mode: number | null): string {
  if (mode == null) return "";
  const m = mode & 0o7777;
  let out = "";
  for (let i = 8; i >= 0; i--) out += m & (1 << i) ? "rwx"[(8 - i) % 3] : "-";
  const put = (at: number, on: string, off: string) => {
    out = out.slice(0, at) + (out[at] === "x" ? on : off) + out.slice(at + 1);
  };
  if (m & 0o4000) put(2, "s", "S");
  if (m & 0o2000) put(5, "s", "S");
  if (m & 0o1000) put(8, "t", "T");
  return out;
}

export function parseMode(text: string): number | null {
  return /^[0-7]{3,4}$/.test(text.trim()) ? Number.parseInt(text.trim(), 8) : null;
}
export const octal = (mode: number) => (mode & 0o7777).toString(8).padStart(3, "0");

/** Compares fingerprints however they were copied: with a label, key size, colons, spaces or padding. */
export function sameFingerprint(given: string, actual: string): boolean {
  const core = (s: string) => {
    const t = s.trim();
    const hex = t.replace(/^.*?(?=(?:[0-9a-f]{2}:){15,})/i, "").match(/^(?:[0-9a-f]{2}:?){32}/i)?.[0];
    if (hex) return hex.replaceAll(":", "").toLowerCase();
    const base = t.match(/(?<![A-Za-z0-9+/])([A-Za-z0-9+/]{43})(?![A-Za-z0-9+/])/)?.[1];
    return base ?? "";
  };
  return core(given) !== "" && core(given) === core(actual);
}
