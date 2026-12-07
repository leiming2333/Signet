import { vi } from "vitest";

import type { AiEvent, CommandProposal } from "../bindings";
import { createMockRuntime } from "../lib/runtime/mock";

export function mockRuntime() {
  return createMockRuntime({ seed: false, development: true });
}

export async function connected(runtime: ReturnType<typeof mockRuntime>) {
  const host = await runtime.client.commands.hostsCreate({
    label: "测试主机", host: "test.example", port: 22, username: "tester",
    authKind: "privateKey", keyPath: "~/.ssh/test-fixture",
  });
  const result = await runtime.client.commands.sessionConnect(host.hostId);
  if (result.status !== "hostKeyChallenge") throw new Error("Expected mock challenge");
  const accepted = await runtime.client.commands.sessionResolveHostKey(result.challenge.challengeId, "trustAndSave");
  if (accepted.status !== "connected") throw new Error("Expected mock session");
  return { host, session: accepted.session };
}

export async function proposal(
  runtime: ReturnType<typeof mockRuntime>, sessionId: string,
  risk: "low" | "medium" | "high" | "critical" | "unknown" = "critical",
) {
  runtime.controls!.setFaults({ proposal: risk });
  const events: AiEvent[] = [];
  const channel = runtime.client.channels.ai((event) => events.push(event));
  const run = await runtime.client.commands.aiSendMessage(sessionId, "固定测试问题", channel, null, null);
  await vi.advanceTimersByTimeAsync(35);
  const created = events.find((event): event is Extract<AiEvent, { type: "proposalCreated" }> => event.type === "proposalCreated");
  if (!created) throw new Error("Expected fixed mock proposal");
  return { proposal: created.proposal as CommandProposal, events, channel, run };
}
