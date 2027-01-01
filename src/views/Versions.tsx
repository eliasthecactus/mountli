import { useCallback, useEffect, useState } from "react";
import { toProblem } from "../lib/engine";
import { bytes, moment } from "../lib/format";
import { restore, versions } from "../lib/store";
import { text } from "../lib/text";
import type { Entry, Version } from "../lib/types";

/** What the server still has of a file from before. */
export function Versions({
  location,
  entry,
  onRestored,
}: {
  location: string;
  entry: Entry;
  onRestored: () => unknown;
}) {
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
