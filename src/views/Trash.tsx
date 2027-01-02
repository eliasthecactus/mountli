import { ArrowLeft } from "lucide-react";
import { useCallback, useEffect, useRef, useState } from "react";
import { toProblem } from "../lib/engine";
import { bytes, moment } from "../lib/format";
import { recover, trash } from "../lib/store";
import { text } from "../lib/text";
import type { Trash as Found, Location, Trashed } from "../lib/types";
import { icons } from "./FilesView";

/** What the person reads. The engine only knows that something did not work. */
const why = (reason: unknown) => {
  const { code, message } = toProblem(reason);
  return text.trash.problems[code] ?? message;
};

/** What was deleted on the server and can come back. */
export function Trash({ location, onBack }: { location: Location; onBack: () => void }) {
  const [found, setFound] = useState<Found | null>(null);
  const [busy, setBusy] = useState<string | null>(null);
  const [said, setSaid] = useState<{ wrong: boolean; message: string } | null>(null);
  const back = useRef<HTMLButtonElement>(null);

  const look = useCallback(() => trash(location.id).then(setFound), [location.id]);
  const fail = useCallback((reason: unknown) => setSaid({ wrong: true, message: why(reason) }), []);
  useEffect(() => {
    look().catch(fail);
  }, [look, fail]);
  // The button that led here is gone. Whoever works with the keyboard goes on from this one.
  useEffect(() => back.current?.focus(), []);

  const bring = async (item: Trashed) => {
    setBusy(item.id);
    setSaid(null);
    try {
      const { path } = await recover(location.id, item.id);
      const name = path.slice(path.lastIndexOf("/") + 1);
      const message = name === item.name ? text.trash.back(name, item.place) : text.trash.renamed(item.name, name);
      setSaid({ wrong: false, message });
      await look();
    } catch (reason) {
      fail(reason);
    }
    setBusy(null);
    back.current?.focus();
  };

  return (
    <section aria-label={text.trash.title}>
      <div className="buttons new">
        <button ref={back} type="button" onClick={onBack}>
          <ArrowLeft aria-hidden /> {text.trash.toFiles}
        </button>
      </div>
      <p className="hint">{location.readOnly ? text.trash.readOnly : text.trash.hint}</p>
      {said && (
        <p className={said.wrong ? "wrong" : "hint"} role={said.wrong ? "alert" : "status"}>
          {said.message}
        </p>
      )}
      {!found && !said && <p className="hint">{text.files.loading}</p>}
      {found?.items.length === 0 && !found.more && <p className="hint">{text.trash.empty}</p>}
      <ul className="rows" aria-label={text.trash.title}>
        {found?.items.map((item) => {
          const Icon = icons[item.kind];
          // A long way is cut off at the end, and nothing else with it.
          const facts = [
            item.deleted === null ? null : moment(item.deleted),
            item.size === null ? null : bytes(item.size),
            item.place === "/" ? null : text.trash.from(item.place.slice(1)),
          ];
          return (
            <li key={item.id}>
              <Icon aria-hidden />
              <span className="names">
                <b>{item.name}</b>
                <small>{facts.filter(Boolean).join(", ")}</small>
              </span>
              {!location.readOnly && (
                <span className="tools">
                  <button
                    type="button"
                    className="link"
                    disabled={busy !== null}
                    aria-label={`${text.files.restore}: ${item.name}`}
                    onClick={() => void bring(item)}
                  >
                    {busy === item.id ? text.files.restoring : text.files.restore}
                  </button>
                </span>
              )}
            </li>
          );
        })}
      </ul>
      {found?.more && <p className="hint">{text.trash.more}</p>}
    </section>
  );
}
