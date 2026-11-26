/**
 * Display-only fallback, NOT a secret detector or a policy engine. The trusted
 * backend must redact before data crosses IPC. Never use this for terminal bytes.
 */
export function redactForDisplay(text: string): string {
  return text
    .replace(/-----BEGIN [^-\r\n]*PRIVATE KEY-----[\s\S]*?(?:-----END [^-\r\n]*PRIVATE KEY-----|$)/g, "[私钥已隐藏]")
    .replace(/\b(?:sk-(?:proj-)?|gh[pousr]_)[A-Za-z0-9_-]{8,}\b/g, "[密钥已隐藏]")
    .replace(/\bBearer\s+[^\s"'<>]+/gi, "Bearer [已隐藏]")
    .replace(/\b(password|passphrase|api[_-]?key|access[_-]?token|token)\s*[:=]\s*(?:"[^"\r\n]*"|'[^'\r\n]*'|[^\s,;]+)/gi, "$1=[已隐藏]")
    .replace(/(https?:\/\/)[^\s/@]+:[^\s/@]+@/gi, "$1[凭据已隐藏]@")
    .replace(/\u001b\][\s\S]*?(?:\u0007|\u001b\\|$)/g, "[控制序列已移除]")
    .replace(/\u001b\[[0-?]*[ -/]*[@-~]/g, "")
    .replace(/\r\n/g, "\n")
    .replace(/[\u0000-\u0008\u000b-\u001f\u007f-\u009f]/g, "")
    .replace(/[\u202a-\u202e\u2066-\u2069]/g, "[方向控制符]");
}
