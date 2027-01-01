import { ChevronRight, File, Folder, History, Image, Pin } from "lucide-react";
import { Fragment, useCallback, useEffect, useState } from "react";
import { toProblem } from "../lib/engine";
import { ago, bytes, moment } from "../lib/format";
import { free, keep, list, restore, versions } from "../lib/store";
import { text } from "../lib/text";
import type { Abilities, Entry, Kind, Listing, Location, Version } from "../lib/types";
import { TwoDots } from "../ui/TwoDots";

export const icons: Record<Kind, typeof File> = { file: File, folder: Folder, image: Image };

/** Everything in a location, and what of it is on this device. */
export function FilesView({ location, can }: { location: Location; can: Abilities }) {
  const [folder, setFolder] = useState<number | null>(null);
  const [listing, setListing] = useState<Listing | null>(null);
  const [wrong, setWrong] = useState<string | null>(null);
  const [history, setHistory] = useState<number | null>(null);

  const look = useCallback(
    () =>
      list(location.id, folder).then(
        (found) => {
          setListing(found);
          setWrong(null);
        },
        (reason) => setWrong(toProblem(reason).message),
      ),
    [location.id, folder],
  );
  useEffect(() => {
    void look();
    // Files arrive and leave while somebody looks at them.
    const again = setInterval(() => void look(), 3000);
    return () => clearInterval(again);
  }, [look]);

  const act = async (work: Promise<unknown>) => {
    await work;
    await look();
  };

  return (
    <section aria-label={text.files.tab}>
      {listing && listing.way.length > 0 && (
        <nav className="way" aria-label={text.files.tab}>
          <button type="button" className="link" onClick={() => setFolder(null)}>
            {text.files.top}
          </button>
          {listing.way.map((step, place) => (
            <span key={step.id}>
              <ChevronRight aria-hidden />
              {place === listing.way.length - 1 ? (
                <b>{step.name}</b>
              ) : (
                <button type="button" className="link" onClick={() => setFolder(step.id)}>
                  {step.name}
                </button>
              )}
            </span>
          ))}
        </nav>
      )}
      {wrong && (
        <p className="wrong" role="alert">
          {wrong}
        </p>
      )}
      {!listing && !wrong && <p className="hint">{text.files.loading}</p>}
      {listing?.entries.length === 0 && <p className="hint">{text.files.empty}</p>}
      <ul className="rows">
        {listing?.entries.map((entry) => (
          <Fragment key={entry.id}>
            <Row
              entry={entry}
              history={history === entry.id}
              onHistory={
                location.versions && !location.readOnly && entry.kind !== "folder"
                  ? () => setHistory(history === entry.id ? null : entry.id)
                  : null
              }
              onOpen={() => setFolder(entry.id)}
              onKeep={can.keep ? () => void act(keep(location.id, entry.id, !entry.kept)) : null}
              onFree={() => void act(free(location.id, entry.id))}
            />
            {history === entry.id && <Versions location={location.id} entry={entry} onRestored={look} />}
          </Fragment>
        ))}
      </ul>
    </section>
  );
}

/** What the server still has of a file from before. */
function Versions({ location, entry, onRestored }: { location: string; entry: Entry; onRestored: () => unknown }) {
  const [found, setFound] = useState<Version[] | null>(null);
  const [busy, setBusy] = useState<string | null>(null);
  const [said, setSaid] = useState<{ wrong: boolean; message: string } | null>(null);

  const look = useCallback(() => versions(location, entry.id).then(setFound), [location, entry.id]);
  const fail = useCallback((reason: unknown) => setSaid({ wrong: true, message: toProblem(reason).message }), []);
  useEffect(() => {
    look().catch(fail);
  }, [look, fail]);

  const bring = async (version: Version) => {
    setBusy(version.id);
    setSaid(null);
    try {
      await restore(location, entry.id, version.id);
      setSaid({ wrong: false, message: text.files.restored });
      await Promise.all([look(), onRestored()]);
    } catch (reason) {
      fail(reason);
    }
    setBusy(null);
  };

  return (
    <li className="earlier">
      {said && (
        <p className={said.wrong ? "wrong" : "hint"} role={said.wrong ? "alert" : "status"}>
          {said.message}
        </p>
      )}
      {!found && !said && <p className="hint">{text.files.asking}</p>}
      {found?.length === 0 && <p className="hint">{text.files.none}</p>}
      {found && found.length > 0 && (
        <ul aria-label={`${text.files.earlier}: ${entry.name}`}>
          {found.map((version) => (
            <li key={version.id}>
              <span>{moment(version.modified)}</span>
              <small>{bytes(version.size)}</small>
              <button
                type="button"
                className="link"
                disabled={busy !== null}
                aria-label={`${text.files.restore}: ${moment(version.modified)}`}
                onClick={() => void bring(version)}
              >
                {busy === version.id ? text.files.restoring : text.files.restore}
              </button>
            </li>
          ))}
        </ul>
      )}
    </li>
  );
}

type RowProps = {
  entry: Entry;
  history: boolean;
  onOpen: () => void;
  onHistory: (() => void) | null;
  onKeep: (() => void) | null;
  onFree: () => void;
};

function Row({ entry, history, onOpen, onHistory, onKeep, onFree }: RowProps) {
  const Icon = icons[entry.kind];
  const folder = entry.kind === "folder";
  const facts = [folder ? null : bytes(entry.size), entry.modified ? ago(entry.modified) : null];
  return (
    <li>
      <Icon aria-hidden />
      <span className="names">
        {folder ? (
          <button type="button" className="plain" onClick={onOpen}>
            {entry.name}
          </button>
        ) : (
          <b>{entry.name}</b>
        )}
        <small>{entry.kept ? text.files.keeping : facts.filter(Boolean).join(", ")}</small>
      </span>
      <span className="tools">
        {!folder && !entry.kept && entry.place === "both" && entry.size > 0 && (
          <button type="button" className="link" title={text.files.freeHint} onClick={onFree}>
            {text.files.free}
          </button>
        )}
        {onHistory && (
          <button
            type="button"
            className="pin"
            aria-expanded={history}
            aria-label={`${text.files.earlier}: ${entry.name}`}
            title={text.files.earlier}
            onClick={onHistory}
          >
            <History aria-hidden />
          </button>
        )}
        {onKeep && (
          <button
            type="button"
            className="pin"
            aria-pressed={entry.kept}
            aria-label={`${entry.kept ? text.files.letGo : text.files.keep}: ${entry.name}`}
            title={entry.kept ? text.files.letGo : text.files.keep}
            onClick={onKeep}
          >
            <Pin aria-hidden />
          </button>
        )}
        {folder ? <span className="nodots" /> : <TwoDots place={entry.place} />}
      </span>
    </li>
  );
}
