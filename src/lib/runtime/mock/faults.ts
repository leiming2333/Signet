/** Development-only fixtures, not additional IPC commands or policy controls. */
export type MockFaults = {
  connection: "none" | "hostUnreachable" | "authFailed" | "timeout";
  hostKey: "normal" | "unknown" | "changed";
  proposal: "low" | "medium" | "high" | "critical" | "unknown";
  model: "none" | "providerRateLimited" | "providerUnavailable" | "providerAuthFailed";
  /**
   * Simulates the OS keychain rejecting a write. Without it the
   * `credentialStoreUnavailable` recovery path — the one that tells the user to
   * fall back to "this session only" — was never exercised by any test.
   */
  credentialStore: "available" | "unavailable";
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
    credentialStore: "available",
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
