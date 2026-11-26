import { describe, expect, it } from "vitest";

import type { AiEvent } from "../../bindings";
import { orderedAiReceiver } from "./ai-sequence";

describe("AI channel sequencing", () => {
  it("ignores duplicates, late sequences, wrong runs and all events after finish", () => {
    const received: AiEvent[] = [];
    const handler = orderedAiReceiver((event) => received.push(event));
    const base = { runId: "opaque-run", at: "2026-11-25T08:30:00.000Z" };
    handler({ ...base, seq: 2, type: "assistantDelta", text: "not-started" });
    handler({ ...base, seq: 1, type: "runStarted", conversationId: "opaque-conversation" });
    handler({ ...base, seq: 2, type: "assistantDelta", text: "first" });
    handler({ ...base, seq: 2, type: "assistantDelta", text: "duplicate" });
    handler({ ...base, seq: 1, type: "assistantDelta", text: "late" });
    handler({ ...base, runId: "another-run", seq: 3, type: "assistantDelta", text: "wrong-run" });
    handler({ ...base, seq: 3, type: "runFinished", status: "completed", error: null });
    handler({ ...base, seq: 4, type: "runFinished", status: "completed", error: null });
    handler({ ...base, seq: 5, type: "assistantDelta", text: "after-finish" });
    expect(received.map((event) => event.type)).toEqual(["runStarted", "assistantDelta", "runFinished"]);
  });
});
