import type { EventCallback, UnlistenFn } from "@tauri-apps/api/event";

/** Adapt the generated Event<T> callback without exposing envelope metadata. */
export async function listenForPayload<T>(
  listen: (callback: EventCallback<T>) => Promise<UnlistenFn>,
  handler: (payload: T) => void,
  disposed: () => boolean,
): Promise<UnlistenFn> {
  let active = true;
  const unlisten = await listen((event) => {
    if (!active || disposed()) return;
    try {
      handler(event.payload);
    } catch {
      // Do not surface untrusted event content through uncaught errors or logs.
    }
  });
  const stop = () => {
    if (!active) return;
    active = false;
    unlisten();
  };
  if (disposed()) stop();
  return stop;
}
