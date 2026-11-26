import { createStore } from "zustand/vanilla";

import type {
  ApprovalDecisionKind,
  CommandError,
  CommandProposal,
  HostSummary,
} from "../../../bindings";
import { commandError } from "../../errors";
import { clone, id } from "./support";

/** Local mock UI data. This is NOT an IPC event or a production confirmation. */
export type MockConfirmationRequest = {
  requestId: string;
  proposal: CommandProposal;
  host: HostSummary;
  requestedDecision: ApprovalDecisionKind;
};

export function createMockConfirmation() {
  const store = createStore<{ pending: MockConfirmationRequest | null }>(() => ({
    pending: null,
  }));
  let hosts = 0;
  let active: {
    requestId: string;
    proposalId: string;
    resolve: (decision: ApprovalDecisionKind) => void;
    reject: (error: CommandError) => void;
  } | null = null;

  const clear = () => {
    const previous = active;
    active = null;
    store.setState({ pending: null });
    return previous;
  };

  return {
    store,
    attachHost() {
      hosts += 1;
      let attached = true;
      return () => {
        if (!attached) return;
        attached = false;
        hosts -= 1;
        if (hosts === 0) clear()?.resolve("deny");
      };
    },
    request(
      proposal: CommandProposal,
      host: HostSummary,
      requestedDecision: ApprovalDecisionKind,
    ): Promise<ApprovalDecisionKind> {
      if (hosts === 0) return Promise.reject(commandError("unavailable", true));
      if (active) return Promise.reject(commandError("conflict"));

      const requestId = id();
      return new Promise((resolve, reject) => {
        active = { requestId, proposalId: proposal.proposalId, resolve, reject };
        store.setState({
          pending: { requestId, proposal: clone(proposal), host: clone(host), requestedDecision },
        });
      });
    },
    respond(requestId: string, decision: ApprovalDecisionKind): boolean {
      const pending = store.getState().pending;
      if (!active || active.requestId !== requestId || !pending) return false;
      if (!pending.proposal.risk.allowedDecisions.includes(decision)) return false;
      clear()?.resolve(decision);
      return true;
    },
    unavailable(requestId: string) {
      if (active?.requestId === requestId) {
        clear()?.reject(commandError("unavailable", true));
      }
    },
    invalidate(proposalId: string, error: CommandError) {
      if (active?.proposalId === proposalId) clear()?.reject(error);
    },
    dispose() {
      clear()?.reject(commandError("unavailable", true));
      hosts = 0;
    },
  };
}

export type MockConfirmation = ReturnType<typeof createMockConfirmation>;
