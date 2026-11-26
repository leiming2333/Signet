import { Channel, invoke } from "@tauri-apps/api/core";

export type AuthRequest =
  | { type: "password"; password: string }
  | { type: "privateKey"; keyPath: string; passphrase: string | null };

export type ConnectRequest = {
  host: string;
  port: number;
  username: string;
  auth: AuthRequest;
  trustUnknownHost: boolean;
};

export type ConnectResponse = {
  sessionId: string;
  fingerprint: string;
  hostKey: string;
};

export type CommandError = {
  code: string;
  message: string;
  fingerprint?: string;
  hostKey?: string;
};

export function isCommandError(value: unknown): value is CommandError {
  if (typeof value !== "object" || value === null) return false;
  const candidate = value as Record<string, unknown>;
  return typeof candidate.code === "string" && typeof candidate.message === "string";
}

export function errorMessage(value: unknown): string {
  if (isCommandError(value)) return value.message;
  if (value instanceof Error) return value.message;
  return String(value);
}

export async function sshConnect(request: ConnectRequest): Promise<ConnectResponse> {
  return invoke<ConnectResponse>("ssh_connect", { request });
}

export async function sshOpenShell(
  sessionId: string,
  cols: number,
  rows: number,
  output: Channel<ArrayBuffer>,
): Promise<void> {
  return invoke("ssh_open_shell", { sessionId, cols, rows, output });
}

export async function sshWrite(sessionId: string, data: string): Promise<void> {
  return invoke("ssh_write", { sessionId, data });
}

export async function sshResize(sessionId: string, cols: number, rows: number): Promise<void> {
  return invoke("ssh_resize", { sessionId, cols, rows });
}

export async function sshDisconnect(sessionId: string): Promise<void> {
  return invoke("ssh_disconnect", { sessionId });
}
