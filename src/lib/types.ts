// What the engine tells the interface. `crates/engine/src/model.rs` is the other side of this file.

import type { Language } from "./language";

export type Place = "both" | "sending" | "server" | "conflict" | "unreachable";
export type Provider =
  | "webdav"
  | "sftp"
  | "ftp"
  | "smb"
  | "s3"
  | "azure"
  | "gcs"
  | "swift"
  | "seafile"
  | "koofr"
  | "pcloud"
  | "dropbox"
  | "googledrive"
  | "onedrive"
  | "local";
export type Kind = "file" | "folder" | "image";
export type Theme = "system" | "light" | "dark";

export type Event =
  | { event: "sending"; percent: number }
  | { event: "queued"; bytes: number }
  | { event: "saved"; at: number; files: number }
  | { event: "opened"; at: number }
  | { event: "listed"; bytes: number }
  | { event: "changed" }
  | { event: "held" };

export type Activity = { name: string; kind: Kind; place: Place } & Event;

/** `code` stays the same between versions, `message` is for people. */
export type Problem = { code: string; message: string; detail?: string | null };

/** `mine` is the version of this device, which carries the longer name. */
export type Conflict = { id: number; mine: string; other: string; at: number };

export type Location = {
  id: string;
  name: string;
  provider: Provider;
  address: string;
  options: Record<string, string>;
  readOnly: boolean;
  /** Names that are never uploaded, such as `node_modules` or `*.iso`. */
  never: string[];
  /** All files are always on this device as well. */
  everything: boolean;
  /** Changes wait as long as the network costs money, and so does what is fetched ahead. */
  saveMoney: boolean;
  /** The folder that gets the photos and videos of this phone. Empty if they stay where they are. */
  photos: string;
  /** Whether the storage may have earlier versions of a file. */
  versions: boolean;
  /** Whether what was deleted there can come back. */
  trash: boolean;
  folder: string | null;
  paused: boolean;
  problem: Problem | null;
  place: Place;
  /** `saving`: for a network that costs nothing. */
  waiting: { changes: number; bytes: number; saving: boolean };
  conflicts: Conflict[];
  refused: { name: string; reason: string }[];
  /** What should always be on this device and cannot be fetched. */
  missing: { name: string; reason: string }[];
  /** Documents that are open here and somewhere else as well. */
  shared: { name: string; who: string }[];
  deletions: number;
  unreachableSince: number | null;
  space: { used: number; limit: number };
  activity: Activity[];
  kept: { id: number; name: string; kind: Kind }[];
};

export type Form = {
  name: string;
  provider: Provider;
  options: Record<string, string>;
  secrets: Record<string, string>;
  /** The number of a login in the browser. The engine keeps what came out of it. */
  login?: string;
  readOnly: boolean;
  limit: number;
  never: string[];
  everything: boolean;
  saveMoney: boolean;
  photos: string;
};

/** What the engine says about a login in the browser. */
export type Login =
  { state: "waiting" } | { state: "done"; user: string | null } | { state: "failed"; problem: Problem };

export type Entry = {
  id: number;
  name: string;
  kind: Kind;
  size: number;
  modified: number;
  place: Place;
  kept: boolean;
  /** Who has it open somewhere else, so that it can only be read. Empty if the server does not say who it is. */
  taken: string | null;
};

/** On the server, in bytes. */
export type Room = { free: number; total: number };

/** An earlier version of a file. */
export type Version = { id: string; size: number; modified: number };

/** Something that was deleted on the server. `place` is the folder that it was in. Not every service says the rest. */
export type Trashed = {
  id: string;
  name: string;
  kind: Kind;
  place: string;
  size: number | null;
  deleted: number | null;
};

/** The newest first. `more`: the server has more than this. */
export type Trash = { items: Trashed[]; more: boolean };

export type Listing = { folder: number; way: { id: number; name: string }[]; entries: Entry[] };

/** Something that was found by its name, and where it is. */
export type Hit = Entry & { folder: number; path: string };

/** A part of every day, in minutes since midnight. If it ends before it begins, it ends on the next day. */
export type Hours = { from: number; to: number; workdays: boolean };

export type Settings = {
  theme: Theme;
  /** What all locations together may send in a second, in bytes. Zero is no limit. */
  upload: number;
  download: number;
  /** When these limits count. Without it, always. */
  hours: Hours | null;
  /** No notices of the system, such as for a conflict. */
  quiet: boolean;
  /** Nothing stands for the language of the system. */
  language: Language | null;
};

/** What is different from system to system. */
export type Abilities = {
  /** A person can choose files that always stay on this device. */
  keep: boolean;
  /** A location can be disconnected for a while. */
  pause: boolean;
  /** Mountli has the copies of the files itself, so a person can say how much space they may take. */
  limit: boolean;
  /** Locations and settings can be changed. A browser may be allowed to see files only. */
  manage: boolean;
  /** A folder of this computer can be a location as well. */
  local: boolean;
  /** This system says when the network costs money, as mobile data does. */
  saveMoney: boolean;
  /** There is a camera, and its photos can go into a location by themselves. */
  photos: boolean;
};

/** A browser that is signed in. Times are seconds since 1970. */
export type Device = { id: string; name: string; since: number; last: number; this: boolean };

/** `here`: the browser can lead back to Mountli. `known`: Mountli is registered with these services. */
export type SignIn = { here: boolean; known: Provider[] };

export type Overview = {
  version: string;
  examples: boolean;
  can: Abilities;
  settings: Settings;
  signIn: SignIn;
  locations: Location[];
};
