// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Waseem Anjum
import type { ReactNode, SVGProps } from "react";

// Drawn for this app on a 16 px grid.
const shapes = {
  back: <path d="M9.5 3.5 5 8l4.5 4.5" />,
  forward: <path d="M6.5 3.5 11 8l-4.5 4.5" />,
  up: <path d="M8 13V3.5M4 7.2 8 3.2l4 4" />,
  down: <path d="M8 3v9.5M4 8.8l4 4 4-4" />,
  chevronDown: <path d="m4 6.2 4 4 4-4" />,
  chevronUp: <path d="m4 9.8 4-4 4 4" />,
  toRight: <path d="M2.5 8h10.5M9.3 4 13.3 8l-4 4" />,
  toLeft: <path d="M13.5 8H3M6.7 4 2.7 8l4 4" />,
  both: <path d="M2.5 5.5h10M10 3l2.7 2.5L10 8M13.5 10.5h-10M6 8l-2.7 2.5L6 13" />,
  refresh: <path d="M13 8a5 5 0 1 1-1.6-3.7M13 2.5v3h-3" />,
  search: <path d="M7 11.5a4.5 4.5 0 1 0 0-9 4.5 4.5 0 0 0 0 9Zm3.3-1.2 3.2 3.2" />,
  filter: <path d="M2.5 4h11M4.5 8h7M6.5 12h3" />,
  plus: <path d="M8 3v10M3 8h10" />,
  close: <path d="m4 4 8 8M12 4l-8 8" />,
  minimize: <path d="M3.5 8.5h9" />,
  maximize: <path d="M3.5 3.5h9v9h-9z" />,
  restore: <path d="M3 5.5h7.5V13H3zM5.5 5.5V3H13v7.5h-2.5" />,
  pc: <path d="M2.5 3.5h11v7h-11zM6 13h4M8 10.5V13" />,
  server: <path d="M2.5 3h11v4h-11zM2.5 9h11v4h-11zM5 5h.01M5 11h.01" />,
  cloud: <path d="M4.7 12.5a3 3 0 0 1-.3-6 3.9 3.9 0 0 1 7.4 1.2 2.4 2.4 0 0 1-.3 4.8z" />,
  globe: <path d="M8 13.5a5.5 5.5 0 1 0 0-11 5.5 5.5 0 0 0 0 11ZM2.5 8h11M8 2.5c3 3.4 3 7.6 0 11-3-3.4-3-7.6 0-11Z" />,
  drive: <path d="M2.5 9.5 4.3 4h7.4l1.8 5.5v3h-11zM2.5 9.5h11M11 11h.01" />,
  newFolder: <path d="M2 12.5v-9h4l1.5 2H14v7zM8 7.3v3.4M6.3 9h3.4" />,
  file: <path d="M4 2h5l3 3v9H4zM9 2v3h3" />,
  image: <path d="M2.5 3.5h11v9h-11zM2.8 11.5l3.4-3.4 2.4 2.4 1.7-1.7 3 3M10.5 6.2h.01" />,
  video: <path d="M2.5 3.5h11v9h-11zM6.8 6v4l3.4-2z" />,
  audio: (
    <path d="M6 11.7V4l6-1.3v7.6M6 11.7a1.7 1.7 0 1 1-3.4 0 1.7 1.7 0 0 1 3.4 0Zm6-1.4a1.7 1.7 0 1 1-3.4 0 1.7 1.7 0 0 1 3.4 0Z" />
  ),
  code: <path d="M4 2h5l3 3v9H4zM6.8 7.5 5.5 9l1.3 1.5M9.2 7.5 10.5 9l-1.3 1.5" />,
  archive: <path d="M3 5.5h10V13H3zM2.5 3h11v2.5h-11zM6.5 8h3" />,
  link: (
    <path d="M6.7 9.3 9.3 6.7M7.5 4.8 9 3.3a2.6 2.6 0 0 1 3.7 3.7l-1.5 1.5M8.5 11.2 7 12.7A2.6 2.6 0 0 1 3.3 9l1.5-1.5" />
  ),
  key: <path d="M6.7 9.3a3 3 0 1 1 1-1L13 13.5v-2.2h-1.7V9.6H9.6" />,
  lock: <path d="M3.5 7h9v6.5h-9zM5.5 7V5a2.5 2.5 0 0 1 5 0v2" />,
  shield: <path d="M8 2 3 4v4c0 3 2.2 5 5 6 2.8-1 5-3 5-6V4z" />,
  warning: <path d="M8 2.5 14 13H2zM8 6.5v3M8 11.3h.01" />,
  check: <path d="m3 8.5 3.3 3.3L13 5" />,
  pause: <path d="M5.5 3.5v9M10.5 3.5v9" />,
  play: <path d="M5 3v10l8-5z" />,
  retry: <path d="M3 8a5 5 0 1 0 1.6-3.7M3 2.5v3h3" />,
  trash: <path d="M3 4.5h10M6 4.5V3h4v1.5M4.3 4.5l.6 9h6.2l.6-9" />,
  edit: <path d="M3 13l.6-2.8L10.8 3 13 5.2l-7.2 7.2z" />,
  eye: (
    <path d="M1.5 8S4 3.8 8 3.8 14.5 8 14.5 8 12 12.2 8 12.2 1.5 8 1.5 8ZM8 9.8a1.8 1.8 0 1 0 0-3.6 1.8 1.8 0 0 0 0 3.6Z" />
  ),
  undo: <path d="M3 6.5h6.5a3.5 3.5 0 0 1 0 7H6M5.7 3.5 2.7 6.5l3 3" />,
  route: (
    <path d="M4 13a1.5 1.5 0 1 0 0-3 1.5 1.5 0 0 0 0 3ZM12 6a1.5 1.5 0 1 0 0-3 1.5 1.5 0 0 0 0 3ZM5.5 11.5H10a2 2 0 0 0 0-4H6a2 2 0 0 1 0-3h4.5" />
  ),
  receipt: <path d="M4 1.8h8v12.4l-2-1.2-2 1.2-2-1.2-2 1.2zM6.2 5h3.6M6.2 8h3.6" />,
  diff: <path d="M4 2h5l3 3v9H4zM8 5.5v3M6.5 7h3M6.5 11h3" />,
  compare: <path d="M2.5 3h4.5v10H2.5zM9 3h4.5v10H9zM4 6h1.5M4 8.5h1.5M10.5 6H12M10.5 10H12" />,
  settings: (
    <path d="M2.5 5h6M11.5 5h2M2.5 11h2M7.5 11h6M10 6.5a1.5 1.5 0 1 0 0-3 1.5 1.5 0 0 0 0 3ZM6 12.5a1.5 1.5 0 1 0 0-3 1.5 1.5 0 0 0 0 3Z" />
  ),
  more: <path d="M3.5 8h.01M8 8h.01M12.5 8h.01" strokeWidth="2.2" />,
  import: <path d="M8 2.5v7M5 6.8l3 3 3-3M2.5 10v3.5h11V10" />,
  copy: <path d="M5.5 5.5h8v8h-8zM10.5 5.5v-3h-8v8h3" />,
  question: <path d="M8 13.5a5.5 5.5 0 1 0 0-11 5.5 5.5 0 0 0 0 11ZM6.3 6.4A1.8 1.8 0 1 1 8 8.4v.8M8 11.2h.01" />,
} satisfies Record<string, ReactNode>;

export type IconName = keyof typeof shapes;

export function Icon({ name, size = 16, ...rest }: { name: IconName; size?: number } & SVGProps<SVGSVGElement>) {
  return (
    <svg
      viewBox="0 0 16 16"
      width={size}
      height={size}
      fill="none"
      stroke="currentColor"
      strokeWidth="1.35"
      strokeLinecap="round"
      strokeLinejoin="round"
      aria-hidden="true"
      className="shrink-0"
      {...rest}
    >
      {shapes[name]}
    </svg>
  );
}

const kinds: [RegExp, IconName][] = [
  [/\.(png|jpe?g|gif|webp|avif|bmp|ico|svg|psd|tiff?)$/i, "image"],
  [/\.(mp4|webm|mov|mkv|avi|m4v)$/i, "video"],
  [/\.(mp3|wav|ogg|m4a|flac)$/i, "audio"],
  [/\.(zip|gz|tgz|bz2|xz|7z|rar|tar|zst|iso)$/i, "archive"],
  [
    /\.(html?|css|scss|less|m?[jt]sx?|json|xml|ya?ml|toml|php|py|rb|go|rs|java|cs|c|cpp|h|sh|ps1|sql|vue|svelte|ini|conf|env)$/i,
    "code",
  ],
];

export function FileIcon({ name, dir, link }: { name: string; dir: boolean; link?: boolean }) {
  if (dir) {
    return (
      <svg viewBox="0 0 16 16" width="16" height="16" aria-hidden="true" className="shrink-0 text-water">
        <path d="M1.5 3.5h4.7l1.5 1.8h6.8v7.7h-13z" fill="currentColor" opacity=".28" />
        <path
          d="M1.5 3.5h4.7l1.5 1.8h6.8v7.7h-13z"
          fill="none"
          stroke="currentColor"
          strokeWidth="1.2"
          strokeLinejoin="round"
        />
        {link && <path d="m6 10.8 3.4-3.4M6.8 7.2h2.8V10" fill="none" stroke="currentColor" strokeWidth="1.3" />}
      </svg>
    );
  }
  return (
    <Icon name={link ? "link" : (kinds.find(([re]) => re.test(name))?.[1] ?? "file")} className="shrink-0 text-soft" />
  );
}

export function Mark({ size = 18 }: { size?: number }) {
  return (
    <svg viewBox="0 0 18 18" width={size} height={size} aria-hidden="true">
      <path d="M0 8h3v5H0zM15 8h3v5h-3z" fill="var(--ink-soft)" />
      <path d="M4.5 10.5h9L12.2 14H5.8z" fill="var(--ink)" />
      <rect x="6.3" y="6" width="5.4" height="3.6" rx=".5" fill="var(--water)" />
    </svg>
  );
}
