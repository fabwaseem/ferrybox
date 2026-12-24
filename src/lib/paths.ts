// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Waseem Anjum
// Paths always use "/". Local ones on Windows look like "C:/work"; "/" lists the drives there.

import { os } from "./system";

export function parent(p: string): string {
  if (p === "/" || p === "") return "/";
  const i = p.lastIndexOf("/");
  if (i <= 0) return "/";
  return p.slice(0, i);
}

export const base = (p: string) => p.slice(p.lastIndexOf("/") + 1);

export function join(dir: string, name: string): string {
  return dir.endsWith("/") ? dir + name : `${dir}/${name}`;
}

export interface Crumb {
  label: string;
  path: string;
}

export function crumbs(p: string, root: string): Crumb[] {
  const out: Crumb[] = [{ label: root, path: "/" }];
  const absolute = p.startsWith("/");
  let at = "";
  for (const part of p.split("/").filter(Boolean)) {
    at = at === "" && !absolute ? part : `${at}/${part}`;
    out.push({ label: part, path: at });
  }
  return out;
}

export const isInside = (dir: string, p: string) => p === dir || p.startsWith(dir.endsWith("/") ? dir : `${dir}/`);

/** A local path as people on this system write it. */
export const localPath = (p: string) =>
  os !== "windows" ? p : /^[A-Za-z]:$/.test(p) ? `${p}\\` : p.replaceAll("/", "\\");
