// The words of the interface in the language of the person who reads them.

import { language } from "./language";
import { translate } from "./translate";
import type { Location, Place } from "./types";
import de from "./words/de";
import en from "./words/en";
import fr from "./words/fr";
import it from "./words/it";

export type Words = typeof en;

const words: Words = { en, de, fr, it }[language];
export const { places, summary, happened, text } = words;

/** What the two dots say. They only know whether the files are in both places. */
export const placeOf = (location: Location): Place =>
  location.paused || location.problem ? "unreachable" : location.place;

/** What a person should know about a location. */
export const detail = (location: Location, now?: number): string =>
  location.problem && !location.paused ? say(location.problem.message) : words.detail(location, now);

/** For sentences that are written in English elsewhere: in `providers.ts`, in `import.ts`, and in the engine. */
export const say = (sentence: string): string => translate(language, sentence);
