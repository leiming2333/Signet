import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it } from "vitest";

import type { HostInput } from "../../bindings";
import { createMockRuntime, type MockRuntime } from "../../lib/runtime/mock";
import { useRuntimeStore } from "../../stores/runtime";
import { useWorkspacesStore } from "../../stores/workspaces";
import WorkspaceView from "./WorkspaceView";

const baseHost: HostInput = {
  label: "标签主机 A",
  host: "a.example",
  port: 22,
  username: "tester",
  authKind: "privateKey",
  keyPath: "~/.ssh/test-fixture",
};

function install(runtime: MockRuntime) {
  useRuntimeStore.setState({
    status: "ready",
    error: null,
    runtime: {
      mode: "mock",
      client: runtime.client,
      mockConfirmation: runtime.confirmation,
      mockControls: runtime.controls,
    },
  });
}

describe("WorkspaceView tabs", () => {
  let runtime: MockRuntime;

  beforeEach(() => {
    useRuntimeStore.getState().dispose();
    useWorkspacesStore.getState().reset();
    runtime = createMockRuntime({ seed: false, development: true });
    install(runtime);
  });

  afterEach(() => {
    useRuntimeStore.getState().dispose();
    useWorkspacesStore.getState().reset();
  });

  it("keeps every panel mounted and only changes the visible tab", async () => {
    const user = userEvent.setup();
    const first = await runtime.client.commands.hostsCreate(baseHost);
    const second = await runtime.client.commands.hostsCreate({
      ...baseHost,
      label: "标签主机 B",
      host: "b.example",
    });
    useWorkspacesStore.getState().open(first);
    useWorkspacesStore.getState().open(second);
    useWorkspacesStore.getState().activate(first.hostId);

    render(<WorkspaceView active />);

    expect(screen.getAllByRole("tab")).toHaveLength(2);
    expect(screen.getByRole("tab", { name: /标签主机 A/ })).toHaveAttribute("aria-selected", "true");
    expect(screen.getByRole("tab", { name: /标签主机 B/ })).toHaveAttribute("aria-selected", "false");

    const panelA = document.getElementById(`workspace-panel-${first.hostId}`);
    const panelB = document.getElementById(`workspace-panel-${second.hostId}`);
    expect(panelA).toBeInTheDocument();
    expect(panelB).toBeInTheDocument();
    expect(panelA).toHaveAttribute("aria-hidden", "false");
    expect(panelB).toHaveAttribute("aria-hidden", "true");

    await user.click(screen.getByRole("tab", { name: /标签主机 B/ }));

    // 切换只改可见性：A 的 DOM 节点仍然存在，终端不会被重建或丢缓冲。
    expect(panelA).toBeInTheDocument();
    expect(panelA).toHaveAttribute("aria-hidden", "true");
    expect(panelB).toHaveAttribute("aria-hidden", "false");
    expect(useWorkspacesStore.getState().activeHostId).toBe(second.hostId);
  });

  it("closes only the requested tab and activates the neighbour", async () => {
    const user = userEvent.setup();
    const first = await runtime.client.commands.hostsCreate(baseHost);
    const second = await runtime.client.commands.hostsCreate({
      ...baseHost,
      label: "标签主机 B",
      host: "b.example",
    });
    useWorkspacesStore.getState().open(first);
    useWorkspacesStore.getState().open(second);

    render(<WorkspaceView active />);

    await user.click(screen.getByRole("button", { name: "关闭 标签主机 B 标签" }));

    await waitFor(() => {
      expect(useWorkspacesStore.getState().tabs.map((tab) => tab.host.hostId)).toEqual([
        first.hostId,
      ]);
    });
    expect(useWorkspacesStore.getState().activeHostId).toBe(first.hostId);
    expect(screen.queryByRole("tab", { name: /标签主机 B/ })).not.toBeInTheDocument();
  });
});
