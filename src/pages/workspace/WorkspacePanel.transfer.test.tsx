import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";

import { connected, mockRuntime } from "../../test/runtime-helpers";
import WorkspacePanel from "./WorkspacePanel";

/**
 * File transfer drawer behaviour (`contract.md` §6.7, §6.8).
 *
 * The panel is presentational; these tests drive it through the real mock
 * adapter so a UI regression cannot hide behind a stubbed client.
 */
describe("WorkspacePanel file transfer", () => {
  let runtime: ReturnType<typeof mockRuntime> | null = null;

  afterEach(() => {
    runtime?.client.dispose();
    runtime = null;
    vi.useRealTimers();
    vi.restoreAllMocks();
  });

  async function renderConnected(tab: "browse" | "upload" = "upload") {
    runtime = mockRuntime();
    const { host, session } = await connected(runtime);
    render(<WorkspacePanel client={runtime.client} host={host} onExit={vi.fn()} />);
    // The drawer is closed by default; open it from the terminal pane header.
    await userEvent.click(await screen.findByRole("button", { name: /文件传输/ }));
    if (tab === "upload") {
      await userEvent.click(await screen.findByRole("tab", { name: /^上传$/ }));
    }
    return { host, session };
  }

  describe("upload", () => {
    it("explains itself before a file is chosen", async () => {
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

  describe("directory tree", () => {
    async function openTree() {
      const context = await renderConnected("browse");
      await screen.findByLabelText("远端目录");
      await userEvent.click(screen.getByRole("button", { name: "树" }));
      // The tree opens the current browse path automatically.
      await screen.findByRole("treegrid");
      return context;
    }

    it("shows the root expanded and does not fetch collapsed children", async () => {
      const calls: string[] = [];
      await renderConnected("browse");
      await screen.findByLabelText("远端目录");

      const original = runtime!.client.commands.remoteListDir.bind(
        runtime!.client.commands,
      );
      vi.spyOn(runtime!.client.commands, "remoteListDir").mockImplementation(
        async (sessionId: string, path: string) => {
          calls.push(path);
          return original(sessionId, path);
        },
      );

      await userEvent.click(screen.getByRole("button", { name: "树" }));
      const grid = await screen.findByRole("treegrid");
      expect(within(grid).getByText("documents")).toBeInTheDocument();
      expect(within(grid).getByText("logs")).toBeInTheDocument();
      // `documents` is visible but collapsed: its children must not be read yet.
      expect(within(grid).queryByText("readme.md")).toBeNull();
      expect(calls).toEqual(["/home/demo"]);
    });

    it("expands a directory on demand and collapses without refetching", async () => {
      const calls: string[] = [];
      await renderConnected("browse");
      await screen.findByLabelText("远端目录");
      const original = runtime!.client.commands.remoteListDir.bind(
        runtime!.client.commands,
      );
      vi.spyOn(runtime!.client.commands, "remoteListDir").mockImplementation(
        async (sessionId: string, path: string) => {
          calls.push(path);
          return original(sessionId, path);
        },
      );

      await userEvent.click(screen.getByRole("button", { name: "树" }));
      await screen.findByRole("treegrid");

      await userEvent.click(screen.getByRole("button", { name: "展开 documents" }));
      expect(await screen.findByText("readme.md")).toBeInTheDocument();
      expect(calls).toEqual(["/home/demo", "/home/demo/documents"]);

      // Collapse, then expand again: the children are already cached.
      await userEvent.click(screen.getByRole("button", { name: "折叠 documents" }));
      await waitFor(() => expect(screen.queryByText("readme.md")).toBeNull());
      await userEvent.click(screen.getByRole("button", { name: "展开 documents" }));
      expect(await screen.findByText("readme.md")).toBeInTheDocument();
      expect(calls).toEqual(["/home/demo", "/home/demo/documents"]);
    });
    it("ignores a double click while a directory is still loading", async () => {
      const calls: string[] = [];
      await renderConnected("browse");
      await screen.findByLabelText("远端目录");
      const original = runtime!.client.commands.remoteListDir.bind(
        runtime!.client.commands,
      );
      vi.spyOn(runtime!.client.commands, "remoteListDir").mockImplementation(
        async (sessionId: string, path: string) => {
          calls.push(path);
          if (path.endsWith("/logs")) {
            // Slow listing: this is what a real double click races against.
            await new Promise((resolve) => setTimeout(resolve, 150));
          }
          return original(sessionId, path);
        },
      );

      await userEvent.click(screen.getByRole("button", { name: "树" }));
      await screen.findByRole("treegrid");

      const toggle = screen.getByRole("button", { name: "展开 logs" });
      await userEvent.click(toggle);
      await userEvent.click(toggle);
      // The second click lands while the listing is in flight and must not
      // collapse the node, otherwise the directory looks empty.
      expect(await screen.findByText("app.log")).toBeInTheDocument();
      expect(calls.filter((path) => path === "/home/demo/logs")).toHaveLength(1);
    });

    it("keeps a branch error local to that branch", async () => {
      await renderConnected("browse");
      await screen.findByLabelText("远端目录");
      const original = runtime!.client.commands.remoteListDir.bind(
        runtime!.client.commands,
      );
      vi.spyOn(runtime!.client.commands, "remoteListDir").mockImplementation(
        async (sessionId: string, path: string) => {
          if (path.endsWith("/logs")) {
            throw {
              code: "remotePathDenied",
              message: "远端拒绝读取该路径。",
              retryable: false,
            };
          }
          return original(sessionId, path);
        },
      );

      await userEvent.click(screen.getByRole("button", { name: "树" }));
      await screen.findByRole("treegrid");

      await userEvent.click(screen.getByRole("button", { name: "展开 logs" }));
      await waitFor(() => {
        // The branch error names the failing directory and the error title, so
        // the user can tell which part of the tree failed.
        expect(screen.getByRole("alert")).toHaveTextContent("logs");
        expect(screen.getByRole("alert")).toHaveTextContent("远端拒绝该路径");
      });
      // The rest of the tree still works while one branch failed.
      await userEvent.click(screen.getByRole("button", { name: "展开 documents" }));
      expect(await screen.findByText("readme.md")).toBeInTheDocument();
      // A failed branch offers a retry.
      expect(screen.getByRole("button", { name: "重试" })).toBeInTheDocument();
    });

    it("opens a tree row in the flat list for full detail", async () => {
      await openTree();

      await userEvent.click(screen.getByRole("button", { name: "在列表中打开 logs" }));
      const path = (await screen.findByLabelText("远端目录")) as HTMLInputElement;
      await waitFor(() => expect(path.value).toBe("/home/demo/logs"));
      // Switching back to the list shows the directory's own listing.
      expect(await screen.findByRole("list", { name: /\/home\/demo\/logs 的目录项/ })).toBeInTheDocument();
    });

    it("downloads directly from a tree row", async () => {
      await openTree();

      await userEvent.click(screen.getByRole("button", { name: "下载 notes.txt" }));
      await waitFor(
        () => expect(screen.getByText(/下载完成：/)).toBeInTheDocument(),
        { timeout: 5000 },
      );
    });
  });

  describe("browse and download", () => {
    async function openBrowser() {
      const context = await renderConnected("browse");
      const path = (await screen.findByLabelText("远端目录")) as HTMLInputElement;
      await waitFor(() => expect(path.value).toBe("/home/demo"));
      return { ...context, path };
    }

    it("loads the home directory and lists directories before files", async () => {
      await openBrowser();

      const list = await screen.findByRole("list", { name: /\/home\/demo 的目录项/ });
      const items = within(list).getAllByRole("listitem");
      expect(items).toHaveLength(5);
      expect(items[0]).toHaveTextContent("documents");
      expect(items[1]).toHaveTextContent("logs");
      expect(items[2]).toHaveTextContent("backup.tar");
      expect(items[3]).toHaveTextContent("deploy.sh");
      expect(items[4]).toHaveTextContent("notes.txt");
      // The backend already removes `.` / `..`; the UI must not invent rows.
      expect(within(list).queryByText(".")).toBeNull();
      expect(within(list).queryByText("..")).toBeNull();
    });

    it("opens a subdirectory and can go back to the parent", async () => {
      const { path } = await openBrowser();

      await userEvent.click(screen.getByRole("button", { name: "documents" }));
      await waitFor(() => expect(path.value).toBe("/home/demo/documents"));
      expect(await screen.findByText("readme.md")).toBeInTheDocument();

      await userEvent.click(screen.getByRole("button", { name: "上一级目录" }));
      await waitFor(() => expect(path.value).toBe("/home/demo"));
      expect(await screen.findByText("notes.txt")).toBeInTheDocument();
    });

    it("downloads a listed file and reports completion without a local path", async () => {
      await openBrowser();

      await userEvent.click(screen.getByRole("button", { name: "下载 notes.txt" }));

      await waitFor(
        () => expect(screen.getByText(/下载完成：/)).toBeInTheDocument(),
        { timeout: 5000 },
      );
      expect(screen.getByText(/下载完成：/).textContent).toContain("notes.txt");
      expect(document.body.textContent).not.toContain("C:\\");
    });

    it("cancels a download and says the target is untouched", async () => {
      await openBrowser();

      await userEvent.click(screen.getByRole("button", { name: "下载 backup.tar" }));
      const cancel = await screen.findByRole("button", { name: /取消下载/ });
      await userEvent.click(cancel);

      await waitFor(
        () => expect(screen.getByText(/下载已取消；目标文件未被修改。/)).toBeInTheDocument(),
        { timeout: 5000 },
      );
    }, 10000);

    it("keeps a failed directory read inline and retryable", async () => {
      const { path } = await openBrowser();

      await userEvent.clear(path);
      await userEvent.type(path, "/missing");
      await userEvent.click(screen.getByRole("button", { name: "打开" }));

      await waitFor(() => {
        expect(screen.getAllByText("远端拒绝该路径").length).toBeGreaterThan(0);
      });
      expect(screen.getByRole("button", { name: /重试/ })).toBeInTheDocument();
      // Browsing is a local pane: upload and terminal remain reachable.
      expect(screen.getByRole("tab", { name: "上传" })).toBeInTheDocument();
    });

    it("disables downloading while an upload owns the session slot", async () => {
      await openBrowser();

      // Keep the upload running long enough to observe the shared slot; the
      // default mock file completes in about a second.
      const original = runtime!.client.commands.transferPickLocalFile.bind(
        runtime!.client.commands,
      );
      vi.spyOn(runtime!.client.commands, "transferPickLocalFile").mockImplementation(async () => {
        const selection = await original();
        return selection ? { ...selection, sizeBytes: 64 * 1024 * 1024 } : null;
      });

      await userEvent.click(screen.getByRole("tab", { name: "上传" }));
      await userEvent.click(screen.getByRole("button", { name: /选择文件/ }));
      const remotePath = (await screen.findByLabelText("远端路径")) as HTMLInputElement;
      await waitFor(() => expect(remotePath.value).toContain("mock-upload.bin"));
      await userEvent.click(screen.getByRole("button", { name: /开始上传/ }));
      await screen.findByRole("button", { name: /取消上传/ });

      await userEvent.click(screen.getByRole("tab", { name: "浏览与下载" }));
      expect(await screen.findByLabelText("远端目录")).toBeInTheDocument();
      expect(screen.getByRole("button", { name: "下载 notes.txt" })).toBeDisabled();

      await userEvent.click(screen.getByRole("tab", { name: "上传" }));
      await userEvent.click(screen.getByRole("button", { name: /取消上传/ }));
    }, 10000);
  });
});
