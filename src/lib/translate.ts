// Sentences that the engine shares with the interface. `{}` stands for anything.

import de from "../../words/de.json";
import fr from "../../words/fr.json";
import it from "../../words/it.json";
import type { Language } from "./language";

const words: Record<Language, Record<string, string>> = { en: {}, de, fr, it };

/** Says an English sentence in another language. What nobody has translated stays as it is. */
export function translate(language: Language, sentence: string): string {
  const same = words[language][sentence];
  if (same !== undefined) return same;
  for (const [english, other] of Object.entries(words[language])) {
    const parts = partsOf(english, sentence);
    if (parts) return other.replaceAll("{}", () => translate(language, parts.shift() ?? ""));
  }
  return sentence;
}

/** What stands in the places of `{}`, if the sentence is this one. */
function partsOf(english: string, sentence: string): string[] | null {
  if (!english.includes("{}")) return null;
  const pieces = english.split("{}").map((piece) => piece.replace(/[.*+?^${}()|[\]\\]/g, "\\$&"));
  return new RegExp(`^${pieces.join("(.+?)")}$`, "s").exec(sentence)?.slice(1) ?? null;
}
