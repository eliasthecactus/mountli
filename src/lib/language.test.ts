import { readFileSync } from "node:fs";
import { afterEach, describe, expect, it, vi } from "vitest";
import de from "../../words/de.json";
import fr from "../../words/fr.json";
import it_ from "../../words/it.json";
import { languages, preferred } from "./language";
import { choices } from "./providers";
import { translate } from "./translate";
import type { Location } from "./types";
import german from "./words/de";
import english from "./words/en";
import french from "./words/fr";
import italian from "./words/it";

const others = { de, fr, it: it_ };
const own = { de: german, fr: french, it: italian };

/** Every text in here, with the way to it. A function is called with something that can be found again. */
function texts(from: unknown, way = ""): [string, string][] {
  if (typeof from === "string") return [[way, from]];
  if (typeof from === "function") return [[way, String(from("7", "8"))]];
  return Object.entries(from as object).flatMap(([name, each]) => texts(each, `${way}.${name}`));
}

/** Sentences with something in them, as the files in `words/` write them. */
const plain = (sentence: string) => sentence.replace(/\{[^}]*\}/g, "{}").replace(/\\"/g, '"');

describe("languages", () => {
  it("takes the first one that somebody understands", () => {
    expect(preferred(["rm-CH", "de-CH", "en"])).toBe("de");
    expect(preferred(["FR"])).toBe("fr");
    expect(preferred(["pt", "es"])).toBe("en");
    expect(preferred([])).toBe("en");
  });

  it.each(["de", "fr", "it"] as const)("%s says everything that English says", (name) => {
    const [ours, theirs] = [new Map(texts(english.text)), new Map(texts(own[name].text))];
    expect([...theirs.keys()]).toEqual([...ours.keys()]);
    for (const [way, sentence] of theirs) {
      expect(sentence.length, way).toBeGreaterThan(0);
      for (const sign of ["7", "8"]) expect(sentence.includes(sign), way).toBe(ours.get(way)?.includes(sign));
    }
    expect(Object.keys(others[name])).toEqual(Object.keys(de));
  });

  it("is written as it is in Switzerland, and without dashes", () => {
    const all = Object.keys(own).flatMap((name) => [
      ...texts(own[name as keyof typeof own].text).map(([, sentence]) => sentence),
      ...Object.values(others[name as keyof typeof others]),
    ]);
    for (const sentence of all) expect(sentence).not.toMatch(/[ß–—]/);
    for (const sentence of [...texts(german.text).map(([, each]) => each), ...Object.values(de)])
      expect(sentence).not.toMatch(/[«»„“”]/);
  });

  it("knows every label of the forms", () => {
    const names = new Set(choices.map((choice) => choice.name));
    const same = ["Cryptomator", "rclone crypt", "base64"];
    for (const { fields, note } of choices) {
      const labels = fields.flatMap(({ label, hint, choices = [] }) => [
        label,
        hint,
        ...choices.map(([, each]) => each),
      ]);
      for (const label of [note, ...labels])
        if (label && !same.includes(label) && !names.has(label)) expect(Object.keys(de)).toContain(label);
    }
  });

  it("knows every sentence of the engine and of the other programs", () => {
    const errors = ["crates/engine/src/error.rs", "crates/storage/src/error.rs"]
      .map((file) => readFileSync(file, "utf8"))
      .flatMap((file) =>
        [...file.matchAll(/#\[error\("((?:[^"\\]|\\.)*)"/g)].map(([, sentence]) => plain(sentence ?? "")),
      )
      .filter((sentence) => sentence !== "{}");
    expect(errors.length).toBeGreaterThan(30);
    for (const sentence of errors) expect(Object.keys(de)).toContain(sentence);
    const found = [...readFileSync("src/lib/import.ts", "utf8").matchAll(/"([A-Za-z][^"]* [^"]*\.)"/g)];
    for (const [, sentence] of found) expect(Object.keys(de)).toContain(sentence);
  });

  it("puts the parts of a sentence into their places", () => {
    expect(translate("de", "The server refuses this: this location is read only")).toBe(
      "Der Server lehnt das ab: dieser Ort ist nur zum Lesen",
    );
    expect(translate("it", "Anna (1+1) has this file open.")).toBe("Anna (1+1) ha aperto questo file.");
    expect(translate("fr", "Nobody has translated this.")).toBe("Nobody has translated this.");
    expect(translate("en", "The storage is full.")).toBe("The storage is full.");
  });
});

describe("a window in another language", () => {
  const load = async (...wanted: string[]) => {
    vi.resetModules();
    vi.stubGlobal("navigator", { languages: wanted });
    return { ...(await import("./text")), ...(await import("./format")), providers: await import("./providers") };
  };
  afterEach(() => void vi.unstubAllGlobals());

  it("speaks German", async () => {
    const { bytes, ago, moment, detail, providers } = await load("de-CH");
    expect([bytes(96_400), bytes(3)]).toEqual(["96.4 kB", "3 Bytes"]);
    expect(ago(0, 7200)).toBe("vor 2 Stunden");
    expect(moment(Date.parse("2026-11-05T13:30:00") / 1000)).toBe("05.11.2026, 13.30 Uhr");
    const problem = { code: "login", message: "The server does not accept the login.", detail: null };
    expect(detail({ paused: false, problem } as Location)).toBe("Der Server akzeptiert die Anmeldung nicht.");
    expect(providers.choice("sftp")?.fields[2]?.label).toBe("Benutzername");
  });

  it("speaks French and Italian", async () => {
    const french = await load("fr-CH");
    expect([french.bytes(96_400), french.ago(0, 30), french.ago(0, 7200)]).toEqual([
      "96,4 ko",
      "à l'instant",
      "il y a 2 heures",
    ]);
    const italian = await load("it-CH");
    expect([italian.bytes(96_400), italian.ago(0, 7200)]).toEqual(["96.4 kB", "2 ore fa"]);
  });

  it("has a name for every language", () => expect(Object.keys(languages)).toEqual(["en", ...Object.keys(others)]));
});
