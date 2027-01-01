// What people can choose from, and what each choice needs to know. Most services speak one of a few languages, so a
// choice is often only a name, an address that is filled in, and the right words.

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

export const choices: Choice[] = [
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
    fields: [{ name: "address", label: "Address", example: "https://cloud.example.ch" }, user, appPassword],
    complete: personal,
  },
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

const byId = new Map(choices.map((choice) => [choice.id, choice]));
/** For changing a location: the choice that shows everything as it is stored. */
const plain: Partial<Record<Provider, string>> = { s3: "minio" };

export const choice = (id: string): Choice | undefined => byId.get(id);

export const forEditing = (provider: Provider): Choice | undefined => byId.get(plain[provider] ?? provider);

/** What a location is called in lists, such as "Nextcloud" or "SFTP (SSH)". */
export function kindOf(provider: Provider, options: Record<string, string>): string {
  return (byId.get(options.preset ?? "") ?? forEditing(provider))?.name ?? provider;
}

/** Sorts what was typed into options and secrets, the way the engine wants them. */
export function toForm(chosen: Choice, typed: Record<string, string>, complete = chosen.complete) {
  const secret = new Set(chosen.fields.filter((field) => field.secret).map((field) => field.name));
  const pick = (secrets: boolean) =>
    Object.fromEntries(Object.entries(typed).filter(([name, value]) => secret.has(name) === secrets && value !== ""));
  const options = pick(false);
  return {
    provider: chosen.provider,
    options: { ...(complete ? complete(options) : options), preset: chosen.id } as Record<string, string>,
    secrets: pick(true),
  };
}
