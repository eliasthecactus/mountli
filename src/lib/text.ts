// Every word of the interface is in this file, so that a second language can be added next to it.

import { ago, bytes } from "./format";
import type { Activity, Location, Place, Provider } from "./types";

const files = (count: number) => (count === 1 ? "1 file" : `${count} files`);
const changes = (count: number) => (count === 1 ? "1 change waits" : `${count} changes wait`);

export const providers: Record<Provider, string> = { webdav: "WebDAV", sftp: "SFTP", s3: "S3" };

/** What the two dots mean, for people who hear the interface instead of seeing it. */
export const places: Record<Place, string> = {
  both: "Saved in both places",
  sending: "On its way to the server",
  server: "Only on the server",
  conflict: "Changed in two places",
  unreachable: "Server not reachable",
};

export function summary(location: Location): string {
  switch (location.place) {
    case "both":
      return "Everything is saved";
    case "sending":
      return `${files(location.waiting.files)} on ${location.waiting.files === 1 ? "its" : "their"} way`;
    case "server":
      return "Everything is on the server";
    case "conflict":
      return `${files(location.conflicts)} changed in two places`;
    case "unreachable":
      return "Not reachable";
  }
}

export function detail(location: Location, now?: number): string {
  switch (location.place) {
    case "both":
      return "Nothing is waiting.";
    case "sending":
      return `${bytes(location.waiting.bytes)} left. You can close the window.`;
    case "server":
      return "Files are fetched when you open them.";
    case "conflict":
      return "Both versions are kept. Decide when you have time.";
    case "unreachable": {
      const since = location.unreachableSince === null ? "" : `Last seen ${ago(location.unreachableSince, now)}. `;
      const waiting = location.waiting.files ? `${changes(location.waiting.files)} on this device. ` : "";
      return `${since}${waiting}Mountli tries again by itself.`;
    }
  }
}

export function happened(activity: Activity, now?: number): string {
  switch (activity.event) {
    case "sending":
      return `Going to the server, ${activity.percent} %`;
    case "queued":
      return `Next, ${bytes(activity.bytes)}`;
    case "saved":
      return `${activity.files > 1 ? `${files(activity.files)} saved` : "Saved"} ${ago(activity.at, now)}`;
    case "opened":
      return `Opened ${ago(activity.at, now)}`;
    case "listed":
      return `${bytes(activity.bytes)}, only on the server`;
    case "changed":
      return "Changed here and on the server";
    case "held":
      return "Waits for the server";
  }
}

export const text = {
  app: "Mountli",
  locations: "Locations",
  settings: "Settings",
  back: "Back",
  readOnly: "Read only",
  activity: "Activity",
  onThisDevice: "On this device",
  used: (used: number, limit: number) => `${bytes(used)} of at most ${bytes(limit)}`,
  usedHint: "Older files make room by themselves, once they are saved",
  kept: "Always kept on this device",
  nothingKept: "Nothing is kept permanently",
  nothingKeptHint: "Files come and go with the space you allow",
  empty: {
    title: "Your servers and cloud storage as ordinary folders",
    body: "This is the first piece of the new Mountli. Adding a location is not built yet, but you can look around with made-up ones.",
    examples: "Show examples",
    roadmap: "What comes next",
  },
  examples: { note: "These locations are made up.", hide: "Hide examples" },
  appearance: "Appearance",
  themes: { system: "Like the system", light: "Light", dark: "Dark" },
  about: "About",
  version: "Version",
  licence: "Open source, MIT licence",
  documentation: "Documentation",
  source: "Source code",
  report: "Report a problem",
  problem: "Mountli could not start",
  locked: {
    title: "This page needs its full address",
    body: "Start Mountli again with this command and open the complete address it prints, including the part after the #.",
  },
};
