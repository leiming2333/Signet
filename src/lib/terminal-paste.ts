/**
 * Terminal input classification.
 *
 * xterm delivers a paste as one `onData` chunk, while typing produces one event
 * per key. A chunk with line breaks can execute commands immediately, and a
 * large paste can flood the PTY, so both require confirmation before forwarding
 * (PRD TERM-03, AGENTS.md §4 rule 11).
 */

/** PRD threshold for confirming a single-line paste. */
export const TERMINAL_PASTE_CONFIRM_BYTES = 4096;

/** True for pasted chunks that contain at least one line break. */
export function isMultilineTerminalPaste(data: string): boolean {
  if (data.length <= 1) return false;
  return data.includes("\r") || data.includes("\n");
}

export function terminalPasteByteLength(data: string): number {
  return new TextEncoder().encode(data).byteLength;
}

/**
 * Number of content lines in a pasted chunk, ignoring bracketed-paste markers.
 * A trailing newline does not count as an extra empty line.
 */
export function terminalPasteLineCount(data: string): number {
  const payload = data
    .replace(/\x1b\[20[01]~/g, "")
    .replace(/\r\n/g, "\n")
    .replace(/\r/g, "\n");
  if (payload === "") return 0;
  const lines = payload.split("\n");
  if (lines[lines.length - 1] === "") lines.pop();
  return Math.max(1, lines.length);
}
