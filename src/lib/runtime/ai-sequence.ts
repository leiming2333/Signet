import type { AiEvent } from "../../bindings";

/** Per-channel metadata only. No AI text is retained by this ordering guard. */
export function orderedAiReceiver(handler: (event: AiEvent) => void) {
  let runId: string | null = null;
  let lastSeq = 0;
  let finished = false;

  return (event: AiEvent) => {
    if (finished || !Number.isSafeInteger(event.seq) || event.seq <= lastSeq) return;
    if (runId === null) {
      if (event.type !== "runStarted" || event.seq !== 1) return;
      runId = event.runId;
    }
    if (event.runId !== runId) return;
    lastSeq = event.seq;
    if (event.type === "runFinished") finished = true;
    handler(event);
  };
}
