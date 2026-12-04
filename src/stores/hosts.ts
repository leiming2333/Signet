import { create } from "zustand";

import type { HostConnection, HostDetail, HostInput, HostSummary, SessionStatusEvent } from "../bindings";
import { commandError, toErrorView, type ErrorView } from "../lib/errors";
import type { BackendClient } from "../lib/runtime/types";
import { useRuntimeStore } from "./runtime";

type HostsStatus = "idle" | "loading" | "ready" | "error";

type Mutation = {
  kind: "create" | "update" | "delete" | "clearCredential" | "closeSession";
  hostId: string | null;
};

type HostsState = {
  status: HostsStatus;
  hosts: HostSummary[];
  error: ErrorView | null;
  mutation: Mutation | null;
  load: () => Promise<void>;
  create: (input: HostInput) => Promise<boolean>;
  update: (hostId: string, input: HostInput) => Promise<boolean>;
  remove: (hostId: string) => Promise<boolean>;
  clearCredential: (hostId: string) => Promise<boolean>;
  closeSession: (hostId: string, sessionId: string) => Promise<boolean>;
  applySessionStatus: (event: SessionStatusEvent) => void;
  loadDetail: (hostId: string) => Promise<HostDetail | null>;
  clearError: () => void;
  reset: () => void;
};

const initialState = {
  status: "idle" as const,
  hosts: [] as HostSummary[],
  error: null,
  mutation: null,
};

let loadToken = 0;

function currentClient(): BackendClient {
  const runtime = useRuntimeStore.getState().runtime;
  if (!runtime) throw commandError("unavailable", true);
  return runtime.client;
}

function summaryOf(detail: HostDetail): HostSummary {
  const { keyPath: _keyPath, createdAt: _createdAt, ...summary } = detail;
  return summary;
}

/**
 * Session events only carry the session state; host metadata stays as loaded.
 * `closed` means the host has no session at all, so its id is dropped.
 */
function connectionFromSession(event: SessionStatusEvent): HostConnection {
  const state: HostConnection["state"] =
    event.state === "connecting" || event.state === "reconnecting"
      ? "connecting"
      : event.state === "connected"
        ? "connected"
        : event.state === "disconnected"
          ? "disconnected"
          : event.state === "failed"
            ? "failed"
            : "idle";
  return {
    state,
    sessionId: state === "idle" ? null : event.sessionId,
    errorCode: event.error?.code ?? null,
    errorMessage: event.error?.message ?? null,
  };
}

/**
 * Host metadata only. Passwords, passphrases and private key material are never
 * accepted or stored here; credential entry belongs to the connect flow.
 */
export const useHostsStore = create<HostsState>()((set, get) => {
  async function mutate(
    kind: Mutation["kind"],
    hostId: string | null,
    action: (client: BackendClient) => Promise<HostDetail | null>,
  ): Promise<boolean> {
    if (get().mutation) return false;
    let client: BackendClient;
    try {
      client = currentClient();
    } catch (reason) {
      set({ error: toErrorView(reason) });
      return false;
    }
    set({ mutation: { kind, hostId }, error: null });
    try {
      const detail = await action(client);
      // A reset or runtime switch while the call was in flight must not write
      // old-backend data into the new session's store.
      if (useRuntimeStore.getState().runtime?.client !== client) {
        set({ mutation: null });
        return false;
      }
      set((state) => {
        const hosts = detail
          ? state.hosts.some((host) => host.hostId === detail.hostId)
            ? state.hosts.map((host) => (host.hostId === detail.hostId ? summaryOf(detail) : host))
            : [...state.hosts, summaryOf(detail)]
          : state.hosts.filter((host) => host.hostId !== hostId);
        return { hosts, status: "ready", mutation: null, error: null };
      });
      return true;
    } catch (reason) {
      set({ mutation: null, error: toErrorView(reason) });
      return false;
    }
  }

  return {
    ...initialState,

    async load() {
      const token = ++loadToken;
      set({ status: "loading", error: null });
      try {
        const client = currentClient();
        const hosts = await client.commands.hostsList();
        if (token !== loadToken) return;
        set({ status: "ready", hosts, error: null });
      } catch (reason) {
        if (token !== loadToken) return;
        set({ status: "error", hosts: [], error: toErrorView(reason) });
      }
    },

    create: (input) => mutate("create", null, (client) => client.commands.hostsCreate(input)),

    update: (hostId, input) => mutate("update", hostId, (client) => client.commands.hostsUpdate(hostId, input)),

    remove: (hostId) => mutate("delete", hostId, async (client) => {
      await client.commands.hostsDelete(hostId);
      return null;
    }),

    async clearCredential(hostId) {
      if (get().mutation) return false;
      let client: BackendClient;
      try {
        client = currentClient();
      } catch (reason) {
        set({ error: toErrorView(reason) });
        return false;
      }
      set({ mutation: { kind: "clearCredential", hostId }, error: null });
      try {
        await client.commands.hostsCredentialsClear(hostId);
        if (useRuntimeStore.getState().runtime?.client !== client) {
          set({ mutation: null });
          return false;
        }
        // Only the contract-visible flags change; no secret ever reaches here.
        set((state) => ({
          hosts: state.hosts.map((host) => host.hostId === hostId
            ? { ...host, credential: { configured: false, persisted: false } }
            : host),
          mutation: null,
          error: null,
        }));
        return true;
      } catch (reason) {
        set({ mutation: null, error: toErrorView(reason) });
        return false;
      }
    },

    async closeSession(hostId, sessionId) {
      if (get().mutation) return false;
      let client: BackendClient;
      try {
        client = currentClient();
      } catch (reason) {
        set({ error: toErrorView(reason) });
        return false;
      }
      set({ mutation: { kind: "closeSession", hostId }, error: null });
      try {
        // `session_close` is idempotent; a stale id is not an error.
        await client.commands.sessionClose(sessionId);
        if (useRuntimeStore.getState().runtime?.client !== client) {
          set({ mutation: null });
          return false;
        }
        // Connection state is derived from the session table, so a closed
        // session is idle. The host, fingerprint and credentials are untouched.
        set((state) => ({
          hosts: state.hosts.map((host) => host.hostId === hostId
            ? {
                ...host,
                connection: { state: "idle" as const, sessionId: null, errorCode: null, errorMessage: null },
              }
            : host),
          mutation: null,
          error: null,
        }));
        return true;
      } catch (reason) {
        set({ mutation: null, error: toErrorView(reason) });
        return false;
      }
    },

    async loadDetail(hostId) {
      try {
        return await currentClient().commands.hostsGet(hostId);
      } catch (reason) {
        set({ error: toErrorView(reason) });
        return null;
      }
    },

    applySessionStatus(event) {
      const current = get().hosts;
      const index = current.findIndex((host) => host.hostId === event.hostId);
      if (index < 0) return;
      const host = current[index];
      const currentId = host.connection.sessionId;
      const announcesLiveSession = event.state === "connecting" || event.state === "reconnecting" || event.state === "connected";
      // A late `closed`/`disconnected` event from a replaced session must not
      // overwrite the new session that is already shown for this host.
      if (currentId && currentId !== event.sessionId && !announcesLiveSession) return;
      const connection = connectionFromSession(event);
      if (
        host.connection.state === connection.state &&
        host.connection.sessionId === connection.sessionId &&
        host.connection.errorCode === connection.errorCode &&
        host.connection.errorMessage === connection.errorMessage
      ) return;
      set((state) => ({
        hosts: state.hosts.map((item) => (item.hostId === event.hostId ? { ...item, connection } : item)),
      }));
    },

    clearError() {
      set({ error: null });
    },

    reset() {
      loadToken += 1;
      set({ ...initialState });
    },
  };
});
