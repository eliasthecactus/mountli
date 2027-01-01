// Which files a browser can show. `crates/web/src/content.rs` is the other side of this file and has the last word.

export type Look = "image" | "video" | "audio" | "text";

export const endings: Record<Look, string> = {
  image: "avif bmp gif ico jpeg jpg png webp",
  video: "m4v mp4 mov webm",
  audio: "flac m4a mp3 oga ogg opus wav",
  text:
    "c conf cpp css csv go h htm html ini java js json kt log md php ps1 py rb rs sh sql svg swift toml ts tsx txt " +
    "xml yaml yml",
};

const looks = new Map(
  Object.entries(endings).flatMap(([look, all]) => all.split(" ").map((ending) => [ending, look as Look] as const)),
);

export const lookOf = (name: string): Look | null =>
  looks.get(/.\.([^.]+)$/.exec(name)?.[1]?.toLowerCase() ?? "") ?? null;
