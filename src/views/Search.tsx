import { Search as Glass } from "lucide-react";
import { useEffect, useState } from "react";
import { toProblem } from "../lib/engine";
import { find } from "../lib/store";
import { text } from "../lib/text";
import type { Hit } from "../lib/types";
import { icons } from "./FilesView";

type Props = {
  location: string;
  words: string;
  onWords: (words: string) => void;
  /** Goes to the folder of a file, or into a folder. */
  onChoose: (hit: Hit) => void;
};

/** Finds files and folders by their name, in all folders that are known. */
export function Search({ location, words, onWords, onChoose }: Props) {
  const [hits, setHits] = useState<Hit[] | null>(null);
  const [wrong, setWrong] = useState<string | null>(null);
  const wanted = words.trim();

  useEffect(() => {
    setHits(null);
    setWrong(null);
    if (!wanted) return;
    let current = true;
    // Not for every letter that somebody types.
    const soon = setTimeout(() => {
      find(location, wanted).then(
        (found) => current && setHits(found),
        (reason) => current && setWrong(toProblem(reason).message),
      );
    }, 200);
    return () => {
      current = false;
      clearTimeout(soon);
    };
  }, [location, wanted]);

  return (
    <search>
      <label className="search">
        <Glass aria-hidden />
        <input
          type="search"
          aria-label={text.files.search}
          placeholder={text.files.search}
          value={words}
          onChange={(event) => onWords(event.target.value)}
          onKeyDown={(event) => event.key === "Escape" && onWords("")}
        />
      </label>
      {wrong && (
        <p className="wrong" role="alert">
          {wrong}
        </p>
      )}
      {wanted && hits && (
        <>
          <p className="hint" role="status">
            {hits.length === 0 && `${text.files.nothing} `}
            {text.files.searchHint}
          </p>
          <ul className="rows">
            {hits.map((hit) => {
              const Icon = icons[hit.kind];
              return (
                <li key={hit.id}>
                  <Icon aria-hidden />
                  <span className="names">
                    <button type="button" className="plain" onClick={() => onChoose(hit)}>
                      {hit.name}
                    </button>
                    <small>{hit.path === "/" ? text.files.top : hit.path.slice(1).replaceAll("/", " › ")}</small>
                  </span>
                </li>
              );
            })}
          </ul>
        </>
      )}
    </search>
  );
}
