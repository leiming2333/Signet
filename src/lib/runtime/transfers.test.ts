import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import type { DownloadEvent, UploadEvent } from "../../bindings";
import { connected, mockRuntime } from "../../test/runtime-helpers";
import type { MockRuntime } from "./mock";

/**
 * Upload, download and directory browsing against the in-memory adapter
 * (`contract.md` §6.7, §6.8, §8.3).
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

describe("mock browsing and downloads", () => {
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

  async function download(
    sessionId: string,
    remotePath = "/home/demo/notes.txt",
    suggestedName: string | null = "notes.txt",
  ) {
    const selection = await runtime.client.commands.transferPickSavePath(suggestedName);
    if (!selection) throw new Error("mock must return a save selection");
    const events: DownloadEvent[] = [];
    const channel = runtime.client.channels.download((event) => events.push(event));
    const info = await runtime.client.commands.downloadStart(
      sessionId,
      remotePath,
      selection.saveToken,
      channel,
    );
    return { selection, events, channel, info };
  }

  async function upload(sessionId: string) {
    const selection = await runtime.client.commands.transferPickLocalFile();
    if (!selection) throw new Error("mock must return a selection");
    const channel = runtime.client.channels.upload(() => {});
    const info = await runtime.client.commands.uploadStart(
      sessionId,
      selection.localToken,
      "~/uploads/mock-upload.bin",
      false,
      channel,
    );
    return { selection, info, channel };
  }

  it("lists a directory with entries in contract order and writes no audit", async () => {
    const { session } = await connected(runtime);

    const listing = await runtime.client.commands.remoteListDir(session.sessionId, "~");

    expect(listing.path).toBe("/home/demo");
    expect(listing.parentPath).toBe("/home");
    expect(listing.truncated).toBe(false);
    expect(listing.entries.map((entry) => entry.name)).toEqual([
      "documents",
      "logs",
      "backup.tar",
      "deploy.sh",
      "notes.txt",
    ]);
    expect(listing.entries[0]).toMatchObject({
      kind: "directory",
      sizeBytes: null,
      path: "/home/demo/documents",
    });
    expect(listing.entries[4]).toMatchObject({
      kind: "file",
      sizeBytes: 1200,
      path: "/home/demo/notes.txt",
    });
    // Browsing is metadata-only: no proposal, approval or transfer audit row.
    expect((await runtime.client.commands.auditList({ kind: "fileTransfer" })).entries).toHaveLength(
      0,
    );
  });

  it("rejects directory paths the backend would reject", async () => {
    const { session } = await connected(runtime);
    for (const bad of ["", "relative", "~user", "a\0b"]) {
      await expect(
        runtime.client.commands.remoteListDir(session.sessionId, bad),
      ).rejects.toMatchObject({ code: "invalidArgument" });
    }
    await expect(
      runtime.client.commands.remoteListDir(session.sessionId, "/missing"),
    ).rejects.toMatchObject({ code: "remotePathDenied" });
    // A file is not a directory.
    await expect(
      runtime.client.commands.remoteListDir(session.sessionId, "/home/demo/notes.txt"),
    ).rejects.toMatchObject({ code: "remotePathDenied" });
  });

  it("keeps browsing available while an upload owns the session slot", async () => {
    const { session } = await connected(runtime);
    await upload(session.sessionId);

    const listing = await runtime.client.commands.remoteListDir(
      session.sessionId,
      "/home/demo/logs",
    );
    expect(listing.entries.map((entry) => entry.name)).toEqual(["app.log", "error.log"]);

    await vi.advanceTimersByTimeAsync(2000);
  });

  it("streams a download and audits the direction as readFile", async () => {
    const { session } = await connected(runtime);
    const { events } = await download(session.sessionId);

    await vi.advanceTimersByTimeAsync(2000);

    expect(events[0]).toMatchObject({
      type: "started",
      remotePath: "/home/demo/notes.txt",
      sizeBytes: 1200,
    });
    expect(events.at(-1)?.type).toBe("finished");
    expect(events.filter((event) => event.type === "finished")).toHaveLength(1);
    events.forEach((event, index) => expect(event.seq).toBe(index + 1));
    const finished = events.at(-1) as Extract<DownloadEvent, { type: "finished" }>;
    expect(finished.outcome).toBe("completed");
    expect(finished.transferredBytes).toBe(1200);

    const entries = (await runtime.client.commands.auditList({ kind: "fileTransfer" })).entries;
    expect(entries.map((entry) => entry.outcome)).toEqual(["transferred", "started"]);
    expect(entries[1].command).toBe("/home/demo/notes.txt -> notes.txt");
    expect(entries[1].capabilities).toEqual(["readFile"]);
    expect((await runtime.client.commands.auditList({ kind: "approval" })).entries).toHaveLength(0);
    expect((await runtime.client.commands.auditList({ kind: "proposal" })).entries).toHaveLength(0);
  });

  it("consumes a save token once and validates the suggested name", async () => {
    const { session } = await connected(runtime);
    const { selection } = await download(session.sessionId);
    await vi.advanceTimersByTimeAsync(2000);

    await expect(
      runtime.client.commands.downloadStart(
        session.sessionId,
        "/home/demo/notes.txt",
        selection.saveToken,
        runtime.client.channels.download(() => {}),
      ),
    ).rejects.toMatchObject({ code: "invalidArgument" });

    for (const bad of ["a/b", "a\\b", ".", "..", "a\nb"]) {
      await expect(runtime.client.commands.transferPickSavePath(bad)).rejects.toMatchObject({
        code: "invalidArgument",
      });
    }
  });

  it("shares one session slot between upload and download", async () => {
    const { session } = await connected(runtime);
    await upload(session.sessionId);
    const pending = await runtime.client.commands.transferPickSavePath("notes.txt");

    // The download is refused while the upload runs, and the token survives.
    await expect(
      runtime.client.commands.downloadStart(
        session.sessionId,
        "/home/demo/notes.txt",
        pending!.saveToken,
        runtime.client.channels.download(() => {}),
      ),
    ).rejects.toMatchObject({ code: "transferBusy" });

    await vi.advanceTimersByTimeAsync(2000);
    const info = await runtime.client.commands.downloadStart(
      session.sessionId,
      "/home/demo/notes.txt",
      pending!.saveToken,
      runtime.client.channels.download(() => {}),
    );
    expect(info.fileName).toBe("notes.txt");
    await vi.advanceTimersByTimeAsync(2000);
  });

  it("refuses a download to a directory or a missing file", async () => {
    const { session } = await connected(runtime);
    for (const path of ["/home/demo", "/home/demo/missing.bin"]) {
      const selection = await runtime.client.commands.transferPickSavePath("out.bin");
      await expect(
        runtime.client.commands.downloadStart(
          session.sessionId,
          path,
          selection!.saveToken,
          runtime.client.channels.download(() => {}),
        ),
      ).rejects.toMatchObject({ code: "remotePathDenied" });
    }
  });

  it("cancels a download at the next tick exactly once", async () => {
    const { session } = await connected(runtime);
    const { events, info } = await download(
      session.sessionId,
      "/home/demo/backup.tar",
      "backup.tar",
    );
    await vi.advanceTimersByTimeAsync(80);

    await runtime.client.commands.downloadCancel(info.transferId);
    await vi.advanceTimersByTimeAsync(2000);

    const finished = events.filter(
      (event): event is Extract<DownloadEvent, { type: "finished" }> => event.type === "finished",
    );
    expect(finished).toHaveLength(1);
    expect(finished[0].outcome).toBe("cancelled");
    await expect(runtime.client.commands.downloadCancel(info.transferId)).resolves.toBeNull();
    await expect(runtime.client.commands.downloadCancel("missing")).resolves.toBeNull();
  });

  it("cancels the download when the session goes away", async () => {
    const { session } = await connected(runtime);
    const { events } = await download(session.sessionId, "/home/demo/backup.tar", "backup.tar");
    await vi.advanceTimersByTimeAsync(80);

    await runtime.client.commands.sessionClose(session.sessionId);
    await vi.advanceTimersByTimeAsync(2000);

    const finished = events.filter(
      (event): event is Extract<DownloadEvent, { type: "finished" }> => event.type === "finished",
    );
    expect(finished).toHaveLength(1);
    expect(finished[0].outcome).toBe("cancelled");

    const entries = (await runtime.client.commands.auditList({ kind: "fileTransfer" })).entries;
    expect(entries[0].outcome).toBe("cancelled");
    expect(entries.some((entry) => entry.outcome === "started")).toBe(true);
  });
});
