// What people can choose from, and what each choice needs to know. Most services speak one of a few languages, so a
// choice is often only a name, an address that is filled in, and the right words.

import { say } from "./text";
import type { Provider } from "./types";

export type Field = {
  name: string;
  label: string;
  hint?: string;
  example?: string;
  /** Goes into the vault and never comes back. */
  secret?: boolean;
  optional?: boolean;
  /** For keys with more than one line. */
  long?: boolean;
  value?: string;
  choices?: [value: string, label: string][];
  /** The name that the engine uses, if an option has the same one. */
  as?: string;
  /** Not needed by somebody who signs in with the browser. */
  byHand?: boolean;
  /** Only needed as long as Mountli itself is not registered with the service. */
  ownApp?: boolean;
  /** Only needed after these answers, or with these options that are stored already. */
  when?: (typed: Record<string, string>, stored: Record<string, string>) => boolean;
};

export type Group = "servers" | "clouds" | "buckets";

export type Choice = {
  id: string;
  name: string;
  group: Group;
  provider: Provider;
  fields: Field[];
  /** Makes the options of the provider out of what was typed. */
  complete?: (typed: Record<string, string>) => Record<string, string>;
  note?: string;
  /** People can sign in on a page: one of their own server, or one of a service that has to lead back to Mountli. */
  browser?: "server" | "service";
};

const user: Field = { name: "user", label: "User name" };
const password: Field = { name: "password", label: "Password", secret: true };
const appPassword: Field = {
  ...password,
  label: "App password",
  hint: "Create one in the security settings of your account. It can be withdrawn without changing your password.",
};
const folder: Field = {
  name: "folder",
  label: "Only this folder",
  hint: "Leave it empty to see everything.",
  example: "/photos",
  optional: true,
};
const encrypted: Field["when"] = (typed, stored) => Boolean(typed.vaultPassword || stored.vault);
const ofRclone: Field["when"] = (typed, stored) => encrypted(typed, stored) && typed.vault === "rclone";
const sealedNames: Field["when"] = (typed, stored) => ofRclone(typed, stored) && typed.vaultNames !== "off";
/** Every storage can hold a folder that is encrypted. The option `vault` says that it is one, and how. */
const vault: Field[] = [
  {
    name: "vaultPassword",
    as: "vault",
    label: "Password of the encrypted folder",
    hint: "Only for a folder that is encrypted with Cryptomator or rclone, or that should be. Choose an empty folder for a new one.",
    secret: true,
    optional: true,
  },
  {
    name: "vault",
    label: "Encrypted with",
    choices: [
      ["cryptomator", "Cryptomator"],
      ["rclone", "rclone crypt"],
    ],
    when: encrypted,
  },
  {
    name: "vaultSalt",
    label: "Second password",
    hint: "rclone calls it password2 or salt. Leave it empty if there is none.",
    secret: true,
    optional: true,
    when: ofRclone,
  },
  // rclone keeps none of these settings in the folder. Without an answer, all of them are what rclone suggests.
  {
    name: "vaultNames",
    label: "Names of the files",
    hint: "All settings of the names have to be the same as in rclone.",
    choices: [
      ["", "Encrypted (usual)"],
      ["obfuscate", "Only obfuscated"],
      ["off", "Not encrypted"],
    ],
    when: ofRclone,
  },
  {
    name: "vaultFolders",
    label: "Names of the folders",
    choices: [
      ["", "Encrypted (usual)"],
      ["off", "Not encrypted"],
    ],
    when: sealedNames,
  },
  {
    name: "vaultEncoding",
    label: "Letters in the encrypted names",
    choices: [
      ["", "base32 (usual)"],
      ["base64", "base64"],
    ],
    when: (typed, stored) => ofRclone(typed, stored) && !typed.vaultNames,
  },
  {
    name: "vaultSuffix",
    label: "Ending of the encrypted files",
    hint: "rclone calls it suffix. Write “none” if they have none.",
    example: ".bin",
    optional: true,
    when: (typed, stored) => ofRclone(typed, stored) && typed.vaultNames === "off",
  },
];
const port = (usual: string): Field => ({ name: "port", label: "Port", example: usual, optional: true });
const bucket: Field = { name: "bucket", label: "Bucket" };
const access: Field[] = [
  { name: "user", label: "Access key" },
  { ...password, label: "Secret key" },
];

const withoutSlash = (address: string) => address.trim().replace(/\/+$/, "");
const withHttps = (address: string) => (/^https?:\/\//.test(address) ? address : `https://${address}`);

/** Nextcloud and its relatives show the files of each person under an address of their own. */
const personal = ({ address = "", user = "", ...rest }: Record<string, string>) => {
  const base = withHttps(withoutSlash(address));
  const full = base.includes("/remote.php/") ? base : `${base}/remote.php/dav/files/${encodeURIComponent(user)}`;
  return { ...rest, user, address: full };
};

const webdav = (id: string, name: string, address: string, note?: string): Choice => ({
  id,
  name,
  group: "clouds",
  provider: "webdav",
  fields: [user, appPassword],
  complete: (typed) => ({ ...typed, address }),
  note,
});

/** A service with a page of its own for the login. */
const service = (
  id: string,
  name: string,
  provider: Provider,
  client: Partial<Field>,
  secret?: Partial<Field> | null,
  first: Field[] = [],
) => {
  const fields: Field[] = [...first, { name: "client", label: "", ownApp: true, ...client }];
  if (secret) fields.push({ name: "clientSecret", label: "", as: "client", ownApp: true, secret: true, ...secret });
  return { id, name, group: "clouds", provider, browser: "service", fields: [...fields, folder] } satisfies Choice;
};

/** A service that speaks S3. `{region}` in the address is filled in. */
const s3 = (id: string, name: string, address: string, regions: string, extra?: Partial<Choice>): Choice => ({
  id,
  name,
  group: "buckets",
  provider: "s3",
  fields: [{ name: "region", label: "Region", example: regions }, bucket, ...access, folder],
  complete: (typed) => ({ ...typed, address: address.replace("{region}", typed.region?.trim() ?? "") }),
  ...extra,
});

const plainChoices: Choice[] = [
  {
    id: "local",
    name: "Folder of this computer",
    group: "servers",
    provider: "local",
    fields: [
      {
        name: "folder",
        label: "Folder",
        example: "/Volumes/Backup/Photos",
        hint: "The whole path. Useful for a disk that you plug in, and for an encrypted folder that another program keeps in step.",
      },
    ],
  },
  {
    id: "sftp",
    name: "SFTP (SSH)",
    group: "servers",
    provider: "sftp",
    fields: [
      { name: "host", label: "Server", example: "nas.example.ch" },
      port("22"),
      user,
      { ...password, optional: true, hint: "Leave it empty if you use a key." },
      {
        name: "key",
        label: "Private key",
        secret: true,
        optional: true,
        long: true,
        example: "-----BEGIN OPENSSH PRIVATE KEY-----",
      },
      { name: "passphrase", label: "Password of the key", secret: true, optional: true },
      folder,
    ],
  },
  {
    id: "smb",
    name: "Network share (SMB)",
    group: "servers",
    provider: "smb",
    fields: [
      { name: "host", label: "Server", example: "nas.local" },
      {
        name: "share",
        label: "Shared folder",
        hint: "Leave it empty, and Mountli says which ones there are.",
        example: "photos",
        optional: true,
      },
      { ...user, hint: "In a company, with the domain in front: OFFICE\\anna", optional: true },
      { ...password, optional: true },
      { ...port("445") },
      {
        name: "encryption",
        label: "Encryption",
        value: "offered",
        choices: [
          ["offered", "If the server offers it (usual)"],
          ["always", "Always. Old servers cannot do this"],
        ],
      },
      folder,
    ],
  },
  {
    id: "webdav",
    name: "WebDAV",
    group: "servers",
    provider: "webdav",
    fields: [
      { name: "address", label: "Address", example: "https://files.example.ch/dav" },
      { ...user, optional: true },
      { ...password, optional: true },
      folder,
    ],
    complete: (typed) => ({ ...typed, address: withHttps(withoutSlash(typed.address ?? "")) }),
  },
  {
    id: "ftp",
    name: "FTP",
    group: "servers",
    provider: "ftp",
    fields: [
      { name: "host", label: "Server", example: "ftp.example.ch" },
      port("21"),
      user,
      password,
      {
        name: "encryption",
        label: "Encryption",
        value: "asked",
        choices: [
          ["asked", "Ask the server for it (usual)"],
          ["always", "From the first byte"],
          ["none", "None. Everybody on the way can read your password"],
        ],
      },
      folder,
    ],
  },
  {
    id: "nextcloud",
    name: "Nextcloud",
    group: "clouds",
    provider: "webdav",
    browser: "server",
    fields: [
      { name: "address", label: "Address", example: "https://cloud.example.ch" },
      { ...user, byHand: true },
      { ...appPassword, byHand: true },
    ],
    complete: personal,
  },
  service("dropbox", "Dropbox", "dropbox", { label: "App key" }),
  service(
    "googledrive",
    "Google Drive",
    "googledrive",
    { label: "Client ID", example: "123-abc.apps.googleusercontent.com" },
    { label: "Client secret", hint: "Google shows it next to the client ID." },
  ),
  service("onedrive", "OneDrive", "onedrive", { label: "Application (client) ID" }),
  service("sharepoint", "SharePoint", "onedrive", { label: "Application (client) ID" }, null, [
    {
      name: "site",
      label: "Address of the library",
      example: "https://contoso.sharepoint.com/sites/Team/Shared Documents",
      hint: "Open the library in your browser and copy the address from there.",
    },
  ]),
  {
    id: "owncloud",
    name: "ownCloud",
    group: "clouds",
    provider: "webdav",
    fields: [{ name: "address", label: "Address", example: "https://cloud.example.ch" }, user, appPassword],
    complete: personal,
  },
  {
    id: "seafile",
    name: "Seafile",
    group: "clouds",
    provider: "seafile",
    fields: [
      { name: "address", label: "Address", example: "https://seafile.example.ch" },
      { ...user, label: "Email address" },
      password,
      { name: "library", label: "Library", hint: "Each library is a location of its own." },
      folder,
    ],
    complete: (typed) => ({ ...typed, address: withHttps(withoutSlash(typed.address ?? "")) }),
  },
  {
    id: "koofr",
    name: "Koofr",
    group: "clouds",
    provider: "koofr",
    fields: [{ ...user, label: "Email address" }, appPassword, folder],
  },
  {
    id: "pcloud",
    name: "pCloud",
    group: "clouds",
    provider: "pcloud",
    fields: [
      { ...user, label: "Email address" },
      password,
      {
        name: "region",
        label: "Where your account is",
        value: "eu",
        choices: [
          ["eu", "Europe"],
          ["us", "United States"],
        ],
      },
      folder,
    ],
  },
  {
    id: "kdrive",
    name: "kDrive (Infomaniak)",
    group: "clouds",
    provider: "webdav",
    fields: [
      {
        name: "drive",
        label: "Number of the drive",
        hint: "It is in the address of kDrive: …/app/drive/123456",
        example: "123456",
      },
      { ...user, label: "Email address" },
      appPassword,
    ],
    complete: ({ drive = "", ...rest }) => ({
      ...rest,
      address: `https://${drive.trim()}.connect.kdrive.infomaniak.com`,
    }),
  },
  {
    id: "storagebox",
    name: "Hetzner Storage Box",
    group: "clouds",
    provider: "sftp",
    fields: [{ ...user, example: "u123456" }, password, folder],
    complete: (typed) => ({ ...typed, host: `${typed.user?.trim() ?? ""}.your-storagebox.de`, port: "23" }),
  },
  webdav("hidrive", "HiDrive (Strato)", "https://webdav.hidrive.strato.com"),
  webdav("magentacloud", "MagentaCLOUD", "https://magentacloud.de/remote.php/webdav"),
  webdav(
    "gmx",
    "GMX MediaCenter",
    "https://webdav.mc.gmx.net",
    "WebDAV has to be switched on in the settings of GMX first.",
  ),
  webdav(
    "webde",
    "WEB.DE Online-Speicher",
    "https://webdav.smartdrive.web.de",
    "WebDAV has to be switched on in the settings of WEB.DE first.",
  ),
  webdav("fastmail", "Fastmail Files", "https://webdav.fastmail.com"),
  {
    id: "s3",
    name: "Amazon S3",
    group: "buckets",
    provider: "s3",
    fields: [{ name: "region", label: "Region", example: "eu-central-2" }, bucket, ...access, folder],
  },
  {
    id: "azure",
    name: "Azure Blob Storage",
    group: "buckets",
    provider: "azure",
    fields: [
      { name: "account", label: "Storage account" },
      { name: "container", label: "Container" },
      { ...password, label: "Access key or SAS token" },
      folder,
    ],
  },
  {
    id: "gcs",
    name: "Google Cloud Storage",
    group: "buckets",
    provider: "gcs",
    fields: [
      bucket,
      {
        ...password,
        label: "Key of the service account",
        hint: "The whole content of the JSON file that Google gave you.",
        long: true,
        example: '{ "type": "service_account", …',
      },
      folder,
    ],
  },
  s3("b2", "Backblaze B2", "https://s3.{region}.backblazeb2.com", "eu-central-003"),
  {
    id: "r2",
    name: "Cloudflare R2",
    group: "buckets",
    provider: "s3",
    fields: [{ name: "account", label: "Account ID" }, bucket, ...access, folder],
    complete: ({ account = "", ...rest }) => ({
      ...rest,
      region: "auto",
      address: `https://${account.trim()}.r2.cloudflarestorage.com`,
    }),
  },
  s3("wasabi", "Wasabi", "https://s3.{region}.wasabisys.com", "eu-central-1"),
  s3("hetzner", "Hetzner Object Storage", "https://{region}.your-objectstorage.com", "fsn1"),
  s3("exoscale", "Exoscale SOS", "https://sos-{region}.exo.io", "ch-gva-2"),
  s3("infomaniak", "Infomaniak Object Storage", "https://s3.{region}.infomaniak.cloud", "pub1", {
    complete: (typed) => ({
      ...typed,
      address: `https://s3.${typed.region?.trim() ?? ""}.infomaniak.cloud`,
      region: "us-east-1",
    }),
  }),
  s3("digitalocean", "DigitalOcean Spaces", "https://{region}.digitaloceanspaces.com", "fra1"),
  s3("scaleway", "Scaleway", "https://s3.{region}.scw.cloud", "fr-par"),
  s3("ovh", "OVHcloud", "https://s3.{region}.io.cloud.ovh.net", "gra"),
  s3("linode", "Akamai (Linode)", "https://{region}.linodeobjects.com", "de-fra-1"),
  {
    id: "storj",
    name: "Storj",
    group: "buckets",
    provider: "s3",
    fields: [bucket, ...access, folder],
    complete: (typed) => ({ ...typed, region: "global", address: "https://gateway.storjshare.io" }),
  },
  {
    id: "minio",
    name: "Another S3 server",
    group: "buckets",
    provider: "s3",
    fields: [
      { name: "address", label: "Address", example: "https://s3.example.ch" },
      { name: "region", label: "Region", example: "us-east-1", optional: true },
      bucket,
      ...access,
      folder,
      {
        name: "style",
        label: "Where the name of the bucket goes",
        value: "path",
        choices: [
          ["path", "Behind the address (usual for own servers)"],
          ["host", "In front of the address"],
        ],
      },
    ],
    complete: (typed) => ({ ...typed, address: withHttps(withoutSlash(typed.address ?? "")) }),
  },
  {
    id: "swift",
    name: "OpenStack Swift",
    group: "buckets",
    provider: "swift",
    fields: [
      { name: "address", label: "Address of Keystone", example: "https://identity.example.ch/v3" },
      user,
      password,
      { name: "project", label: "Project" },
      { name: "domain", label: "Domain", example: "Default", optional: true },
      { name: "container", label: "Container" },
      folder,
    ],
  },
];

const inWords = (field: Field): Field => ({
  ...field,
  label: say(field.label),
  hint: field.hint && say(field.hint),
  choices: field.choices?.map(([value, label]) => [value, say(label)]),
});

export const choices: Choice[] = plainChoices.map((each) => ({
  ...each,
  name: say(each.name),
  note: each.note && say(each.note),
  fields: [...each.fields, ...vault].map(inWords),
}));

const byId = new Map(choices.map((choice) => [choice.id, choice]));
/** For changing a location: the choice that shows everything as it is stored. */
const plain: Partial<Record<Provider, string>> = { s3: "minio" };

export const choice = (id: string): Choice | undefined => byId.get(id);

export const forEditing = (provider: Provider): Choice | undefined => byId.get(plain[provider] ?? provider);

/** What a location is called in lists, such as "Nextcloud" or "SFTP (SSH)". */
export function kindOf(provider: Provider, options: Record<string, string>): string {
  return (byId.get(options.preset ?? "") ?? forEditing(provider))?.name ?? provider;
}

/** What somebody has to fill in, depending on how they sign in and on whether Mountli is registered there. */
export const needed = (
  chosen: Choice,
  byHand: boolean,
  known: Provider[],
  typed: Record<string, string> = {},
  stored: Record<string, string> = {},
): Field[] =>
  chosen.fields.filter(
    (field) =>
      !(field.byHand && !byHand) &&
      !(field.ownApp && known.includes(chosen.provider)) &&
      (field.when?.(typed, stored) ?? true),
  );

const inside = ["folder", "share", "bucket", "container", "library", "fingerprint", "preset"].concat(
  vault.map((field) => field.name),
);

/** Whether a stored login still fits. The engine decides the same way and never sends it to another server. */
export function keepsLogin(old: Record<string, string>, typed: Record<string, string>, chosen: Choice): boolean {
  const secret = chosen.fields.filter((field) => field.secret).map((field) => field.name);
  const names = new Set([...Object.keys(old), ...Object.keys(typed)]);
  const value = (from: Record<string, string>, name: string) => (from[name] ?? "").trim();
  return [...names].every(
    (name) => inside.includes(name) || secret.includes(name) || value(old, name) === value(typed, name),
  );
}

/** Sorts what was typed into options and secrets, the way the engine wants them. */
export function toForm(chosen: Choice, typed: Record<string, string>, complete = chosen.complete) {
  const secret = new Map(chosen.fields.filter((field) => field.secret).map(({ name, as }) => [name, as ?? name]));
  const given = Object.entries(typed).filter(([, value]) => value !== "");
  const options = Object.fromEntries(given.filter(([name]) => !secret.has(name)));
  return {
    provider: chosen.provider,
    options: { ...(complete ? complete(options) : options), preset: chosen.id } as Record<string, string>,
    secrets: Object.fromEntries(
      given.flatMap(([name, value]) => (secret.has(name) ? [[secret.get(name) ?? name, value]] : [])),
    ) as Record<string, string>,
  };
}
