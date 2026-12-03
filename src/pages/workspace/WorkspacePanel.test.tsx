import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";

import { mockRuntime } from "../../test/runtime-helpers";
import WorkspacePanel from "./WorkspacePanel";

/**
 * Credential recovery must not dead-end on a rejected password. The dialog stays
 * mounted so the user can overwrite the stored secret instead of retrying the
 * same wrong value forever.
 */
describe("WorkspacePanel credential recovery", () => {
  let runtime: ReturnType<typeof mockRuntime> | null = null;

  afterEach(() => {
    runtime?.client.dispose();
    runtime = null;
    vi.restoreAllMocks();
  });

  it("keeps the credential prompt open after an authentication failure", async () => {
    const user = userEvent.setup();
    runtime = mockRuntime();
    const host = await runtime.client.commands.hostsCreate({
      label: "密码测试",
      host: "password.example",
      port: 22,
      username: "tester",
      authKind: "password",
      keyPath: null,
    });
    runtime.controls!.setFaults({ connection: "authFailed" });

    render(
      <WorkspacePanel
        client={runtime.client}
        host={host}
        confirmation={runtime.confirmation}
        onExit={vi.fn()}
      />,
    );

    const password = await screen.findByLabelText("密码");
    await user.type(password, "wrong-secret-fixture");
    await user.click(screen.getByRole("button", { name: "连接" }));

    // The prompt survives the failed attempt, with the backend-derived error.
    await waitFor(() => {
      expect(screen.getByText(/认证失败。请检查密码或私钥口令后重试/)).toBeInTheDocument();
    });
    const retry = screen.getByLabelText("密码") as HTMLInputElement;
    expect(retry.value).toBe("");
  });

  it("reopens the prompt when a saved credential is rejected on auto-connect", async () => {
    runtime = mockRuntime();
    const host = await runtime.client.commands.hostsCreate({
      label: "保存密码测试",
      host: "saved-password.example",
      port: 22,
      username: "tester",
      authKind: "password",
      keyPath: null,
    });
    await runtime.client.commands.hostsCredentialsSet(
      host.hostId,
      { type: "password", password: "saved-but-wrong-fixture" },
      false,
    );
    runtime.controls!.setFaults({ connection: "authFailed" });

    render(
      <WorkspacePanel
        client={runtime.client}
        host={host}
        confirmation={runtime.confirmation}
        onExit={vi.fn()}
      />,
    );

    await waitFor(() => {
      expect(screen.getByText(/认证失败。请检查密码或私钥口令后重新输入/)).toBeInTheDocument();
    });
    expect(screen.getByLabelText("密码")).toBeInTheDocument();
  });
});
