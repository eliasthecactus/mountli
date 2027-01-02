// Reads what other programs know about somebody's servers. Nothing leaves this device, and nothing is changed there.
//
// A bookmark of Cyberduck or Mountain Duck is an XML property list without passwords. The file of rclone is a list of
// sections, in which passwords are only made unreadable for a quick look. The key for that is public.

import { choice } from "./providers";
import { say } from "./text";

/** Something that only has to be completed and tried. */
export type Draft = { id: number; name: string; choice: string; typed: Record<string, string>; note?: string };
export type Found = {
  drafts: Draft[];
  left: { name: string; why: string }[];
  /** Files of another Mountli. They are complete, so the engine takes them as they are. */
  whole: string[];
};

type Values = Record<string, string | undefined>;
/** Nothing if Mountli has no such storage, or a reason why it cannot be used. */
type Answer = Omit<Draft, "id" | "name"> | string | null;

let count = 0;

export async function read(files: File[]): Promise<Found> {
  const found: Found = { drafts: [], left: [], whole: [] };
  for (const file of files) {
    const content = await file.text();
    if (/^\s*\{\s*"mountli"/.test(content)) {
      found.whole.push(content);
      continue;
    }
    for (const [name, answer] of await inside(file.name, content)) {
      if (answer === null || typeof answer === "string") {
        found.left.push({ name, why: say(answer ?? "Mountli does not know this kind of storage.") });
      } else {
        // Only what somebody can see in the form. Everything else would be a surprise.
        const known = new Set(choice(answer.choice)?.fields.map((field) => field.name));
        const typed = Object.entries(answer.typed).filter(([field, value]) => known.has(field) && value);
        const note = answer.note && say(answer.note);
        found.drafts.push({ ...answer, id: ++count, name, typed: Object.fromEntries(typed), note });
      }
    }
  }
  return found;
}

export async function inside(file: string, text: string): Promise<[name: string, answer: Answer][]> {
  if (/<plist/.test(text)) {
    const values = plist(text);
    return [[values.Nickname || values.Hostname || file.replace(/\.duck$/, ""), bookmark(values)]];
  }
  if (/^\s*RCLONE_ENCRYPT_V/m.test(text))
    return [[file, "This file is protected with a password. Take the password away with “rclone config” first."]];
  const sections = ini(text);
  if (sections.length === 0) return [[file, "This is not a file that Mountli can read."]];
  const all = new Map(sections);
  const answer = (values: Values) => (values.type === "crypt" ? encrypted(values, all) : remote(values));
  return Promise.all(
    sections.map(async ([name, values]): Promise<[string, Answer]> => [name, await answer(values).catch(() => null)]),
  );
}

/** The texts in a property list. What is deeper inside has the names above it in front, such as `Workdir/Path`. */
export function plist(text: string): Values {
  const signs: Values = { lt: "<", gt: ">", quot: '"', apos: "'", amp: "&" };
  const plain = (value: string) => value.replace(/&(\w+);/g, (all, name: string) => signs[name] ?? all);
  const values: Values = {};
  const names: string[] = [];
  for (const [, end, tag, value = ""] of text.matchAll(/<(\/?)(dict|array|key|string)>([^<]*)/g)) {
    if (tag === "dict" || tag === "array") {
      if (end) names.pop();
      else names.push("");
    } else if (!end && tag === "key") names[names.length - 1] = plain(value);
    else if (!end) values[names.join("/")] = plain(value);
  }
  return values;
}

export function ini(text: string): [name: string, values: Values][] {
  const sections: [string, Values][] = [];
  for (const line of text.split(/\r?\n/)) {
    const title = /^\s*\[(.+)\]\s*$/.exec(line)?.[1];
    const [, name, value] = /^\s*([^#;=\s][^=]*?)\s*=\s*(.*?)\s*$/.exec(line) ?? [];
    if (title) sections.push([title, {}]);
    else if (name && sections.length > 0) (sections.at(-1) as [string, Values])[1][name] = value;
  }
  return sections;
}

const paste = (path: string | undefined) =>
  path ? `The private key was in ${path}. Paste the content of this file.` : undefined;

/** `/bucket/some/folder` */
const split = (path: string) => {
  const [first = "", ...rest] = path.split("/").filter(Boolean);
  return { bucket: first, folder: rest.length > 0 ? `/${rest.join("/")}` : "" };
};

function bookmark(values: Values): Answer {
  const { Protocol: kind = "", Hostname: host = "", Port: port = "", Username: user = "", Path: path = "" } = values;
  const folder = path === "/" ? "" : path;
  const { bucket, folder: below } = split(path);
  const secure = !["dav", "http"].includes(kind);
  const usual = !port || port === (secure ? "443" : "80");
  const server = `${secure ? "https" : "http"}://${host}${usual ? "" : `:${port}`}`;
  switch (kind) {
    case "sftp":
      return {
        choice: "sftp",
        typed: { host, port, user, folder },
        note: paste(values["Private Key File Dictionary/Path"] ?? values["Private Key File"]),
      };
    case "ftp":
    case "ftps":
      return { choice: "ftp", typed: { host, port, user, folder, encryption: port === "990" ? "always" : "asked" } };
    case "smb":
      return { choice: "smb", typed: { host, port: port === "445" ? "" : port, user, share: bucket, folder: below } };
    case "dav":
    case "davs":
      return { choice: "webdav", typed: { address: server + folder, user } };
    case "nextcloud":
    case "owncloud":
      return { choice: kind, typed: { address: server, user } };
    case "s3":
      return /(^|\.)amazonaws\.com$/.test(host)
        ? { choice: "s3", typed: { user, bucket, folder: below } }
        : { choice: "minio", typed: { address: server, user, bucket, folder: below } };
    case "b2":
      return { choice: "b2", typed: { user, bucket, folder: below } };
    case "gs":
      return { choice: "gcs", typed: { bucket, folder: below } };
    case "azure":
      return { choice: "azure", typed: { account: host.split(".")[0] ?? "", container: bucket, folder: below } };
    case "swift": {
      // The project, the domain and the name are one text there.
      const parts = user.split(":");
      const [project = "", domain = ""] = parts.length === 3 ? parts : parts.length === 2 ? [parts[0], ""] : [];
      const typed = { address: `${server}/v3`, user: parts.at(-1) ?? "", project, domain };
      return { choice: "swift", typed: { ...typed, container: bucket, folder: below } };
    }
    case "pcloud":
      return { choice: "pcloud", typed: { user, region: host.startsWith("eapi") ? "eu" : "us", folder } };
    case "dropbox":
    case "googledrive":
    case "onedrive":
      return { choice: kind, typed: { folder } };
    default:
      return null;
  }
}

async function remote(values: Values): Promise<Answer> {
  const { type = "", host = "", port = "", user = "", url = "", provider = "" } = values;
  const password = await reveal(values.pass ?? "");
  switch (type) {
    case "sftp": {
      const key = values.key_pem?.replace(/\\n/g, "\n") ?? "";
      const passphrase = await reveal(values.key_file_pass ?? "");
      const typed = { host, port, user, password, key, passphrase };
      return { choice: "sftp", typed, note: paste(values.key_file) };
    }
    case "ftp":
      return {
        choice: "ftp",
        typed: { host, port, user, password, encryption: values.tls === "true" ? "always" : "asked" },
      };
    case "smb": {
      const { domain = "" } = values;
      const typed = { host, port, user: domain && user ? `${domain}\\${user}` : user, password };
      return { choice: "smb", typed, note: "rclone does not say which shared folder you used." };
    }
    case "webdav": {
      const personal =
        ["nextcloud", "owncloud"].includes(values.vendor ?? "") && url.includes("/remote.php/dav/files/");
      return { choice: personal ? (values.vendor ?? "") : "webdav", typed: { address: url, user, password } };
    }
    case "s3": {
      const typed = {
        user: values.access_key_id ?? "",
        password: values.secret_access_key ?? "",
        region: values.region ?? "",
      };
      if (provider === "AWS" && !values.endpoint) return { choice: "s3", typed };
      const style = values.force_path_style === "false" ? "host" : "path";
      return { choice: "minio", typed: { ...typed, address: values.endpoint ?? "", style } };
    }
    case "b2":
      return { choice: "b2", typed: { user: values.account ?? "", password: values.key ?? "" } };
    case "azureblob":
      return { choice: "azure", typed: { account: values.account ?? "", password: values.key ?? "" } };
    case "google cloud storage":
      return {
        choice: "gcs",
        typed: { password: values.service_account_credentials ?? "" },
        note: paste(values.service_account_file),
      };
    case "swift": {
      const { auth: address = "", key = "", tenant: project = "", domain = "" } = values;
      return { choice: "swift", typed: { address, user, password: key, project, domain } };
    }
    case "seafile":
      return { choice: "seafile", typed: { address: url, user, password, library: values.library ?? "" } };
    case "koofr":
      if (provider && provider !== "koofr") return null;
      return { choice: "koofr", typed: { user, password: await reveal(values.password ?? "") } };
    case "pcloud":
      return {
        choice: "pcloud",
        typed: { user: values.username ?? "", region: /^eapi/.test(values.hostname ?? "") ? "eu" : "us" },
      };
    case "drive":
      return {
        choice: "googledrive",
        typed: { client: values.client_id ?? "", clientSecret: values.client_secret ?? "" },
      };
    case "dropbox":
      return { choice: type, typed: { client: values.client_id ?? "" } };
    case "onedrive": {
      const typed = { client: values.client_id ?? "" };
      if (values.drive_type !== "documentLibrary") return { choice: type, typed };
      return { choice: "sharepoint", typed, note: "rclone does not say the address of the library." };
    }
    default:
      return null;
  }
}

/** A folder in the format of rclone crypt. It lies in another storage of the same file, as `name:some/folder`. */
async function encrypted(values: Values, all: Map<string, Values>): Promise<Answer> {
  const names = values.filename_encryption ?? "standard";
  const encoding = (values.filename_encoding ?? "base32").toLowerCase();
  const isOff = (value: string | undefined) => /^(0|f|false)$/i.test(value ?? "");
  if (values.no_data_encryption && !isOff(values.no_data_encryption)) {
    return "Only the names in it are encrypted, and Mountli opens no such folder.";
  }
  if (!["standard", "obfuscate", "off"].includes(names)) return "Mountli does not know how its names are encrypted.";
  if (names === "standard" && !["base32", "base64"].includes(encoding))
    return `Mountli cannot read names that are written in ${encoding}.`;

  const [, name = "", path = ""] = /^([^,:/\\]+):(.*)$/.exec(values.remote ?? "") ?? [];
  const around = all.get(name);
  if (!around) return "Mountli does not find the storage in which this encrypted folder lies.";
  const found = around.type === "crypt" ? null : await remote(around);
  if (!found || typeof found === "string") return `It lies in “${name}”, and Mountli cannot use that one.`;
  const vault = {
    vault: "rclone",
    vaultPassword: await reveal(values.password ?? ""),
    vaultSalt: await reveal(values.password2 ?? ""),
    vaultNames: names === "standard" ? "" : names,
    vaultFolders: names !== "off" && isOff(values.directory_name_encryption) ? "off" : "",
    vaultEncoding: names === "standard" && encoding !== "base32" ? encoding : "",
    vaultSuffix: names === "off" ? (values.suffix ?? "") : "",
  };
  const inside = below(found, path);
  return { ...inside, typed: { ...inside.typed, ...vault } };
}

/** The same storage, but only this folder in it. */
function below(found: Omit<Draft, "id" | "name">, path: string): Omit<Draft, "id" | "name"> {
  const typed = { ...found.typed };
  const fields = new Set(choice(found.choice)?.fields.map((field) => field.name));
  const top = ["bucket", "container", "share", "library"].find((name) => fields.has(name) && !typed[name]);
  const parts = path.split("/").filter(Boolean);
  if (top) typed[top] = parts.shift() ?? "";
  const rest = parts.join("/");
  // Without a slash in front, rclone starts where this person does. So does Mountli with SSH, but not with FTP.
  const relative = rest !== "" && !path.startsWith("/");
  let note = top === "share" && typed.share ? undefined : found.note;
  if (relative && found.choice === "ftp")
    note = "The folder has to start at the top of the server. Please complete it.";
  if (fields.has("folder")) typed.folder = rest && (relative && found.choice === "sftp" ? rest : `/${rest}`);
  else if (rest) typed.address = [typed.address?.replace(/\/+$/, ""), ...parts.map(encodeURIComponent)].join("/");
  return { ...found, typed, note };
}

/** The same for everybody and published with rclone. It only keeps passwords from being read over a shoulder. */
const KEY = "9c935b48730a554d6bfd7c63c886a92bd390198eb8128afbf4de162b8b95f638";

/** Makes a password of rclone readable again. Empty if it is none, or if this window cannot do it. */
export async function reveal(hidden: string): Promise<string> {
  if (!hidden || !globalThis.crypto?.subtle) return "";
  try {
    const bytes = Uint8Array.from(atob(hidden.replace(/-/g, "+").replace(/_/g, "/")), (sign) => sign.charCodeAt(0));
    const raw = Uint8Array.from(KEY.match(/../g) ?? [], (pair) => Number.parseInt(pair, 16));
    const key = await crypto.subtle.importKey("raw", raw, "AES-CTR", false, ["decrypt"]);
    const way = { name: "AES-CTR", counter: bytes.slice(0, 16), length: 128 };
    const text = await crypto.subtle.decrypt(way, key, bytes.slice(16));
    return new TextDecoder("utf-8", { fatal: true }).decode(text);
  } catch {
    return "";
  }
}
