import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";
import { ago, bytes } from "./format";
import { endings, lookOf } from "./preview";
import { choice, choices, forEditing, keepsLogin, kindOf, needed, toForm } from "./providers";
import { parse, toChoice, toEdit, toLocation, toSettings } from "./route";
import { detail, happened, summary } from "./text";
import type { Location } from "./types";

describe("sizes", () => {
  it.each([
    [0, "0 bytes"],
    [999, "999 bytes"],
    [1000, "1 kB"],
    [96_400, "96.4 kB"],
    [999_499, "999 kB"],
    [999_500, "1 MB"],
    [3_200_000_000, "3.2 GB"],
    [214_000_000, "214 MB"],
    [2e18, "2000 PB"],
  ])("%d is %s", (count, expected) => expect(bytes(count)).toBe(expected));
});

describe("times", () => {
  const now = 1_000_000;
  it.each([
    [now + 30, "just now"],
    [now - 59, "just now"],
    [now - 60, "1 minute ago"],
    [now - 3599, "59 minutes ago"],
    [now - 7200, "2 hours ago"],
    [now - 90_000, "yesterday"],
    [now - 200_000, "2 days ago"],
  ])("%d is %s", (at, expected) => expect(ago(at, now)).toBe(expected));
});

describe("addresses", () => {
  it("leads back to the same location", () => {
    expect(parse(toLocation("a/b ü"))).toEqual({ page: "locations", id: "a/b ü" });
    expect(parse(toSettings)).toEqual({ page: "settings" });
    expect(parse(toChoice("s3"))).toEqual({ page: "add", choice: "s3", draft: null });
    expect(parse("#/add")).toEqual({ page: "add", choice: null, draft: null });
    expect(parse(toEdit("a/b"))).toEqual({ page: "edit", id: "a/b" });
  });
  it.each(["", "#", "#/", "#/location", "#/location/", "#/nonsense", "#/location/%"])("%s is the list", (hash) =>
    expect(parse(hash)).toEqual({ page: "locations", id: null }),
  );
});

describe("providers", () => {
  const form = (id: string, typed: Record<string, string>) => toForm(choice(id)!, typed);
  it("fills in what the service needs and keeps secrets apart", () => {
    expect(form("nextcloud", { address: "cloud.example.ch/", user: "anna b", password: "x" })).toEqual({
      provider: "webdav",
      options: {
        address: "https://cloud.example.ch/remote.php/dav/files/anna%20b",
        user: "anna b",
        preset: "nextcloud",
      },
      secrets: { password: "x" },
    });
    expect(form("b2", { region: "eu-central-003", bucket: "b" }).options.address).toBe(
      "https://s3.eu-central-003.backblazeb2.com",
    );
    expect(form("infomaniak", { region: "pub2" }).options).toMatchObject({
      region: "us-east-1",
      address: "https://s3.pub2.infomaniak.cloud",
    });
    expect(form("r2", { account: " abc " }).options).toEqual({
      preset: "r2",
      region: "auto",
      address: "https://abc.r2.cloudflarestorage.com",
    });
    expect(form("storagebox", { user: "u1", password: "x" }).options).toMatchObject({
      host: "u1.your-storagebox.de",
      port: "23",
    });
  });
  it("asks only for what a login in the browser does not bring", () => {
    const names = (id: string, byHand: boolean, known: Parameters<typeof needed>[2] = []) =>
      needed(choice(id)!, byHand, known).map((field) => field.name);
    // Every folder can be an encrypted one.
    const vault = "vaultPassword";
    expect(names("nextcloud", false)).toEqual(["address", vault]);
    expect(names("nextcloud", true)).toEqual(["address", "user", "password", vault]);
    expect(names("googledrive", false)).toEqual(["client", "clientSecret", "folder", vault]);
    expect(names("dropbox", false)).toEqual(["client", "folder", vault]);
    expect(names("dropbox", false, ["dropbox"])).toEqual(["folder", vault]);
  });
  it("asks for the settings of rclone only where they count", () => {
    const names = (typed: Record<string, string>, stored = {}) =>
      needed(choice("koofr")!, true, [], typed, stored)
        .map((field) => field.name)
        .filter((name) => name.startsWith("vault"));
    const both = ["vaultPassword", "vault"];
    expect(names({ vault: "rclone", vaultNames: "off" })).toEqual(["vaultPassword"]);
    expect(names({ vaultPassword: "x" })).toEqual(both);
    expect(names({}, { vault: "cryptomator" })).toEqual(both);
    const sealed = ["vaultSalt", "vaultNames", "vaultFolders", "vaultEncoding"];
    expect(names({ vaultPassword: "x", vault: "rclone" })).toEqual([...both, ...sealed]);
    expect(names({ vault: "rclone" }, { vault: "rclone" })).toEqual([...both, ...sealed]);
    const off = { vaultPassword: "x", vault: "rclone", vaultNames: "off" };
    expect(names(off)).toEqual([...both, "vaultSalt", "vaultNames", "vaultSuffix"]);
  });
  it("gives an option and a secret the same name", () => {
    expect(form("googledrive", { client: "me", clientSecret: "x" })).toEqual({
      provider: "googledrive",
      options: { client: "me", preset: "googledrive" },
      secrets: { client: "x" },
    });
  });
  it.each(choices.map(({ id }) => id))("%s never stores the password of an encrypted folder as an option", (id) => {
    const typed = { vault: "rclone", vaultPassword: "a public password", vaultSalt: "another public one" };
    const { options, secrets } = form(id, typed);
    expect(secrets).toEqual({ vault: "a public password", vaultSalt: "another public one" });
    expect(options.vault).toBe("rclone");
    expect(JSON.stringify(options)).not.toContain("public");
  });
  it("keeps a stored login only for the same server", () => {
    const old = { address: "https://a.example", user: "anna", preset: "nextcloud" };
    const same = (typed: Record<string, string>) => keepsLogin(old, { ...old, ...typed }, choice("webdav")!);
    expect(same({ folder: "/photos", password: "" })).toBe(true);
    expect(same({ vault: "cryptomator", vaultPassword: "x" })).toBe(true);
    expect(same({ vault: "rclone", vaultNames: "off", vaultSuffix: ".x", vaultSalt: "x" })).toBe(true);
    expect(same({ address: "https://b.example" })).toBe(false);
    expect(same({ user: "" })).toBe(false);
  });

  it.each(choices.map((each) => [each.id, each] as const))("%s can be changed later", (id, each) => {
    expect(forEditing(each.provider)).toBeDefined();
    expect(kindOf(each.provider, { preset: id })).toBe(each.name);
  });
});

describe("sentences", () => {
  const location: Location = {
    id: "x",
    name: "X",
    provider: "sftp",
    address: "x.example.ch",
    options: {},
    readOnly: false,
    never: [],
    everything: false,
    saveMoney: false,
    photos: "",
    versions: false,
    trash: false,
    folder: null,
    paused: false,
    problem: null,
    place: "sending",
    waiting: { changes: 1, bytes: 5000, saving: false },
    conflicts: [{ id: 1, mine: "/a (from this device, 1 Jan)", other: "/a", at: 0 }],
    refused: [],
    missing: [],
    shared: [],
    deletions: 0,
    unreachableSince: null,
    space: { used: 0, limit: 1 },
    activity: [],
    kept: [],
  };
  it("counts one and many", () => {
    expect(summary(location)).toBe("1 change on its way");
    expect(summary({ ...location, waiting: { changes: 2, bytes: 0, saving: false } })).toBe("2 changes on their way");
    expect(summary({ ...location, place: "conflict" })).toBe("1 file changed in two places");
  });
  it("says that a change waits for a network that costs nothing", () => {
    const saving: Location = { ...location, waiting: { changes: 3, bytes: 0, saving: true } };
    expect(summary(saving)).toBe("3 changes wait for Wi-Fi");
    expect(detail(saving)).toBe("This network may cost money. What you open still comes.");
  });
  it("says what waits when a server is gone", () => {
    const gone: Location = { ...location, place: "unreachable", unreachableSince: 400 };
    expect(detail(gone, 1000)).toBe(
      "Last seen 10 minutes ago. 1 change waits on this device. Mountli tries again by itself.",
    );
    expect(detail({ ...gone, unreachableSince: null, waiting: { changes: 0, bytes: 0, saving: false } })).toBe(
      "Mountli tries again by itself.",
    );
  });
  it("tells one saved file from a folder full", () => {
    const saved = { name: "a", kind: "file", place: "both", event: "saved", at: 0 } as const;
    expect(happened({ ...saved, files: 1 }, 120)).toBe("Saved 2 minutes ago");
    expect(happened({ ...saved, files: 12 }, 120)).toBe("12 files saved 2 minutes ago");
  });
});

describe("what a browser can show", () => {
  it("is decided by the ending", () => {
    expect(lookOf("Lake.JPG")).toBe("image");
    expect(lookOf("a.b.html")).toBe("text");
    for (const name of ["paper.pdf", ".png", "png", "", "a."]) expect(lookOf(name)).toBeNull();
  });

  it("is the same on the server", () => {
    const server = readFileSync("crates/web/src/content.rs", "utf8");
    const arms = server.slice(server.indexOf("fn kind("), server.indexOf("_ => return None"));
    const known = [...arms.matchAll(/"([a-z0-9]+)"/g)].map(([, ending]) => ending);
    expect(Object.values(endings).join(" ").split(" ").sort()).toEqual(known.sort());
  });
});
