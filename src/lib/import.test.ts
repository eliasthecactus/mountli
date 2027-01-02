import { describe, expect, it } from "vitest";
import { inside, read, reveal } from "./import";
import { choice } from "./providers";

const duck = (values: Record<string, string>, more = "") => `<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0"><dict>${Object.entries(values).map(
  ([key, value]) => `
	<key>${key}</key>
	<string>${value}</string>`,
)}${more}
</dict></plist>`;
const file = (name: string, text: string) => new File([text], name);

describe("bookmarks of Cyberduck and Mountain Duck", () => {
  it("takes over a server with a key", async () => {
    const more = `<key>Private Key File Dictionary</key><dict><key>Path</key><string>~/.ssh/new</string></dict>
      <key>Workdir Dictionary</key><dict><key>Type</key><array><string>x</string></array><key>Path</key><string>/no</string></dict>`;
    const values = {
      Protocol: "sftp",
      Nickname: "Work &amp; home",
      Hostname: "nas.example.ch",
      Port: "2222",
      Username: "anna",
    };
    const text = duck({ ...values, Path: "/srv", "Private Key File": "~/.ssh/old" }, more);
    const { drafts, left } = await read([file("a.duck", text)]);
    expect(left).toEqual([]);
    expect(drafts).toMatchObject([
      {
        name: "Work & home",
        choice: "sftp",
        typed: { host: "nas.example.ch", port: "2222", user: "anna", folder: "/srv" },
      },
    ]);
    expect(drafts[0]?.note).toContain("~/.ssh/new");
  });

  it.each([
    [
      { Protocol: "davs", Hostname: "dav.example.ch", Path: "/files" },
      "webdav",
      { address: "https://dav.example.ch/files" },
    ],
    [{ Protocol: "dav", Hostname: "10.0.0.2", Port: "8080" }, "webdav", { address: "http://10.0.0.2:8080" }],
    [
      { Protocol: "nextcloud", Hostname: "cloud.example.ch", Port: "443", Username: "anna", Path: "/" },
      "nextcloud",
      { address: "https://cloud.example.ch", user: "anna" },
    ],
    [
      { Protocol: "s3", Hostname: "s3.amazonaws.com", Port: "443", Username: "AK", Path: "/photos/2026" },
      "s3",
      { user: "AK", bucket: "photos", folder: "/2026" },
    ],
    [
      { Protocol: "s3", Hostname: "s3.example.ch", Port: "9000", Username: "AK", Path: "/photos" },
      "minio",
      { address: "https://s3.example.ch:9000", user: "AK", bucket: "photos" },
    ],
    [
      { Protocol: "ftps", Hostname: "ftp.example.ch", Port: "990" },
      "ftp",
      { host: "ftp.example.ch", port: "990", encryption: "always" },
    ],
    [
      { Protocol: "smb", Hostname: "nas.local", Port: "445", Username: "OFFICE\\anna", Path: "/photos/2026" },
      "smb",
      { host: "nas.local", user: "OFFICE\\anna", share: "photos", folder: "/2026" },
    ],
    [
      { Protocol: "swift", Hostname: "id.example.ch", Port: "443", Username: "work:Default:anna", Path: "/box" },
      "swift",
      { address: "https://id.example.ch/v3", user: "anna", project: "work", domain: "Default", container: "box" },
    ],
    [
      { Protocol: "azure", Hostname: "anna.blob.core.windows.net", Path: "/box/in" },
      "azure",
      { account: "anna", container: "box", folder: "/in" },
    ],
  ])("%o", async (values, chosen, typed) => {
    const { drafts } = await read([file("x.duck", duck(values as Record<string, string>))]);
    expect(drafts).toMatchObject([{ choice: chosen, typed }]);
    expect(drafts[0]?.typed).toEqual(typed);
  });

  it("says what it cannot use", async () => {
    const { drafts, left } = await read([
      file("Office.duck", duck({ Protocol: "box", Hostname: "office" })),
      file("x.txt", "hello"),
    ]);
    expect(drafts).toEqual([]);
    expect(left.map(({ name }) => name)).toEqual(["office", "x.txt"]);
  });
});

describe("rclone.conf", () => {
  it("makes passwords readable again", async () => {
    // From the tests of rclone.
    expect(await reveal("YWFhYWFhYWFhYWFhYWFhYXMaGgIlEQ")).toBe("potato");
    expect(await reveal("YmJiYmJiYmJiYmJiYmJiYp3gcEWbAw")).toBe("potato");
    expect(await reveal("not hidden at all")).toBe("");
  });

  it("takes over every storage that Mountli knows", async () => {
    const text = `# a comment
[cloud]
type = webdav
url = https://cloud.example.ch/remote.php/dav/files/anna
vendor = nextcloud
user = anna
pass = YWFhYWFhYWFhYWFhYWFhYXMaGgIlEQ

[nas]
type = sftp
host = nas.example.ch
user = anna
key_file = ~/.ssh/id_ed25519

[office]
type = smb
host = files.example.ch
user = anna
domain = OFFICE

[buckets]
type = s3
provider = Minio
access_key_id = AK
secret_access_key = a=b
endpoint = https://s3.example.ch

[secret]
type = crypt
remote = cloud:secret/Zürich 1
password = YWFhYWFhYWFhYWFhYWFhYXMaGgIlEQ
password2 = YmJiYmJiYmJiYmJiYmJiYp3gcEWbAw

[drive]
type = drive
client_id = 123
token = {"access_token":"x"}
`;
    const { drafts, left } = await read([file("rclone.conf", text)]);
    expect(drafts.map(({ name, choice, typed }) => [name, choice, typed])).toEqual([
      [
        "cloud",
        "nextcloud",
        { address: "https://cloud.example.ch/remote.php/dav/files/anna", user: "anna", password: "potato" },
      ],
      ["nas", "sftp", { host: "nas.example.ch", user: "anna" }],
      ["office", "smb", { host: "files.example.ch", user: "OFFICE\\anna" }],
      ["buckets", "minio", { address: "https://s3.example.ch", user: "AK", password: "a=b", style: "path" }],
      [
        "secret",
        "nextcloud",
        {
          address: "https://cloud.example.ch/remote.php/dav/files/anna/secret/Z%C3%BCrich%201",
          user: "anna",
          password: "potato",
          vault: "rclone",
          vaultPassword: "potato",
          vaultSalt: "potato",
        },
      ],
      ["drive", "googledrive", { client: "123" }],
    ]);
    expect(drafts[1]?.note).toContain("~/.ssh/id_ed25519");
    expect(left).toEqual([]);
  });

  it.each([
    ["type = sftp\nhost = a", "x:in/here", "sftp", { host: "a", folder: "in/here" }],
    ["type = sftp\nhost = a", "x:/srv/here/", "sftp", { host: "a", folder: "/srv/here" }],
    ["type = smb\nhost = a", "x:photos/2026/in", "smb", { host: "a", share: "photos", folder: "/2026/in" }],
    ["type = s3\nprovider = AWS", "x:bucket", "s3", { bucket: "bucket" }],
    ["type = s3\nprovider = AWS", "x:bucket/in", "s3", { bucket: "bucket", folder: "/in" }],
    ["type = azureblob\naccount = a", "x:box/in", "azure", { account: "a", container: "box", folder: "/in" }],
    ["type = seafile\nlibrary = L", "x:in", "seafile", { library: "L", folder: "/in" }],
    ["type = seafile", "x:L/in", "seafile", { library: "L", folder: "/in" }],
    [
      "type = webdav\nurl = https://a.example/dav",
      "x:in",
      "webdav",
      { address: "https://a.example/dav", folder: "/in" },
    ],
    ["type = pcloud", "x:", "pcloud", { region: "us" }],
  ])("finds the folder of an encrypted one: %s %s", async (around, remote, chosen, typed) => {
    const text = `[a b]\ntype = crypt\nremote = ${remote}\n[x]\n${around}`;
    const { drafts, left } = await read([file("rclone.conf", text)]);
    expect(left).toEqual([]);
    expect(drafts[0]).toMatchObject({ name: "a b", choice: chosen });
    expect(drafts[0]?.typed).toEqual({ ...typed, vault: "rclone" });
    expect(drafts[0]?.note).toBeUndefined();
  });

  it("says that a folder on FTP is counted from another place", async () => {
    const draft = async (remote: string) => {
      const text = `[x]\ntype = ftp\nhost = a\n[secret]\ntype = crypt\nremote = ${remote}`;
      return (await read([file("rclone.conf", text)])).drafts[1];
    };
    expect(await draft("x:in")).toMatchObject({ typed: { folder: "/in" }, note: expect.stringContaining("top") });
    expect((await draft("x:/in"))?.note).toBeUndefined();
    expect((await draft("x:"))?.note).toBeUndefined();
  });

  it("takes over the settings of an encrypted folder, or says why not", async () => {
    const answer = async (more: string) => {
      const text = `[x]\ntype = pcloud\n[y]\ntype = box\n[z]\ntype = crypt\nremote = x:\n[a]\ntype = crypt\n${more}`;
      return (await inside("rclone.conf", text)).at(-1)?.[1];
    };
    const settings = async (more: string) => {
      const found = await answer(`remote = x:\n${more}`);
      const typed = typeof found === "object" ? (found?.typed ?? {}) : {};
      return Object.fromEntries(Object.entries(typed).filter(([name, value]) => name.startsWith("vault") && value));
    };
    expect(await settings("directory_name_encryption = false")).toEqual({ vault: "rclone", vaultFolders: "off" });
    expect(await settings("filename_encoding = base64")).toEqual({ vault: "rclone", vaultEncoding: "base64" });
    const off = { vault: "rclone", vaultNames: "off" };
    expect(await settings("filename_encryption = off\ndirectory_name_encryption = false")).toEqual(off);
    expect(await settings("filename_encryption = off\nsuffix = none")).toEqual({ ...off, vaultSuffix: "none" });
    const obfuscated = { vault: "rclone", vaultNames: "obfuscate", vaultFolders: "off" };
    expect(
      await settings(
        "filename_encryption = obfuscate\ndirectory_name_encryption = false\nfilename_encoding = base32768",
      ),
    ).toEqual(obfuscated);
    for (const [more, why] of [
      ["remote = x:\nfilename_encryption = other", "how its names"],
      ["remote = x:\nfilename_encoding = base32768", "base32768"],
      ["remote = x:\nno_data_encryption = true", "Only the names"],
      ["remote = y:", "“y”"],
      ["remote = z:", "“z”"],
      ["remote = other:", "does not find"],
      ["remote = /srv/secret", "does not find"],
      ["remote = x,hostname=a:in", "does not find"],
      ["", "does not find"],
    ]) {
      expect(await answer(more ?? ""), more).toContain(why);
    }
  });

  it("says when the file is protected", async () => {
    const [[, answer] = []] = await inside(
      "rclone.conf",
      "# Encrypted rclone configuration File\n\nRCLONE_ENCRYPT_V0:\nabc=",
    );
    expect(answer).toContain("password");
  });
});

it("knows a library of SharePoint, but not its address", async () => {
  const text = "[team]\ntype = onedrive\nclient_id = me\ndrive_id = b!1\ndrive_type = documentLibrary";
  const { drafts } = await read([file("rclone.conf", text)]);
  expect(drafts).toHaveLength(1);
  expect(drafts[0]).toMatchObject({ choice: "sharepoint", typed: { client: "me" } });
  expect(drafts[0]?.note).toContain("address");
});

it("fills in only what the form of each choice has", async () => {
  const kinds = [
    "sftp",
    "ftp",
    "smb",
    "webdav",
    "s3",
    "b2",
    "azureblob",
    "google cloud storage",
    "swift",
    "seafile",
    "koofr",
    "pcloud",
    "dropbox",
    "onedrive",
  ];
  const text = kinds
    .map((kind) => `[${kind}]\ntype = ${kind}\nuser = anna\nusername = anna\nkey = k\nurl = https://a.example.ch`)
    .join("\n");
  const { drafts, left } = await read([file("rclone.conf", text)]);
  expect(left).toEqual([]);
  expect(drafts.map(({ name }) => name)).toEqual(kinds);
  for (const draft of drafts) expect(choice(draft.choice), draft.choice).toBeDefined();
});
