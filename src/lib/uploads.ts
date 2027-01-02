// Files on their way from this browser into a location. They go on while somebody looks at something else.

import { create } from "zustand";
import { addressOf } from "./engine";
import { list } from "./store";
import { say, text } from "./text";

export type Upload = {
  id: number;
  location: string;
  folder: number;
  file: File;
  state: "waiting" | "sending" | "exists" | "failed";
  percent: number;
  message: string;
  /** What happens to a file with the same name. */
  there: "ask" | "replace" | "both";
};

export const useUploads = create<{ uploads: Upload[] }>(() => ({ uploads: [] }));

const all = () => useUploads.getState().uploads;
const change = (id: number, some: Partial<Upload>) =>
  useUploads.setState({ uploads: all().map((upload) => (upload.id === id ? { ...upload, ...some } : upload)) });

let last = 0;
let busy = false;

export function upload(location: string, folder: number, files: Iterable<File>): void {
  const added = [...files].map(
    (file): Upload => ({ id: ++last, location, folder, file, state: "waiting", percent: 0, message: "", there: "ask" }),
  );
  useUploads.setState({ uploads: [...all(), ...added] });
  void work();
}

export function again(id: number, there: Upload["there"]): void {
  change(id, { state: "waiting", percent: 0, there });
  void work();
}

export const forget = (id: number) => useUploads.setState({ uploads: all().filter((upload) => upload.id !== id) });

/** One after the other, so that a slow connection finishes something. */
async function work(): Promise<void> {
  if (busy) return;
  busy = true;
  for (;;) {
    const next = all().find((upload) => upload.state === "waiting");
    if (!next) break;
    change(next.id, { state: "sending" });
    try {
      if (next.there === "ask" && (await taken(next))) change(next.id, { state: "exists" });
      else await send(next);
    } catch (reason) {
      const { code, message } = reason as { code?: string; message?: string };
      if (code === "exists") change(next.id, { state: "exists" });
      else change(next.id, { state: "failed", message: message ? say(message) : text.uploads.broken });
    }
  }
  busy = false;
}

/** Asks before a large file travels for nothing. */
const taken = async ({ location, folder, file }: Upload) =>
  (await list(location, folder)).entries.some((entry) => entry.name === file.name);

/** `fetch` cannot tell how far an upload is. */
function send({ id, location, folder, file, there }: Upload): Promise<void> {
  return new Promise((resolve, reject) => {
    const request = new XMLHttpRequest();
    const query = new URLSearchParams({ name: file.name, there });
    request.open("PUT", `${addressOf(location, folder)}?${query}`);
    request.setRequestHeader("X-Modified", String(Math.floor(file.lastModified / 1000)));
    request.responseType = "json";
    request.upload.onprogress = ({ loaded, total }) => change(id, { percent: Math.floor((100 * loaded) / total) });
    request.onerror = () => reject({ message: text.uploads.broken });
    request.onload = () => {
      if (request.status >= 300) return reject(request.response ?? { message: text.uploads.broken });
      forget(id);
      resolve();
    };
    request.send(file);
  });
}

addEventListener("beforeunload", (event) => {
  if (all().some(({ state }) => state === "waiting" || state === "sending")) event.preventDefault();
});
