// The language of the interface. It is known before anything is drawn, so a new one starts the page again.

export const languages = { en: "English", de: "Deutsch", fr: "Français", it: "Italiano" };
export type Language = keyof typeof languages;

const CHOSEN = "mountli.language";

const isLanguage = (name: string | null | undefined): name is Language =>
  Boolean(name) && Object.hasOwn(languages, name!);

/** What a person has chosen in the settings, as far as this window remembers it. */
function chosen(): Language | null {
  try {
    const name = localStorage.getItem(CHOSEN);
    return isLanguage(name) ? name : null;
  } catch {
    return null;
  }
}

/** The first one that this person understands. */
export const preferred = (wanted: readonly string[]): Language =>
  wanted.map((name) => name.slice(0, 2).toLowerCase()).find(isLanguage) ?? "en";

export const language: Language = chosen() ?? preferred(globalThis.navigator?.languages ?? []);

/** The engine remembers the choice for every window. Nothing stands for the language of the system. */
export function follow(wanted: Language | null): void {
  if (wanted === chosen()) return;
  try {
    if (wanted) localStorage.setItem(CHOSEN, wanted);
    else localStorage.removeItem(CHOSEN);
  } catch {
    // Without a memory, the page would start again and again.
    return;
  }
  if ((wanted ?? preferred(navigator.languages)) !== language) location.reload();
}
