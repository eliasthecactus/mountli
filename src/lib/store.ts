import { create } from "zustand";
import { call, inApp, signIn, toProblem } from "./engine";
import { type Draft, type Found, read } from "./import";
import { follow as speak } from "./language";
import { parse, type Route, toLocation, toLocations } from "./route";
import type { Form, Hit, Listing, Login, Overview, Problem, Room, Settings, Trash, Version } from "./types";

type Store = {
  overview: Overview | null;
  problem: Problem | null;
  route: Route;
  /** What was found in the files of other programs. */
  found: Found | null;
};

export const useStore = create<Store>(() => ({
  overview: null,
  problem: null,
  route: { page: "locations", id: null },
  found: null,
}));

/** How often the interface asks what is new, in milliseconds. Only while somebody can see it. */
const PULSE = 2000;

const dark = window.matchMedia("(prefers-color-scheme: dark)");

function paint(): void {
  const theme = useStore.getState().overview?.settings.theme ?? "system";
  document.documentElement.dataset.theme = theme === "system" ? (dark.matches ? "dark" : "light") : theme;
  // The bars of Android around the page take its colour.
  window.android?.paint(getComputedStyle(document.body).backgroundColor);
}

let changes = 0;

/** Every call that changes something answers with the new overview. */
async function change(name: string, params: object = {}): Promise<Problem | null> {
  changes++;
  try {
    useStore.setState({ overview: await call<Overview>(name, params), problem: null });
    return null;
  } catch (reason) {
    const problem = toProblem(reason);
    useStore.setState({ problem });
    return problem;
  } finally {
    paint();
  }
}

/** Asks what is new. An answer that is older than a change would show the past, so it is dropped. */
async function look(): Promise<void> {
  if (document.hidden) return;
  const before = changes;
  try {
    const overview = await call<Overview>("overview");
    if (before === changes) useStore.setState({ overview });
  } catch (reason) {
    const problem = toProblem(reason);
    // The engine is gone. Everything else is said by the call that somebody made.
    if (problem.code === "locked") useStore.setState({ problem });
  }
}

export const setSettings = (some: Partial<Settings>) =>
  change("settings.set", { settings: { ...useStore.getState().overview?.settings, ...some } });
export const showExamples = (on: boolean) => change("examples.show", { on });
export const pause = (id: string, paused: boolean) => change("location.pause", { id, paused });
export const retry = (id: string) => change("location.retry", { id });
export const decideDeletions = (id: string, agree: boolean) => change("location.deletions", { id, agree });
export const decide = (id: string, file: number, choice: "both" | "mine" | "other") =>
  change("conflict.decide", { id, file, choice });
export const keep = (id: string, file: number, on: boolean) => change("files.keep", { id, file, keep: on });
export const free = (id: string, file: number) => change("files.free", { id, file });
export const list = (id: string, folder: number | null) => call<Listing>("files.list", { id, folder });
export const find = (id: string, words: string) => call<Hit[]>("files.find", { id, text: words });
export const versions = (id: string, file: number) => call<Version[]>("files.versions", { id, file });
/** Nothing if the server does not say it. */
export const room = (id: string) => call<Room | null>("files.space", { id });
/** Fails where it was asked for, because the reason is about this one file. */
export const restore = (id: string, file: number, version: string) =>
  call<Overview>("files.restore", { id, file, version });
export const trash = (id: string) => call<Trash>("files.trash", { id });
/** Answers with the path that it has now. */
export const recover = (id: string, item: string) => call<{ path: string }>("files.recover", { id, item });
export const createFolder = (id: string, folder: number | null, name: string) =>
  call<Overview>("files.create", { id, folder, name });
export const move = (id: string, file: number, folder: number | null, name: string) =>
  call<Overview>("files.move", { id, file, folder, name });
export const removeFile = (id: string, file: number) => call<Overview>("files.remove", { id, file });
export const openFolder = (id: string) => call("folder.open", { id });

/** Whether Mountli starts with the computer. Empty where that is not a question. */
export const startsAtLogin = () => (inApp ? call<boolean | null>("login.start") : Promise.resolve(null));
export const setStartsAtLogin = (on: boolean) => call<boolean | null>("login.start", { on });

export async function remove(id: string, force: boolean): Promise<Problem | null> {
  const problem = await change("location.remove", { id, force });
  if (problem?.code === "waiting") useStore.setState({ problem: null });
  if (!problem) location.hash = toLocations;
  return problem;
}

/** Tries a location and keeps it if it works. Returns what is wrong otherwise. */
export async function save(form: Form, id: string | null, tested = false): Promise<Problem | null> {
  const known = new Set(useStore.getState().overview?.locations.map((location) => location.id));
  changes++;
  try {
    if (!tested) await call("location.test", { form, id });
    const overview = await call<Overview>(id ? "location.change" : "location.add", { form, id });
    useStore.setState({ overview, problem: null });
    const added = overview.locations.find((location) => !known.has(location.id));
    location.hash = toLocation(id ?? added?.id ?? "");
    return null;
  } catch (reason) {
    return toProblem(reason);
  }
}

/** Reads files of other programs. Passwords in them stay in this window until they are used. */
export const takeOver = async (files: File[]) => useStore.setState({ found: await read(files) });
/** It is a location now, so nobody needs it in the list any more. */
export const used = (draft: Draft) =>
  useStore.setState(({ found }) => ({
    found: found && { ...found, drafts: found.drafts.filter((each) => each !== draft) },
  }));

/** Adds the locations from the file of another Mountli. Says how many were new, or what is wrong. */
export async function takeIn(file: string, password?: string): Promise<number | Problem> {
  const before = useStore.getState().overview?.locations.length ?? 0;
  changes++;
  try {
    const overview = await call<Overview>("locations.import", { text: file, password });
    useStore.setState({ overview, problem: null });
    return overview.locations.length - before;
  } catch (reason) {
    return toProblem(reason);
  }
}

/** Writes all locations into a file. Says where it is, or nothing if the browser takes care of it. */
export async function writeOut(password?: string): Promise<string | null> {
  if (inApp) return call<string>("locations.save", { password });
  const content = await call<string>("locations.export", {});
  const link = document.createElement("a");
  link.href = URL.createObjectURL(new Blob([content], { type: "application/json" }));
  link.download = "Mountli locations.json";
  link.click();
  setTimeout(() => URL.revokeObjectURL(link.href), 60_000);
  return null;
}

/** Makes an encrypted folder out of an empty one. */
export const createVault = (form: Form, id: string | null): Promise<Problem | null> =>
  call("vault.create", { form, id }).then(() => null, toProblem);

/** Starts a login in the browser. `address` is the page for it. */
export const beginLogin = (form: Form, id: string | null) =>
  call<{ login: string; address: string }>("login.begin", { form, id });
export const loginState = (login: string) => call<Login>("login.state", { login });
export const cancelLogin = (login: string) => call("login.cancel", { login });
/** The app opens the page itself, so that no window can send a person anywhere else. */
export const openLogin = async (login: string, address: string) => {
  if (inApp) await call("login.open", { login });
  else window.open(address, "_blank", "noopener,noreferrer");
};

export async function start(): Promise<void> {
  paint();
  dark.addEventListener("change", paint);
  useStore.subscribe(({ overview }) => overview && speak(overview.settings.language));
  await signIn().catch(() => {});
  const follow = () => useStore.setState({ route: parse(location.hash), problem: null });
  addEventListener("hashchange", follow);
  follow();
  await change("overview");
  setInterval(() => void look(), PULSE);
  document.addEventListener("visibilitychange", () => void look());
  // After the first picture is really on the screen.
  if (useStore.getState().overview) requestAnimationFrame(() => setTimeout(() => void call("ready"), 0));
}
