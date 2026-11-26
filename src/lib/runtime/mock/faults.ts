/** Development-only fixtures, not additional IPC commands or policy controls. */
export type MockFaults = {
  connection: "none" | "hostUnreachable" | "authFailed" | "timeout";
  hostKey: "normal" | "unknown" | "changed";
  proposal: "low" | "medium" | "high" | "critical" | "unknown";
  model: "none" | "providerRateLimited" | "providerUnavailable" | "providerAuthFailed";
  confirmationUnavailable: boolean;
  auditUnavailable: boolean;
  auditKeyUnavailable: boolean;
  auditBroken: boolean;
  commandChanged: boolean;
};

export function createFaults() {
  let state: MockFaults = {
    connection: "none",
    hostKey: "normal",
    proposal: "medium",
    model: "none",
    confirmationUnavailable: false,
    auditUnavailable: false,
    auditKeyUnavailable: false,
    auditBroken: false,
    commandChanged: false,
  };

  return {
    get: () => ({ ...state }),
    set(patch: Partial<MockFaults>) {
      state = { ...state, ...patch };
    },
  };
}
