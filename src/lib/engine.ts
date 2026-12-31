// The way to the engine: Tauri commands in the app, HTTP in a browser.

import { invoke, isTauri } from "@tauri-apps/api/core";
import type { Problem } from "./types";

export const inApp = isTauri();

export const call = inApp ? callApp : callWeb;

function callApp<T>(name: string, params: object = {}): Promise<T> {
  return invoke<T>("call", { name, params });
}

async function callWeb<T>(name: string, params: object = {}): Promise<T> {
  const answer = await post(`/api/call/${name}`, params);
  if (answer.status === 401) throw { code: "locked", message: "" } satisfies Problem;
  const body = await answer.json().catch(() => null);
  if (answer.ok) return body as T;
  throw body ?? { code: "http", message: `The server answered with ${answer.status}.` };
}

/** Trades the secret in the address for a cookie, and takes it out of the address and the history. */
export async function signIn(): Promise<void> {
  const secret = location.hash.slice(1);
  if (inApp || !/^[0-9a-f]{64}$/.test(secret)) return;
  history.replaceState(null, "", location.pathname);
  await post("/api/session", { secret });
}

const post = (path: string, body: object) =>
  fetch(path, { method: "POST", headers: { "Content-Type": "application/json" }, body: JSON.stringify(body) });

export function toProblem(reason: unknown): Problem {
  if (typeof reason === "object" && reason && "code" in reason) return reason as Problem;
  return { code: "unknown", message: reason instanceof Error ? reason.message : String(reason) };
}
