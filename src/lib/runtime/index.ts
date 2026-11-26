import { commandError } from "../errors";
import { createMockRuntime, type MockRuntime } from "./mock";
import type { MockConfirmation } from "./mock/confirmation";
import type { BackendClient, RuntimeMode } from "./types";

export type Runtime = {
  mode: RuntimeMode;
  client: BackendClient;
  mockConfirmation: MockConfirmation | null;
  mockControls: MockRuntime["controls"];
};

export function selectRuntimeMode(value: string | undefined, development: boolean): RuntimeMode {
  if (value === undefined || value === "") return development ? "mock" : "real";
  if (value === "mock" || value === "real") return value;
  throw commandError("invalidArgument", false, { field: "backendMode" });
}

/** Explicit selection; never fall back to mock when the real backend fails. */
export async function createRuntime(options: {
  mode?: string;
  development?: boolean;
  seed?: boolean;
} = {}): Promise<Runtime> {
  const development = options.development ?? import.meta.env.DEV;
  const mode = selectRuntimeMode(options.mode ?? import.meta.env.VITE_BACKEND_MODE, development);
  if (mode === "mock") {
    const runtime = createMockRuntime({ seed: options.seed, development });
    return { mode, client: runtime.client, mockConfirmation: runtime.confirmation, mockControls: runtime.controls };
  }
  // The real bindings module is never evaluated by a mock-only browser run.
  const { createRealClient } = await import("./real");
  return { mode, client: createRealClient(), mockConfirmation: null, mockControls: null };
}

export type { BackendClient, RuntimeChannel, RuntimeMode } from "./types";
