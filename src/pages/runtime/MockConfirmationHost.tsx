import { useEffect } from "react";
import { useStore } from "zustand";

import MockConfirmationDialog from "../../components/runtime/MockConfirmationDialog";
import type { MockConfirmation } from "../../lib/runtime/mock/confirmation";

/** Container for the local mock confirmation; production never mounts this. */
export default function MockConfirmationHost({ confirmation }: { confirmation: MockConfirmation }) {
  const pending = useStore(confirmation.store, (state) => state.pending);
  useEffect(() => confirmation.attachHost(), [confirmation]);

  return pending ? (
    <MockConfirmationDialog key={pending.requestId} request={pending} onDecision={confirmation.respond} onUnavailable={confirmation.unavailable} />
  ) : null;
}
