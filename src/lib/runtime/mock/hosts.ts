import type {
  HostConnection,
  HostDetail,
  HostInput,
  HostSummary,
  SshConfigImportPreview,
} from "../../../bindings";
import { commandError } from "../../errors";
import { assertKnownFields, clone, id, timestamp, validateInteger } from "./support";

export type HostRecord = Omit<HostDetail, "connection">;

function validatedInput(input: HostInput): HostInput {
  assertKnownFields(input, ["label", "host", "port", "username", "authKind", "keyPath"] satisfies Array<keyof HostInput>);
  if (!input || typeof input !== "object") throw commandError("invalidArgument");
  const label = typeof input.label === "string" ? input.label.trim() : "";
  const host = typeof input.host === "string" ? input.host.trim() : "";
  const username = typeof input.username === "string" ? input.username.trim() : "";
  for (const [field, value, max] of [
    ["label", label, 64], ["host", host, 255], ["username", username, 64],
  ] as const) {
    if (!value || Array.from(value).length > max) {
      throw commandError("invalidArgument", false, { field });
    }
  }
  if (/\s|[\/@?#<>\\]/.test(host)) {
    throw commandError("invalidArgument", false, { field: "host" });
  }
  // URL parsing validates IPv6 without any DNS lookup or network request.
  try {
    const candidate = host.includes(":") && !host.startsWith("[") ? `[${host}]` : host;
    const parsed = new URL(`ssh://${candidate}`);
    if (!parsed.hostname || parsed.port || parsed.username) throw new Error();
    if (!parsed.hostname.startsWith("[")) {
      const hostname = new URL(`https://${parsed.hostname}`).hostname;
      const labels = hostname.replace(/\.$/, "").split(".");
      if (labels.some((label) => !/^[a-z0-9](?:[a-z0-9-]{0,61}[a-z0-9])?$/i.test(label))) throw new Error();
      if (/^\d+\.\d+\.\d+\.\d+$/.test(hostname) && labels.some((part) => Number(part) > 255)) throw new Error();
    }
  } catch {
    throw commandError("invalidArgument", false, { field: "host" });
  }
  if (input.authKind !== "password" && input.authKind !== "privateKey") {
    throw commandError("invalidArgument", false, { field: "authKind" });
  }
  const keyPath = input.authKind === "privateKey" && typeof input.keyPath === "string"
    ? input.keyPath.trim()
    : null;
  if (input.authKind === "privateKey" && (!keyPath || /[\r\n\0]/.test(keyPath) || !/^(?:~\/|\/|[A-Za-z]:[\\/]|\\\\)/.test(keyPath))) {
    throw commandError("invalidArgument", false, { field: "keyPath" });
  }
  // Pick known fields. Never copy extra properties or credential material.
  return { label, host, username, port: validateInteger(input.port, 1, 65535, "port"), authKind: input.authKind, keyPath };
}

export function createHosts(options: {
  seed: boolean;
  faults: () => import("./faults").MockFaults;
  connectionForHost: (hostId: string) => HostConnection;
  inUse: (hostId: string) => boolean;
  onChanged: (hostId: string) => void;
}) {
  const records = new Map<string, HostRecord>();

  function get(hostId: string): HostRecord {
    const record = records.get(hostId);
    if (!record) throw commandError("notFound", false, { hostId });
    return record;
  }

  function detail(record: HostRecord): HostDetail {
    return clone({ ...record, connection: options.connectionForHost(record.hostId) });
  }

  function summary(record: HostRecord): HostSummary {
    const { keyPath: _keyPath, createdAt: _createdAt, ...value } = detail(record);
    return value;
  }

  function create(input: HostInput) {
    const value = validatedInput(input);
    checkUnique(value);
    const at = timestamp();
    const record: HostRecord = {
      ...value, hostId: id(), credential: { configured: false, persisted: false },
      knownHostFingerprint: null, lastConnectedAt: null, createdAt: at, updatedAt: at,
    };
    records.set(record.hostId, record);
    return detail(record);
  }

  function checkUnique(input: HostInput, except?: string) {
    for (const record of records.values()) {
      if (record.hostId === except) continue;
      if (record.label.toLowerCase() === input.label.toLowerCase() ||
          (record.host.toLowerCase() === input.host.toLowerCase() && record.port === input.port && record.username === input.username)) {
        throw commandError("conflict");
      }
    }
  }

  if (options.seed) {
    create({ label: "演示服务器", host: "demo.example", port: 22, username: "demo", authKind: "privateKey", keyPath: "~/.ssh/signet-demo" });
  }

  return {
    get,
    summary,
    dispose: () => records.clear(),
    commands: {
      hostsList: async () => [...records.values()].map(summary),
      hostsGet: async (hostId: string) => detail(get(hostId)),
      hostsCreate: async (input: HostInput) => create(input),
      hostsUpdate: async (hostId: string, input: HostInput) => {
        const record = get(hostId);
        const value = validatedInput(input);
        checkUnique(value, hostId);
        if (record.authKind !== value.authKind || record.keyPath !== value.keyPath) {
          record.credential = { configured: false, persisted: false };
        }
        if (record.host !== value.host || record.port !== value.port) record.knownHostFingerprint = null;
        Object.assign(record, value, { updatedAt: timestamp() });
        options.onChanged(hostId);
        return detail(record);
      },
      hostsDelete: async (hostId: string) => {
        get(hostId);
        if (options.inUse(hostId)) throw commandError("hostInUse", false, { hostId });
        options.onChanged(hostId);
        records.delete(hostId);
        // Generated bindings type no-return commands as `null` (contract v1.2).
        return null;
      },
      hostsCredentialsSet: async (
        hostId: string,
        credential: import("../../../bindings").CredentialInput,
        persist: boolean,
      ) => {
        const record = get(hostId);
        assertKnownFields(credential, credential?.type === "password" ? ["type", "password"] : ["type", "passphrase"]);
        if (typeof persist !== "boolean") throw commandError("invalidArgument", false, { field: "persist" });
        const matching = credential && ((record.authKind === "password" && credential.type === "password") ||
          (record.authKind === "privateKey" && credential.type === "privateKeyPassphrase"));
        if (!matching) throw commandError("credentialInvalid", false, { field: "credential" });
        // Inspect length synchronously, then retain ONLY booleans. No closure,
        // copy, event, result or field in records contains the input string.
        const length = credential.type === "password"
          ? (typeof credential.password === "string" ? credential.password.length : 0)
          : (typeof credential.passphrase === "string" ? credential.passphrase.length : 0);
        if (length < 1 || length > 4096) throw commandError("credentialInvalid");
        // The real backend returns `credentialStoreUnavailable` when the OS
        // keychain rejects a write; persisting must never pretend to succeed.
        if (persist && options.faults().credentialStore === "unavailable") {
          throw commandError("credentialStoreUnavailable");
        }
        // Mock never connects, so it cannot use the secret. Record only the
        // contract-visible flags: persisting is simulated, the value is dropped.
        record.credential = { configured: true, persisted: persist };
        return clone(record.credential);
      },
      hostsCredentialsStatus: async (hostId: string) => clone(get(hostId).credential),
      hostsCredentialsClear: async (hostId: string) => {
        get(hostId).credential = { configured: false, persisted: false };
        return null;
      },
      /**
       * Stands in for the native picker. It returns a fixed path and never
       * touches a file: the mock has no filesystem and must not imply one.
       */
      hostsPickKeyFile: async () => "~/.ssh/signet-mock-key",

      /**
       * v2.1 预览：返回固定样例，不读取任何文件。标签按现有记录去重，
       * existingHostId 与 real 保持同一判定（host + port + username）。
       */
      hostsImportSshConfig: async (): Promise<SshConfigImportPreview> => {
        const used = new Set([...records.values()].map((record) => record.label.toLowerCase()));
        const uniqueLabel = (base: string) => {
          let label = base;
          let suffix = 2;
          while (used.has(label.toLowerCase())) {
            label = `${base} (${suffix})`;
            suffix += 1;
          }
          used.add(label.toLowerCase());
          return label;
        };
        const entry = (
          alias: string,
          host: string,
          port: number,
          username: string,
          authKind: "password" | "privateKey",
          keyPath: string | null,
          line: number,
          warnings: SshConfigImportPreview["entries"][number]["warnings"],
        ) => ({
          alias,
          host,
          port,
          username,
          authKind,
          keyPath,
          source: "~/.ssh/config",
          line,
          suggestedLabel: uniqueLabel(alias),
          existingHostId: [...records.values()].find((record) =>
            record.host.toLowerCase() === host.toLowerCase()
            && record.port === port
            && record.username === username)?.hostId ?? null,
          warnings,
        });

        return {
          found: true,
          path: "~/.ssh/config",
          entries: [
            entry("mock-web", "mock-web.example", 22, "deploy", "privateKey", "~/.ssh/mock_web", 1, []),
            entry(
              "mock-bastion",
              "bastion.example",
              2222,
              "ops",
              "password",
              null,
              6,
              ["proxyJumpUnsupported"],
            ),
          ],
          warnings: [],
        };
      },
    },
  };
}

export type MockHosts = ReturnType<typeof createHosts>;
