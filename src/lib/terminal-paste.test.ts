import { describe, expect, it } from "vitest";

import { isMultilineTerminalPaste, terminalPasteByteLength, terminalPasteLineCount } from "./terminal-paste";

describe("terminal paste classification", () => {
  it("does not flag ordinary typing or a single Enter keypress", () => {
    expect(isMultilineTerminalPaste("ls -la")).toBe(false);
    expect(isMultilineTerminalPaste("\r")).toBe(false);
    expect(isMultilineTerminalPaste("")).toBe(false);
  });

  it("flags any chunk containing a line break, including a trailing newline", () => {
    expect(isMultilineTerminalPaste("ls\npwd")).toBe(true);
    expect(isMultilineTerminalPaste("ls\n")).toBe(true);
    expect(isMultilineTerminalPaste("one\r\ntwo")).toBe(true);
    expect(isMultilineTerminalPaste("\x1b[200~one\ntwo\x1b[201~")).toBe(true);
  });

  it("counts content lines without counting a trailing newline", () => {
    expect(terminalPasteLineCount("one\ntwo\n")).toBe(2);
    expect(terminalPasteLineCount("one\r\ntwo\r\nthree")).toBe(3);
    expect(terminalPasteLineCount("\x1b[200~one\ntwo\x1b[201~")).toBe(2);
    expect(terminalPasteLineCount("one\n")).toBe(1);
  });

  it("measures UTF-8 bytes so the PRD 4 KiB threshold is exact", () => {
    expect(terminalPasteByteLength("x".repeat(4096))).toBe(4096);
    expect(terminalPasteByteLength("x".repeat(4097))).toBe(4097);
    expect(terminalPasteByteLength("中")).toBe(3);
  });
});
