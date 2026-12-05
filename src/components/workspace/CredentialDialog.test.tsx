import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it, vi } from "vitest";

import CredentialDialog from "./CredentialDialog";

/**
 * The credential dialog is the only place a secret is typed. These tests pin the
 * security behaviour that must never regress (AGENTS.md §4 rule 2/3).
 */
describe("CredentialDialog", () => {
  it("never mirrors the secret into the DOM as a readable value field", async () => {
    const user = userEvent.setup();
    render(
      <CredentialDialog
        hostLabel="demo"
        authKind="password"
        busy={false}
        error={null}
        onSubmit={vi.fn().mockResolvedValue(true)}
        onCancel={vi.fn()}
      />,
    );

    const input = screen.getByLabelText("密码") as HTMLInputElement;
    // Password input by default, so the value is not shoulder-surfable.
    expect(input.type).toBe("password");

    await user.type(input, "secret-fixture");
    expect(input.value).toBe("secret-fixture");
  });

  it("clears the input after a successful submit", async () => {
    const user = userEvent.setup();
    const onSubmit = vi.fn().mockResolvedValue(true);
    render(
      <CredentialDialog
        hostLabel="demo"
        authKind="password"
        busy={false}
        error={null}
        onSubmit={onSubmit}
        onCancel={vi.fn()}
      />,
    );

    const input = screen.getByLabelText("密码") as HTMLInputElement;
    await user.type(input, "secret-fixture");
    await user.click(screen.getByRole("button", { name: "连接" }));

    // The submitted payload carries the secret; persistence defaults to off...
    expect(onSubmit).toHaveBeenCalledWith(
      { type: "password", password: "secret-fixture" },
      false,
    );
    // ...but the DOM no longer holds it.
    await waitFor(() => expect(input.value).toBe(""));
  });

  it("forwards the explicit keychain opt-in without touching the secret state", async () => {
    const user = userEvent.setup();
    const onSubmit = vi.fn().mockResolvedValue(true);
    render(
      <CredentialDialog
        hostLabel="demo"
        authKind="password"
        busy={false}
        error={null}
        onSubmit={onSubmit}
        onCancel={vi.fn()}
      />,
    );

    await user.type(screen.getByLabelText("密码"), "secret-fixture");
    await user.click(screen.getByRole("checkbox", { name: /系统钥匙串/ }));
    await user.click(screen.getByRole("button", { name: "连接" }));

    expect(onSubmit).toHaveBeenCalledWith(
      { type: "password", password: "secret-fixture" },
      true,
    );
  });

  it("clears the input even when the submit fails", async () => {
    const user = userEvent.setup();
    render(
      <CredentialDialog
        hostLabel="demo"
        authKind="password"
        busy={false}
        error={null}
        onSubmit={vi.fn().mockResolvedValue(false)}
        onCancel={vi.fn()}
      />,
    );

    const input = screen.getByLabelText("密码") as HTMLInputElement;
    await user.type(input, "wrong-secret");
    await user.click(screen.getByRole("button", { name: "连接" }));

    await waitFor(() => expect(input.value).toBe(""));
  });

  it("clears the input on cancel", async () => {
    const user = userEvent.setup();
    const onCancel = vi.fn();
    render(
      <CredentialDialog
        hostLabel="demo"
        authKind="password"
        busy={false}
        error={null}
        onSubmit={vi.fn().mockResolvedValue(true)}
        onCancel={onCancel}
      />,
    );

    const input = screen.getByLabelText("密码") as HTMLInputElement;
    await user.type(input, "secret-fixture");
    await user.click(screen.getByRole("button", { name: "取消" }));

    expect(input.value).toBe("");
    expect(onCancel).toHaveBeenCalled();
  });

  it("asks for a passphrase, not key material, for private-key hosts", async () => {
    render(
      <CredentialDialog
        hostLabel="demo"
        authKind="privateKey"
        busy={false}
        error={null}
        onSubmit={vi.fn().mockResolvedValue(true)}
        onCancel={vi.fn()}
      />,
    );

    expect(screen.getByLabelText("私钥口令")).toBeInTheDocument();
    // No textarea: the key file content must never be pasted into this app.
    expect(document.querySelector("textarea")).toBeNull();
    expect(screen.getByText(/私钥文件本身始终留在磁盘上/)).toBeInTheDocument();
  });

  it("does not submit an empty secret", async () => {
    const user = userEvent.setup();
    const onSubmit = vi.fn().mockResolvedValue(true);
    render(
      <CredentialDialog
        hostLabel="demo"
        authKind="password"
        busy={false}
        error={null}
        onSubmit={onSubmit}
        onCancel={vi.fn()}
      />,
    );

    await user.click(screen.getByRole("button", { name: "连接" }));
    expect(onSubmit).not.toHaveBeenCalled();
  });

  it("writes nothing to storage", async () => {
    const user = userEvent.setup();
    render(
      <CredentialDialog
        hostLabel="demo"
        authKind="password"
        busy={false}
        error={null}
        onSubmit={vi.fn().mockResolvedValue(true)}
        onCancel={vi.fn()}
      />,
    );

    await user.type(screen.getByLabelText("密码"), "secret-fixture");
    await user.click(screen.getByRole("button", { name: "连接" }));

    expect(localStorage.length).toBe(0);
    expect(sessionStorage.length).toBe(0);
  });
});
