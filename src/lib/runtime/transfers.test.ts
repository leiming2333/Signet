import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import type { UploadEvent } from "../../bindings";
import { connected, mockRuntime } from "../../test/runtime-helpers";
import type { MockRuntime } from "./mock";

/**
 * Upload flow against the in-memory adapter (`contract.md` §6.7, §8.3).
 *
 * The mock never reads a real file and never writes anything; these tests only
 * assert the protocol shape: token single-use, one transfer per session, seq
 * ordering, a single terminal event, and cancellation.
 */
describe("mock uploads", () => {
  let runtime: MockRuntime;
  beforeEach(() => {
    vi.useFakeTimers();
    runtime = mockRuntime();
  });
  afterEach(() => {
    runtime.client.dispose();
    vi.useRealTimers();
    vi.unstubAllEnvs();
  });

  async function upload(
    sessionId: string,
    remotePath = "~/uploads/mock-upload.bin",
    overwrite = false,
  ) {
    const selection = await runtime.client.commands.transferPickLocalFile();
    if (!selection) throw new Error("mock must return a selection");
    const events: UploadEvent[] = [];
    const channel = runtime.client.channels.upload((event) => events.push(event));
    const info = await runtime.client.commands.uploadStart(
      sessionId,
      selection.localToken,
      remotePath,
      overwrite,
      channel,
    );
    return { selection, events, channel, info };
  }

  it("streams started, progress and exactly one finished event", async () => {
    const { session } = await connected(runtime);
    const { events, info } = await upload(session.sessionId);

    await vi.advanceTimersByTimeAsync(2000);

    expect(events[0].type).toBe("started");
    expect(events.at(-1)?.type).toBe("finished");
    expect(events.filter((event) => event.type === "finished")).toHaveLength(1);
    // `seq` is contiguous from 1, so a duplicated or reordered frame is
    // detectable by the consumer.
    events.forEach((event, index) => expect(event.seq).toBe(index + 1));
    const finished = events.at(-1) as Extract<UploadEvent, { type: "finished" }>;
    expect(finished.outcome).toBe("completed");
    expect(finished.transferredBytes).toBe(info.sizeBytes);
    // Progress is cumulative and never runs backwards.
    const progress = events.filter(
      (event): event is Extract<UploadEvent, { type: "progress" }> => event.type === "progress",
    );
    expect(progress.length).toBeGreaterThan(0);
    for (let index = 1; index < progress.length; index += 1) {
      expect(progress[index].transferredBytes).toBeGreaterThan(
        progress[index - 1].transferredBytes,
      );
    }
  });

  it("writes a fileTransfer audit row without an approval row", async () => {
    const { session } = await connected(runtime);
    await upload(session.sessionId);
    await vi.advanceTimersByTimeAsync(2000);

    const entries = (await runtime.client.commands.auditList({ kind: "fileTransfer" })).entries;
    // One `started` row and one closing row, newest first.
    expect(entries.map((entry) => entry.outcome)).toEqual(["transferred", "started"]);
    expect(entries.every((entry) => entry.actor === "human")).toBe(true);
    // An upload is a human action, not an AI proposal: no approval may exist.
    expect((await runtime.client.commands.auditList({ kind: "approval" })).entries).toHaveLength(0);
    expect((await runtime.client.commands.auditList({ kind: "proposal" })).entries).toHaveLength(0);
  });

  it("consumes a token once, so a replayed upload is rejected", async () => {
    const { session } = await connected(runtime);
    const { selection, channel } = await upload(session.sessionId);
    await vi.advanceTimersByTimeAsync(2000);
    await expect(
      runtime.client.commands.uploadStart(
        session.sessionId,
        selection.localToken,
        "~/uploads/second.bin",
        false,
        channel,
      ),
    ).rejects.toMatchObject({ code: "invalidArgument" });
  });

  it("refuses a second concurrent upload on the same session", async () => {
    const { session } = await connected(runtime);
    const first = await upload(session.sessionId);
    const second = await runtime.client.commands.transferPickLocalFile();
    await expect(
      runtime.client.commands.uploadStart(
        session.sessionId,
        second!.localToken,
        "~/uploads/two.bin",
        false,
        runtime.client.channels.upload(() => {}),
      ),
    ).rejects.toMatchObject({ code: "transferBusy" });
    expect(first.info.transferId).toBeTruthy();
  });

  it("keeps the one-shot selection when the session is already busy", async () => {
    // The backend claims the session slot before consuming the token, so a
    // `transferBusy` refusal leaves the selection usable; burning it here would
    // force the user to reopen the picker for no reason.
    const { session } = await connected(runtime);
    await upload(session.sessionId);
    const selection = await runtime.client.commands.transferPickLocalFile();
    await expect(
      runtime.client.commands.uploadStart(
        session.sessionId,
        selection!.localToken,
        "~/uploads/retry.bin",
        false,
        runtime.client.channels.upload(() => {}),
      ),
    ).rejects.toMatchObject({ code: "transferBusy" });

    // Once the first transfer finishes, the same token still works.
    await vi.advanceTimersByTimeAsync(2000);
    const info = await runtime.client.commands.uploadStart(
      session.sessionId,
      selection!.localToken,
      "~/uploads/retry.bin",
      false,
      runtime.client.channels.upload(() => {}),
    );
    expect(info.remotePath).toBe("~/uploads/retry.bin");
  });

  it("rejects remote paths the backend would reject", async () => {
    const { session } = await connected(runtime);
    for (const bad of ["", "relative.txt", "~", "/tmp/", "a\0b", "/tmp/x\n"]) {
      const selection = await runtime.client.commands.transferPickLocalFile();
      await expect(
        runtime.client.commands.uploadStart(
          session.sessionId,
          selection!.localToken,
          bad,
          false,
          runtime.client.channels.upload(() => {}),
        ),
      ).rejects.toMatchObject({ code: "invalidArgument" });
    }
  });

  it("cancels at the next tick and reports cancelled exactly once", async () => {
    const { session } = await connected(runtime);
    const { events, info } = await upload(session.sessionId);
    await vi.advanceTimersByTimeAsync(80);

    await runtime.client.commands.uploadCancel(info.transferId);
    await vi.advanceTimersByTimeAsync(2000);

    const finished = events.filter(
      (event): event is Extract<UploadEvent, { type: "finished" }> => event.type === "finished",
    );
    expect(finished).toHaveLength(1);
    expect(finished[0].outcome).toBe("cancelled");
    // Cancelling a finished or unknown id is a no-op, not an error.
    await expect(runtime.client.commands.uploadCancel(info.transferId)).resolves.toBeNull();
    await expect(runtime.client.commands.uploadCancel("missing")).resolves.toBeNull();
  });

  it("cancels the transfer when the session goes away", async () => {
    const { session } = await connected(runtime);
    const { events } = await upload(session.sessionId);
    await vi.advanceTimersByTimeAsync(80);

    await runtime.client.commands.sessionClose(session.sessionId);
    await vi.advanceTimersByTimeAsync(2000);

    const finished = events.filter(
      (event): event is Extract<UploadEvent, { type: "finished" }> => event.type === "finished",
    );
    expect(finished).toHaveLength(1);
    expect(finished[0].outcome).toBe("cancelled");

    // The closing audit row records the cancellation even though the session
    // itself has been removed: a cancelled transfer is still auditable.
    const entries = (await runtime.client.commands.auditList({ kind: "fileTransfer" })).entries;
    expect(entries[0].outcome).toBe("cancelled");
    expect(entries.some((entry) => entry.outcome === "started")).toBe(true);
  });

  it("refuses to start without a connected session", async () => {
    const selection = await runtime.client.commands.transferPickLocalFile();
    await expect(
      runtime.client.commands.uploadStart(
        "no-such-session",
        selection!.localToken,
        "/tmp/app.log",
        false,
        runtime.client.channels.upload(() => {}),
      ),
    ).rejects.toMatchObject({ code: "notConnected" });
  });
});
