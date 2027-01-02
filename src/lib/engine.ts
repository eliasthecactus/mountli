// The way to the engine: Tauri commands in the app, HTTP in a browser.

import { invoke, isTauri } from "@tauri-apps/api/core";
import { say } from "./text";
import type { Device, Problem } from "./types";

export const inApp = isTauri();

export const call = inApp ? callApp : callWeb;

function callApp<T>(name: string, params: object = {}): Promise<T> {
  return invoke<T>("call", { name, params });
}

async function callWeb<T>(name: string, params: object = {}): Promise<T> {
  const answer = await post(`/api/call/${name}`, params);
  if (answer.status === 401) throw { code: "locked", message: "" } satisfies Problem;
  if (!answer.ok) throw await problemOf(answer);
  return (await answer.json().catch(() => null)) as T;
}

const problemOf = async (answer: Response): Promise<Problem> =>
  (await answer.json().catch(() => null)) ?? { code: "http", message: `The server answered with ${answer.status}.` };

/** What a browser may know before it is inside. */
export const door = (): Promise<{ signedIn: boolean; password: boolean }> =>
  fetch("/api/session").then((answer) => answer.json());

/** Opens the door with the password. Fails with the reason in words. */
export async function enter(password: string): Promise<void> {
  const answer = await post("/api/session", { password });
  if (!answer.ok) throw await problemOf(answer);
}

export const leave = () => fetch("/api/session", { method: "DELETE" });
export const devices = (): Promise<Device[]> =>
  fetch("/api/sessions").then(async (answer) => (answer.ok ? answer.json() : Promise.reject(await problemOf(answer))));
/** Without a number, every other one. */
export const endDevice = (id: string | null) =>
  fetch(id ? `/api/sessions/${encodeURIComponent(id)}` : "/api/sessions", { method: "DELETE" });

/** Where a browser finds the content of a file. */
export const addressOf = (location: string, file: number, show = false) =>
  `/api/files/${encodeURIComponent(location)}/${file}${show ? "?show=true" : ""}`;

/** Trades the secret in the address for a cookie, and takes it out of the address and the history. */
export async function signIn(): Promise<void> {
  const secret = location.hash.slice(1);
  if (inApp || !/^[0-9a-f]{64}$/.test(secret)) return;
  history.replaceState(null, "", location.pathname);
  await post("/api/session", { secret });
}

const post = (path: string, body: object) =>
  fetch(path, { method: "POST", headers: { "Content-Type": "application/json" }, body: JSON.stringify(body) });

/** What went wrong, in the language of the person who reads it. */
export function toProblem(reason: unknown): Problem {
  if (typeof reason === "object" && reason && "code" in reason) {
    const problem = reason as Problem;
    return { ...problem, message: say(problem.message) };
  }
  return { code: "unknown", message: reason instanceof Error ? reason.message : String(reason) };
}
