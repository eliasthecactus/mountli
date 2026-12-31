// What the engine tells the interface. `crates/engine/src/model.rs` is the other side of this file.

export type Place = "both" | "sending" | "server" | "conflict" | "unreachable";
export type Provider = "webdav" | "sftp" | "s3";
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

export type Location = {
  id: string;
  name: string;
  provider: Provider;
  address: string;
  readOnly: boolean;
  place: Place;
  waiting: { files: number; bytes: number };
  conflicts: number;
  unreachableSince: number | null;
  space: { used: number; limit: number };
  activity: Activity[];
  kept: string[];
};

export type Settings = { theme: Theme };

export type Overview = { version: string; examples: boolean; settings: Settings; locations: Location[] };

/** `code` stays the same between versions, `message` is for people. */
export type Problem = { code: string; message: string };
