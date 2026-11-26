import { describe, expect, it } from "vitest";

import { createRuntime, selectRuntimeMode } from "./index";

describe("runtime selection", () => {
  it("defaults to mock in development and real in production", () => {
    expect(selectRuntimeMode(undefined, true)).toBe("mock");
    expect(selectRuntimeMode(undefined, false)).toBe("real");
    expect(selectRuntimeMode("real", true)).toBe("real");
    expect(() => selectRuntimeMode("anything-else", true)).toThrow();
  });

  it("runs mock in a browser without Tauri globals", async () => {
    const runtime = await createRuntime({ mode: "mock", development: true });
    expect(runtime.mode).toBe("mock");
    expect(await runtime.client.commands.hostsList()).toHaveLength(1);
    expect(runtime.mockConfirmation).not.toBeNull();
    runtime.client.dispose();
    await expect(runtime.client.commands.hostsList()).rejects.toMatchObject({ code: "unavailable" });
  });

  it("fails closed instead of falling back when real contract is not ready", async () => {
    const runtime = await createRuntime({ mode: "real", development: true });
    expect(runtime.mode).toBe("real");
    expect(runtime.mockConfirmation).toBeNull();
    expect(runtime.mockControls).toBeNull();
    await expect(runtime.client.commands.hostsList()).rejects.toMatchObject({ code: "unavailable" });
    await expect(runtime.client.events.sessionStatus.listen(() => {})).rejects.toMatchObject({ code: "unavailable" });
    expect(() => runtime.client.channels.terminal(() => {})).toThrow();
    runtime.client.dispose();
  });
});
