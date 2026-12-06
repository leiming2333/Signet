import type {
  CommandError, HostConnection, HostKeyChallenge, HostKeyDecision, SessionInfo,
  SessionState, SessionStatusEvent, SessionStatusReason, SessionSummary,
} from "../../../bindings";
import { commandError } from "../../errors";
import type { MockAudit } from "./audit";
import type { MockFaults } from "./faults";
import type { MockHosts } from "./hosts";
import { APPROVAL_TTL_MS, clone, id, timestamp, type Scheduler } from "./support";

type SessionRecord = {
  info: SessionInfo;
  state: SessionState;
  error: CommandError | null;
  attempt: number;
  retired: boolean;
};

type ChallengeRecord = {
  challenge: HostKeyChallenge;
  hostId: string;
  target: string;
  cancelExpiry: () => void;
};

export function createSessions(options: {
  hosts: MockHosts;
  faults: () => MockFaults;
  scheduler: Scheduler;
  audit: MockAudit;
  status: (payload: SessionStatusEvent) => void;
  invalidate: (sessionId: string, reason: "disconnected" | "replaced" | "closed") => void;
}) {
  const records = new Map<string, SessionRecord>();
  const challenges = new Map<string, ChallengeRecord>();
  const expiredChallenges = new Set<string>();
  const fingerprint = "SHA256:SignetMockFingerprintNotARealHostKey000000000";
  const target = (hostId: string) => {
    const host = options.hosts.get(hostId);
    return JSON.stringify([host.host, host.port, host.username, host.authKind, host.keyPath]);
  };

  function get(sessionId: string) {
    const record = records.get(sessionId);
    if (!record) throw commandError("notFound", false, { sessionId });
    return record;
  }

  function emit(record: SessionRecord, state: SessionState, reason: SessionStatusReason | null = null, error: CommandError | null = null) {
    record.state = state;
    record.error = error;
    options.status({ sessionId: record.info.sessionId, hostId: record.info.hostId, state, reason, error, attempt: record.attempt, at: timestamp() });
  }

  function inUse(hostId: string) {
    return [...records.values()].some((record) => record.info.hostId === hostId &&
      !record.retired && ["connected", "connecting", "reconnecting"].includes(record.state));
  }

  function checkConnection(hostId: string) {
    const host = options.hosts.get(hostId);
    if (host.authKind === "password" && !host.credential.configured) throw commandError("credentialRequired", false, { hostId, authKind: host.authKind });
    const fault = options.faults().connection;
    if (fault !== "none") throw commandError(fault, fault !== "authFailed", { hostId });
  }

  function establish(hostId: string, attempt = 0): SessionInfo {
    const host = options.hosts.get(hostId);
    const info: SessionInfo = {
      sessionId: id(), hostId, host: host.host, port: host.port, username: host.username,
      fingerprintSha256: host.knownHostFingerprint, connectedAt: timestamp(),
    };
    const record: SessionRecord = { info, state: "connecting", error: null, attempt, retired: false };
    records.set(info.sessionId, record);
    emit(record, "connecting");
    host.lastConnectedAt = info.connectedAt;
    emit(record, "connected");
    options.audit.append({ kind: "connection", actor: "human", outcome: "connected", sessionId: info.sessionId, hostId });
    return clone(info);
  }

  function invalidateChallenges(hostId: string) {
    for (const [challengeId, record] of challenges) {
      if (record.hostId !== hostId) continue;
      record.cancelExpiry();
      challenges.delete(challengeId);
    }
  }

  return {
    inUse,
    invalidateChallenges,
    dispose() {
      for (const challenge of challenges.values()) challenge.cancelExpiry();
      challenges.clear();
      expiredChallenges.clear();
      records.clear();
    },
    exists: (sessionId: string) => records.has(sessionId) && !records.get(sessionId)!.retired,
    requireConnected(sessionId: string): SessionInfo {
      const record = records.get(sessionId);
      if (!record || record.retired || record.state !== "connected") throw commandError("notConnected", true, { sessionId });
      return clone(record.info);
    },
    connectionForHost(hostId: string): HostConnection {
      const candidates = [...records.values()].filter((record) => record.info.hostId === hostId);
      const record = candidates.find((value) => !value.retired && value.state === "connected") ?? candidates.at(-1);
      if (!record) return { state: "idle", sessionId: null, errorCode: null, errorMessage: null };
      const state = record.state === "reconnecting" ? "connecting" : record.state === "closed" ? "idle" : record.state;
      return { state, sessionId: state === "idle" ? null : record.info.sessionId, errorCode: record.error?.code ?? null, errorMessage: record.error?.message ?? null };
    },
    disconnect(sessionId: string) {
      const record = get(sessionId);
      if (record.state !== "connected") return;
      emit(record, "disconnected", "network", commandError("notConnected", true, { sessionId }));
      options.invalidate(sessionId, "disconnected");
      options.audit.append({ kind: "connection", actor: "system", outcome: "disconnected", hostId: record.info.hostId, sessionId });
    },
    commands: {
      sessionsList: async (): Promise<SessionSummary[]> => [...records.values()].map((record) => ({
        sessionId: record.info.sessionId, hostId: record.info.hostId, host: record.info.host,
        username: record.info.username, state: record.state, connectedAt: record.info.connectedAt,
        lastError: clone(record.error),
      })),
      sessionConnect: async (hostId: string) => {
        options.hosts.get(hostId);
        const current = [...records.values()].find((record) => record.info.hostId === hostId && record.state === "connected" && !record.retired);
        if (current) return { status: "connected" as const, session: clone(current.info) };
        checkConnection(hostId);
        if (inUse(hostId)) throw commandError("sessionBusy", true, { hostId });
        const host = options.hosts.get(hostId);
        const keyState = options.faults().hostKey;
        if (!host.knownHostFingerprint || keyState !== "normal") {
          invalidateChallenges(hostId);
          const challenge: HostKeyChallenge = {
            challengeId: id(), host: host.host, port: host.port, keyType: "ssh-ed25519",
            fingerprintSha256: fingerprint, publicKey: "ssh-ed25519 Signet-MOCK-PUBLIC-KEY-NOT-FOR-AUTHENTICATION",
            reason: keyState === "changed" ? "changed" : "unknown",
            allowedDecisions: keyState === "changed" ? ["reject"] : ["trustAndSave", "reject"],
            expiresAt: new Date(Date.now() + APPROVAL_TTL_MS).toISOString(),
          };
          const cancelExpiry = options.scheduler.schedule(APPROVAL_TTL_MS, () => {
            challenges.delete(challenge.challengeId);
            expiredChallenges.add(challenge.challengeId);
            if (expiredChallenges.size > 100) expiredChallenges.delete(expiredChallenges.values().next().value!);
          });
          challenges.set(challenge.challengeId, { challenge, hostId, target: target(hostId), cancelExpiry });
          return { status: "hostKeyChallenge" as const, challenge: clone(challenge) };
        }
        return { status: "connected" as const, session: establish(hostId) };
      },
      sessionResolveHostKey: async (challengeId: string, decision: HostKeyDecision) => {
        const record = challenges.get(challengeId);
        if (!record) throw commandError(expiredChallenges.has(challengeId) ? "challengeExpired" : "challengeNotFound", expiredChallenges.has(challengeId));
        if (Date.now() >= Date.parse(record.challenge.expiresAt)) throw commandError("challengeExpired", true);
        if (!record.challenge.allowedDecisions.includes(decision)) throw commandError("decisionNotAllowed");
        record.cancelExpiry();
        challenges.delete(challengeId);
        if (decision === "reject") return { status: "rejected" as const };
        if (target(record.hostId) !== record.target) throw commandError("challengeNotFound");
        // The fixed unknown-key fixture is pinned by the challenge. Switching
        // to the changed-key fixture before resolution must hard-reject it.
        if (options.faults().hostKey === "changed") throw commandError("hostKeyChanged");
        checkConnection(record.hostId);
        if (inUse(record.hostId)) throw commandError("sessionBusy", true);
        options.hosts.get(record.hostId).knownHostFingerprint = record.challenge.fingerprintSha256;
        return { status: "connected" as const, session: establish(record.hostId) };
      },
      sessionReconnect: async (sessionId: string) => {
        const record = get(sessionId);
        record.attempt += 1;
        record.retired = true;
        emit(record, "reconnecting", "user");
        options.invalidate(sessionId, "replaced");
        try {
          if (inUse(record.info.hostId)) throw commandError("sessionBusy", true);
          checkConnection(record.info.hostId);
          if (options.faults().hostKey === "changed") throw commandError("hostKeyChanged");
          const host = options.hosts.get(record.info.hostId);
          // session_reconnect cannot return a new TOFU challenge. Do not silently
          // trust a newly edited destination or an unknown-key fixture here.
          if (options.faults().hostKey === "unknown" || !host.knownHostFingerprint ||
            host.host !== record.info.host || host.port !== record.info.port) {
            throw commandError("reconnectFailed", true);
          }
          const session = establish(record.info.hostId, record.attempt);
          emit(record, "closed", "user");
          records.delete(sessionId);
          return session;
        } catch (error) {
          emit(record, "failed", "network", error as CommandError);
          // Retain a non-executable reconnect handle so a failed attempt can be
          // retried after credentials/network recover. All old resources died.
          throw error;
        }
      },
      sessionClose: async (sessionId: string) => {
        const record = records.get(sessionId);
        if (!record) return null;
        record.retired = true;
        options.invalidate(sessionId, "closed");
        emit(record, "closed", "user");
        records.delete(sessionId);
        options.audit.append({ kind: "connection", actor: "human", outcome: "disconnected", hostId: record.info.hostId, sessionId });
        return null;
      },
    },
  };
}

export type MockSessions = ReturnType<typeof createSessions>;
