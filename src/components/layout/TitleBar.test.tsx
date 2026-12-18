import { act, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";

import TitleBar from "./TitleBar";

const tauri = vi.hoisted(() => ({ available: true }));

const windowApi = vi.hoisted(() => {
  const state: { maximized: boolean; resized: (() => void) | null } = {
    maximized: false,
    resized: null,
  };
  return {
    state,
    minimize: vi.fn(),
    toggleMaximize: vi.fn(),
    close: vi.fn(),
    isMaximized: vi.fn(async () => state.maximized),
    onResized: vi.fn(async (handler: () => void) => {
      state.resized = handler;
      return () => {
        state.resized = null;
      };
    }),
  };
});

vi.mock("@tauri-apps/api/core", () => ({ isTauri: () => tauri.available }));
vi.mock("@tauri-apps/api/window", () => ({ getCurrentWindow: () => windowApi }));

describe("custom title bar", () => {
  beforeEach(() => {
    tauri.available = true;
    windowApi.state.maximized = false;
    windowApi.state.resized = null;
  });

  it("drives the window controls through the Tauri window API", async () => {
    const user = userEvent.setup();
    render(<TitleBar />);

    await user.click(screen.getByRole("button", { name: "最小化" }));
    expect(windowApi.minimize).toHaveBeenCalledTimes(1);

    await user.click(screen.getByRole("button", { name: "最大化" }));
    expect(windowApi.toggleMaximize).toHaveBeenCalledTimes(1);

    await user.click(screen.getByRole("button", { name: "关闭" }));
    expect(windowApi.close).toHaveBeenCalledTimes(1);
  });

  it("switches the maximize glyph when the window is maximized", async () => {
    render(<TitleBar />);
    await act(async () => {});

    expect(screen.getByRole("button", { name: "最大化" })).toBeInTheDocument();

    windowApi.state.maximized = true;
    await act(async () => {
      windowApi.state.resized?.();
    });

    expect(await screen.findByRole("button", { name: "还原" })).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "最大化" })).not.toBeInTheDocument();
  });

  it("renders nothing outside Tauri, where the OS owns the window chrome", () => {
    tauri.available = false;
    const { container } = render(<TitleBar />);

    expect(container).toBeEmptyDOMElement();
    expect(windowApi.isMaximized).not.toHaveBeenCalled();
  });
});
