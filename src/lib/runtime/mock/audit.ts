import type { AuditEntry, AuditQuery, AuditVerification } from "../../../bindings";
import { commandError } from "../../errors";
import type { MockFaults } from "./faults";
import { assertKnownFields, clone, id, timestamp, validateInteger } from "./support";

type EntryInput = Pick<AuditEntry, "kind" | "actor" | "outcome"> & Partial<Omit<AuditEntry, "entryId" | "seq" | "at" | "hashVersion" | "prevHash" | "hash">>;

export function createAudit(options: {
  faults: () => MockFaults;
  appended: (event: import("../../../bindings").AuditAppendedEvent) => void;
}) {
  const entries: AuditEntry[] = [];
  const cursors = new Map<string, { before: number; filters: string }>();

  function requireStorage() {
    if (options.faults().auditUnavailable) throw commandError("auditUnavailable", true);
  }

  return {
    dispose() {
      entries.length = 0;
      cursors.clear();
    },
    requireApprovalStorage() {
      requireStorage();
      if (options.faults().auditKeyUnavailable) throw commandError("auditKeyUnavailable", true);
    },
    append(input: EntryInput) {
      // These are in-memory fixture records, NOT an audit writer or HMAC chain.
      // The fake hashes deliberately contain no command-dependent calculation.
      const seq = entries.length + 1;
      const entry: AuditEntry = {
        entryId: id(), seq, at: timestamp(), kind: input.kind, actor: input.actor,
        sessionId: input.sessionId ?? null, hostId: input.hostId ?? null,
        conversationId: input.conversationId ?? null, proposalId: input.proposalId ?? null,
        command: input.command ?? null, commandHash: input.commandHash ?? null,
        riskLevel: input.riskLevel ?? null, capabilities: [...(input.capabilities ?? [])],
        decision: input.decision ?? null, effectiveScope: input.effectiveScope ?? null,
        confirmedBy: input.confirmedBy ?? null, exitCode: input.exitCode ?? null,
        durationMs: input.durationMs ?? null, outcome: input.outcome,
        hashVersion: 1, prevHash: entries.at(-1)?.hash ?? "0".repeat(64),
        hash: seq.toString(16).padStart(64, "0"),
      };
      entries.push(entry);
      options.appended({ entryId: entry.entryId, seq: entry.seq, at: entry.at });
      return clone(entry);
    },
    commands: {
      auditList: async (query: AuditQuery) => {
        requireStorage();
        assertKnownFields(query, ["hostId", "sessionId", "kind", "outcome", "from", "to", "cursor", "limit"] satisfies Array<keyof AuditQuery>);
        if (!query || typeof query !== "object") throw commandError("invalidArgument");
        // Matches the Rust side (`audit::store::MAX_LIMIT`) and contract §10.
        const limit = validateInteger(query.limit ?? 50, 1, 200, "limit");
        for (const field of ["from", "to"] as const) {
          if (query[field] != null && !Number.isFinite(Date.parse(query[field]!))) {
            throw commandError("invalidArgument", false, { field });
          }
        }
        if (query.from && query.to && Date.parse(query.from) > Date.parse(query.to)) throw commandError("invalidArgument");
        const filters = JSON.stringify([query.hostId ?? null, query.sessionId ?? null, query.kind ?? null, query.outcome ?? null, query.from ?? null, query.to ?? null]);
        const cursor = query.cursor ? cursors.get(query.cursor) : null;
        if (query.cursor && (!cursor || cursor.filters !== filters)) throw commandError("invalidArgument", false, { field: "cursor" });
        const filtered = entries.filter((entry) =>
          (!query.hostId || entry.hostId === query.hostId) &&
          (!query.sessionId || entry.sessionId === query.sessionId) &&
          (!query.kind || entry.kind === query.kind) &&
          (!query.outcome || entry.outcome === query.outcome) &&
          (!query.from || Date.parse(entry.at) >= Date.parse(query.from)) &&
          (!query.to || Date.parse(entry.at) <= Date.parse(query.to)) &&
          (!cursor || entry.seq < cursor.before),
        ).reverse();
        const page = filtered.slice(0, limit);
        let nextCursor: string | null = null;
        if (filtered.length > limit) {
          nextCursor = id();
          cursors.set(nextCursor, { before: page.at(-1)!.seq, filters });
        }
        return { entries: clone(page), nextCursor };
      },
      auditGet: async (entryId: string) => {
        requireStorage();
        const entry = entries.find((value) => value.entryId === entryId);
        if (!entry) throw commandError("notFound");
        return clone(entry);
      },
      auditVerify: async (): Promise<AuditVerification> => {
        requireStorage();
        const faults = options.faults();
        return {
          valid: !faults.auditBroken && !faults.auditKeyUnavailable,
          checkedEntries: entries.length,
          firstBrokenSeq: faults.auditBroken && entries.length ? entries[0].seq : null,
          keyAvailable: !faults.auditKeyUnavailable, checkedAt: timestamp(),
        };
      },
    },
  };
}

export type MockAudit = ReturnType<typeof createAudit>;
