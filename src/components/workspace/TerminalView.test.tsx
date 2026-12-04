import { act, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";

const xterm = vi.hoisted(() => ({
  onData: null as ((data: string) => void) | null,
  keyHandler: null as ((event: KeyboardEvent) => boolean) | null,
  selection: "",
}));

vi.mock("@xterm/xterm", () => {
  class Terminal {
    cols = 80;
    rows = 24;
    loadAddon() {}
    open() {}
    focus() {}
    dispose() {}
    write(_data: unknown, callback?: () => void) {
      callback?.();
    }
    attachCustomKeyEventHandler(handler: (event: KeyboardEvent) => boolean) {
      xterm.keyHandler = handler;
    }
    getSelection() {
      return xterm.selection;
    }
    onData(callback: (data: string) => void) {
      xterm.onData = callback;
      return {
        dispose() {
          if (xterm.onData === callback) xterm.onData = null;
        },
      };
    }
    onResize() {
      return { dispose() {} };
    }
  }
  return { Terminal };
});

vi.mock("@xterm/addon-fit", () => ({
  FitAddon: class {
    fit() {}
  },
}));

import { connected, mockRuntime } from "../../test/runtime-helpers";
import TerminalView from "./TerminalView";

/**
 * A multi-line paste can execute commands as soon as it reaches the PTY, so it
 * must be held until the user confirms. These tests drive xterm's `onData`
 * callback directly and assert that `terminal_write` is not called early.
 */
describe("TerminalView multi-line paste", () => {
  let runtime: ReturnType<typeof mockRuntime> | null = null;

  afterEach(() => {
    runtime?.client.dispose();
    runtime = null;
    xterm.onData = null;
    xterm.keyHandler = null;
    xterm.selection = "";
    delete (navigator as { clipboard?: unknown }).clipboard;
    vi.restoreAllMocks();
  });

  async function setup() {
    runtime = mockRuntime();
    const { session } = await connected(runtime);
    const write = vi.spyOn(runtime.client.commands, "terminalWrite");
    render(
      <TerminalView
        client={runtime.client}
        sessionId={session.sessionId}
        disabled={false}
        onDetached={vi.fn()}
        onError={vi.fn()}
      />,
    );
    // terminalAttach has completed once the mock reports an attachment.
    await waitFor(() => {
      expect(runtime!.controls!.terminalMetadata(session.sessionId)).not.toBeNull();
    });
    return { session, write };
  }

  it("holds a multi-line paste until confirmed, then sends it once", async () => {
    const user = userEvent.setup();
    const { session, write } = await setup();

    act(() => xterm.onData?.("echo one\necho two\n"));

    const dialog = await screen.findByRole("alertdialog", { name: "确认粘贴" });
    expect(dialog).toHaveTextContent("2 行");
    expect(write).not.toHaveBeenCalled();

    await user.click(screen.getByRole("button", { name: "确认粘贴" }));

    await waitFor(() => {
      expect(write).toHaveBeenCalledTimes(1);
      expect(write).toHaveBeenCalledWith(session.sessionId, "echo one\necho two\n");
    });
    expect(screen.queryByRole("alertdialog")).not.toBeInTheDocument();
  });

  it("cancels without writing and keeps accepting normal input afterwards", async () => {
    const user = userEvent.setup();
    const { write } = await setup();

    act(() => xterm.onData?.("rm -rf /tmp/fixture\n"));
    await screen.findByRole("alertdialog", { name: "确认粘贴" });
    await user.click(screen.getByRole("button", { name: "取消粘贴" }));

    expect(write).not.toHaveBeenCalled();
    expect(screen.queryByRole("alertdialog")).not.toBeInTheDocument();

    act(() => xterm.onData?.("pwd"));
    await waitFor(() => expect(write).toHaveBeenCalledWith(expect.any(String), "pwd"));
  });

  it("sends single-line input immediately without a prompt", async () => {
    const { session, write } = await setup();

    act(() => xterm.onData?.("pwd"));

    await waitFor(() => expect(write).toHaveBeenCalledWith(session.sessionId, "pwd"));
    expect(screen.queryByRole("alertdialog")).not.toBeInTheDocument();
  });

  it("confirms a large single-line paste above 4 KiB", async () => {
    const user = userEvent.setup();
    const { session, write } = await setup();
    const payload = "x".repeat(4097);

    act(() => xterm.onData?.(payload));

    const dialog = await screen.findByRole("alertdialog", { name: "确认粘贴" });
    expect(dialog).toHaveTextContent("约 5 KiB");
    expect(write).not.toHaveBeenCalled();

    await user.click(screen.getByRole("button", { name: "确认粘贴" }));
    await waitFor(() => expect(write).toHaveBeenCalledWith(session.sessionId, payload));
  });

  function stubClipboard() {
    const clipboard = { writeText: vi.fn().mockResolvedValue(undefined) };
    Object.defineProperty(navigator, "clipboard", { value: clipboard, configurable: true });
    return clipboard;
  }

  function keyDown(overrides: Partial<KeyboardEvent>): KeyboardEvent {
    return {
      type: "keydown",
      code: "KeyC",
      ctrlKey: false,
      shiftKey: false,
      metaKey: false,
      preventDefault: vi.fn(),
      ...overrides,
    } as unknown as KeyboardEvent;
  }

  it("copies a human selection with Ctrl+Shift+C without sending ^C", async () => {
    const { write } = await setup();
    const clipboard = stubClipboard();
    xterm.selection = "server output";

    const event = keyDown({ ctrlKey: true, shiftKey: true });

    expect(xterm.keyHandler?.(event)).toBe(false);
    expect(event.preventDefault).toHaveBeenCalled();
    expect(clipboard.writeText).toHaveBeenCalledWith("server output");
    expect(write).not.toHaveBeenCalled();
  });

  it("keeps Ctrl+C as SIGINT even when a selection exists", async () => {
    await setup();
    const clipboard = stubClipboard();
    xterm.selection = "server output";

    const event = keyDown({ ctrlKey: true });

    expect(xterm.keyHandler?.(event)).toBe(true);
    expect(event.preventDefault).not.toHaveBeenCalled();
    expect(clipboard.writeText).not.toHaveBeenCalled();
  });

  it("does not copy when nothing is selected", async () => {
    await setup();
    const clipboard = stubClipboard();

    const event = keyDown({ ctrlKey: true, shiftKey: true });

    expect(xterm.keyHandler?.(event)).toBe(true);
    expect(clipboard.writeText).not.toHaveBeenCalled();
  });
});
