import { render, screen } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";

/**
 * The standalone workspace entry must describe the runtime it actually has.
 * A previous copy hard-coded "真实后端尚未就绪" for every non-mock runtime,
 * which contradicted a real client that had already listed hosts.
 */
vi.mock("../../lib/runtime", async () => {
  const { createMockRuntime } = await import("../../lib/runtime/mock");
  return {
    createRuntime: async () => {
      const mock = createMockRuntime({ seed: false, development: false });
      return {
        mode: "real",
        client: mock.client,
        mockConfirmation: null,
        mockControls: null,
      };
    },
  };
});

import WorkspacePage from "./WorkspacePage";

describe("WorkspacePage real runtime", () => {
  it("describes a ready real backend instead of claiming it is unavailable", async () => {
    render(<WorkspacePage />);

    expect(await screen.findByRole("heading", { name: "选择主机并连接" })).toBeInTheDocument();
    const status = screen.getByRole("status");
    expect(status).toHaveTextContent(/选择一台主机连接/);
    expect(status).toHaveTextContent(/连接需要凭据/);
    expect(status).not.toHaveTextContent(/尚未就绪/);
    expect(screen.queryByText(/内存 mock/)).not.toBeInTheDocument();
  });

  it("shows an empty state when no real hosts exist", async () => {
    render(<WorkspacePage />);

    expect(await screen.findByText(/还没有已保存的主机/)).toBeInTheDocument();
    expect(screen.queryByRole("list")).not.toBeInTheDocument();
  });
});
