import { describe, expect, it } from "vitest";
import { ago, bytes } from "./format";
import { parse, toLocation, toSettings } from "./route";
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
  });
  it.each(["", "#", "#/", "#/location", "#/location/", "#/nonsense"])("%s is the list", (hash) =>
    expect(parse(hash)).toEqual({ page: "locations", id: null }),
  );
});

describe("sentences", () => {
  const location: Location = {
    id: "x",
    name: "X",
    provider: "sftp",
    address: "x.example.ch",
    readOnly: false,
    place: "sending",
    waiting: { files: 1, bytes: 5000 },
    conflicts: 1,
    unreachableSince: null,
    space: { used: 0, limit: 1 },
    activity: [],
    kept: [],
  };
  it("counts one and many", () => {
    expect(summary(location)).toBe("1 file on its way");
    expect(summary({ ...location, waiting: { files: 2, bytes: 0 } })).toBe("2 files on their way");
    expect(summary({ ...location, place: "conflict" })).toBe("1 file changed in two places");
  });
  it("says what waits when a server is gone", () => {
    const gone: Location = { ...location, place: "unreachable", unreachableSince: 400 };
    expect(detail(gone, 1000)).toBe(
      "Last seen 10 minutes ago. 1 change waits on this device. Mountli tries again by itself.",
    );
    expect(detail({ ...gone, unreachableSince: null, waiting: { files: 0, bytes: 0 } })).toBe(
      "Mountli tries again by itself.",
    );
  });
  it("tells one saved file from a folder full", () => {
    const saved = { name: "a", kind: "file", place: "both", event: "saved", at: 0 } as const;
    expect(happened({ ...saved, files: 1 }, 120)).toBe("Saved 2 minutes ago");
    expect(happened({ ...saved, files: 12 }, 120)).toBe("12 files saved 2 minutes ago");
  });
});
