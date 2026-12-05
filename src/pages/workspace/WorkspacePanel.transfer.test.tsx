import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";

import { connected, mockRuntime } from "../../test/runtime-helpers";
import WorkspacePanel from "./WorkspacePanel";

/**
 * Upload panel behaviour (`contract.md` §6.7).
 *
 * The panel is presentational; these tests drive it through the real mock
 * adapter so a UI regression cannot hide behind a stubbed client.
 */
describe("WorkspacePanel file upload", () => {
  let runtime: ReturnType<typeof mockRuntime> | null = null;

  afterEach(() => {
    runtime?.client.dispose();
    runtime = null;
    vi.useRealTimers();
    vi.restoreAllMocks();
  });

  async function renderConnected() {
    runtime = mockRuntime();
    const { host, session } = await connected(runtime);
    render(<WorkspacePanel client={runtime.client} host={host} onExit={vi.fn()} />);
    // The drawer is closed by default; open it from the terminal pane header.
    await userEvent.click(await screen.findByRole("button", { name: /文件上传/ }));
    return { host, session };
  }

  it("opens a drawer that explains itself before a file is chosen", async () => {
    await renderConnected();
    expect(await screen.findByLabelText("远端路径")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: /选择文件/ })).toBeInTheDocument();
    // Nothing is uploaded before a file selection exists.
    expect(screen.getByRole("button", { name: /开始上传/ })).toBeDisabled();
  });

  /**
   * The native picker can fail to open at all (`contract.md` §6.2, §14.23).
   * Reporting it as `unavailable` is what stops the click from looking like it
   * did nothing — the bug users actually reported.
   */
  it("surfaces a picker that failed to open instead of staying silent", async () => {
    await renderConnected();
    vi.spyOn(runtime!.client.commands, "transferPickLocalFile").mockRejectedValue({
      code: "unavailable",
      message: "文件选择框没有打开。所需能力暂不可用。",
      retryable: true,
    });

    await userEvent.click(screen.getByRole("button", { name: /选择文件/ }));

    await waitFor(() => {
      expect(screen.getAllByText(/所需能力暂不可用/).length).toBeGreaterThan(0);
    });
    // No phantom selection, and uploading stays unavailable.
    expect(screen.getByRole("button", { name: /开始上传/ })).toBeDisabled();
    expect(screen.queryByText(/已选择/)).toBeNull();
  });

  it("picks a file, pre-fills a remote path, uploads and reports completion", async () => {
    const { host } = await renderConnected();

    await userEvent.click(screen.getByRole("button", { name: /选择文件/ }));

    const path = (await screen.findByLabelText("远端路径")) as HTMLInputElement;
    await waitFor(() => expect(path.value).toContain("mock-upload.bin"));
    // The local file name is shown, but no absolute path ever appears.
    expect(screen.getByText(/mock-upload\.bin/)).toBeInTheDocument();
    expect(document.body.textContent).not.toContain("/tmp/hidden-source");

    await userEvent.click(screen.getByRole("button", { name: /开始上传/ }));

    await waitFor(
      () => expect(screen.getByText(/上传完成：/)).toBeInTheDocument(),
      { timeout: 5000 },
    );
    expect(screen.getByText(/上传完成：/).textContent).toContain("MiB");
    expect(host.label).toBeTruthy();
  });

  it("shows backend-rejected remote paths as a field error", async () => {
    await renderConnected();
    await userEvent.click(screen.getByRole("button", { name: /选择文件/ }));
    const path = (await screen.findByLabelText("远端路径")) as HTMLInputElement;
    await waitFor(() => expect(path.value).not.toBe(""));
    await userEvent.clear(path);
    await userEvent.type(path, "relative-only.txt");

    await userEvent.click(screen.getByRole("button", { name: /开始上传/ }));

    // The rejection surfaces both in the workspace alert and inline in the
    // panel; assert that at least one alert explains it rather than binding to
    // one node.
    await waitFor(() => {
      expect(screen.getAllByRole("alert").length).toBeGreaterThan(0);
      expect(screen.getAllByText(/输入不符合要求/).length).toBeGreaterThan(0);
    });
    // The transfer never started, so no completion notice may appear.
    expect(screen.queryByText(/上传完成：/)).toBeNull();
  });

  it("cancels a running upload and says the remote file may be partial", async () => {
    await renderConnected();
    await userEvent.click(screen.getByRole("button", { name: /选择文件/ }));
    const path = (await screen.findByLabelText("远端路径")) as HTMLInputElement;
    // The start button stays disabled until the picked file has pre-filled a
    // remote path, so wait for that instead of racing the state update.
    await waitFor(() => expect(path.value).toContain("mock-upload.bin"));
    await userEvent.click(screen.getByRole("button", { name: /开始上传/ }));

    const cancel = await screen.findByRole("button", { name: /取消上传/ });
    await userEvent.click(cancel);

    await waitFor(
      () => expect(screen.getAllByText(/上传已取消/).length).toBeGreaterThan(0),
      { timeout: 5000 },
    );
    expect(screen.getAllByText(/远端可能保留不完整文件/).length).toBeGreaterThan(0);
  }, 10000);
});
