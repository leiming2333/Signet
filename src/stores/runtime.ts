import { create } from "zustand";

import { toErrorView, type ErrorView } from "../lib/errors";
import { createRuntime, type Runtime } from "../lib/runtime";

type RuntimeStatus = "idle" | "loading" | "ready" | "error";

type RuntimeState = {
  status: RuntimeStatus;
  runtime: Runtime | null;
  error: ErrorView | null;
  initialize: () => Promise<void>;
  dispose: () => void;
};

let initToken = 0;

/**
 * Owns the single selected backend client. It never falls back to mock after a
 * real-mode failure: a failed initialization stays visible as an error state.
 */
export const useRuntimeStore = create<RuntimeState>()((set, get) => ({
  status: "idle",
  runtime: null,
  error: null,

  async initialize() {
    // Guard before taking a token. StrictMode can call this twice in the same
    // tick; incrementing first would orphan the only in-flight initialization.
    const current = get();
    if (current.status === "loading" || current.status === "ready") return;
    const token = ++initToken;
    set({ status: "loading", error: null });
    try {
      const runtime = await createRuntime();
      if (token !== initToken) {
        runtime.client.dispose();
        return;
      }
      set({ status: "ready", runtime, error: null });
    } catch (reason) {
      if (token !== initToken) return;
      set({ status: "error", runtime: null, error: toErrorView(reason) });
    }
  },

  dispose() {
    initToken += 1;
    const runtime = get().runtime;
    runtime?.client.dispose();
    set({ status: "idle", runtime: null, error: null });
  },
}));
