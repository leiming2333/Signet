import type { SVGProps } from "react";

/**
 * Inline icon set.
 *
 * Icons are decorative: every caller passes `aria-hidden`, and the accessible
 * name always comes from the visible text next to it. Stroke icons on a 24-unit
 * grid keep the rail, toolbars and cards visually consistent without pulling in
 * an icon package.
 */
export type IconName =
  | "host"
  | "terminal"
  | "audit"
  | "settings"
  | "search"
  | "plus"
  | "key"
  | "shield"
  | "refresh"
  | "pencil"
  | "trash"
  | "power"
  | "link"
  | "unlink"
  | "alert"
  | "check"
  | "clock"
  | "send"
  | "stop"
  | "chevronRight"
  | "close"
  | "sparkle"
  | "file"
  | "folder"
  | "download"
  | "arrowUp"
  | "minimize"
  | "maximize"
  | "restore"
  | "import";

const paths: Record<IconName, string> = {
  host: "M4 5h16v6H4zM4 13h16v6H4zM7.5 8h.01M7.5 16h.01M11 8h6M11 16h6",
  terminal: "M5 6l5 5-5 5M12 17h7",
  audit: "M6 4h12v16H6zM9 8h6M9 12h6M9 16h3",
  settings:
    "M4 7h9M17 7h3M4 17h3M11 17h9M15 5v4M9 15v4",
  search: "M11 5a6 6 0 1 0 0 12 6 6 0 0 0 0-12zM20 20l-4.2-4.2",
  plus: "M12 5v14M5 12h14",
  key: "M15 5a4 4 0 1 1-3.4 6.1L5 17.7V20h2.5v-2h2v-2h1.6l1.5-1.5A4 4 0 0 1 15 5z",
  shield: "M12 3l7 3v6c0 4.2-2.9 7.6-7 9-4.1-1.4-7-4.8-7-9V6z",
  refresh: "M20 12a8 8 0 1 1-2.6-5.9M20 4v4h-4",
  pencil: "M4 20h4L19 9l-4-4L4 16zM14 6l4 4",
  trash: "M4 7h16M9 7V4h6v3M6 7l1 13h10l1-13",
  power: "M12 4v8M7.5 6.8a7 7 0 1 0 9 0",
  link: "M10 14a4 4 0 0 0 5.7 0l3-3a4 4 0 0 0-5.7-5.7l-1 1M14 10a4 4 0 0 0-5.7 0l-3 3a4 4 0 0 0 5.7 5.7l1-1",
  unlink: "M9 15l-1.5 1.5a4 4 0 0 1-5.7-5.7l2-2M15 9l1.5-1.5a4 4 0 0 1 5.7 5.7l-2 2M4 4l16 16",
  alert: "M12 4l9 16H3zM12 10v4M12 17h.01",
  check: "M5 12.5l4.5 4.5L19 7.5",
  clock: "M12 4a8 8 0 1 0 0 16 8 8 0 0 0 0-16zM12 8v4l3 2",
  send: "M4 12l16-8-6 16-2.5-6.5z",
  stop: "M7 7h10v10H7z",
  chevronRight: "M9 6l6 6-6 6",
  close: "M6 6l12 12M18 6L6 18",
  sparkle: "M12 4l1.8 5.2L19 11l-5.2 1.8L12 18l-1.8-5.2L5 11l5.2-1.8z",
  file: "M7 3h7l4 4v14H7zM14 3v4h4",
  folder: "M3.5 6.5h6l2 2h9v10h-17z",
  download: "M12 4v10M8 10l4 4 4-4M5 19h14",
  arrowUp: "M12 19V5M6 11l6-6 6 6",
  minimize: "M5 12h14",
  maximize: "M6 6h12v12H6z",
  restore: "M9 9h9v9H9zM6 15V6h9",
  import: "M12 4v10M8 10l4 4 4-4M5 19h14M18 5l3 3-3 3",
};

type Props = Omit<SVGProps<SVGSVGElement>, "name"> & {
  name: IconName;
  /** Rendered size in px. Icons scale with the surrounding text by default. */
  size?: number;
};

export default function Icon({ name, size = 16, className, ...rest }: Props) {
  return (
    <svg
      className={className ? `icon ${className}` : "icon"}
      width={size}
      height={size}
      viewBox="0 0 24 24"
      fill="none"
      stroke="currentColor"
      strokeWidth={1.7}
      strokeLinecap="round"
      strokeLinejoin="round"
      aria-hidden="true"
      focusable="false"
      {...rest}
    >
      <path d={paths[name]} />
    </svg>
  );
}
