import { type FormEvent, useState } from "react";
import { addressOf, toProblem } from "../lib/engine";
import { move, removeFile } from "../lib/store";
import { text } from "../lib/text";
import type { Entry } from "../lib/types";
import { Versions } from "./Versions";

type Props = {
  location: string;
  entry: Entry;
  folder: number;
  /** Whether anything may be changed. */
  change: boolean;
  earlier: boolean;
  onMove: () => void;
  /** Something is different now, and somebody may go on here. */
  onChanged: () => unknown;
  /** The same, and there is nothing more to do here. */
  onDone: () => unknown;
};

/** Everything that can be done with one file or folder, below its name. */
export function Actions({ location, entry, folder, change, earlier, onMove, onChanged, onDone }: Props) {
  const [step, setStep] = useState<"all" | "rename" | "remove" | "earlier">("all");
  const [wrong, setWrong] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  const act = async (work: Promise<unknown>) => {
    setBusy(true);
    setWrong(null);
    try {
      await work;
      await onDone();
    } catch (reason) {
      setWrong(toProblem(reason).message);
      setBusy(false);
    }
  };

  if (step === "earlier") return <Versions location={location} entry={entry} onRestored={onChanged} />;
  return (
    <li className="earlier">
      {wrong && (
        <p className="wrong" role="alert">
          {wrong}
        </p>
      )}
      {step === "all" && (
        <div className="buttons">
          {entry.kind !== "folder" && (
            <a href={addressOf(location, entry.id)} download>
              {text.files.download}
            </a>
          )}
          {change && (
            <>
              <button type="button" onClick={() => setStep("rename")}>
                {text.files.rename}
              </button>
              <button type="button" onClick={onMove}>
                {text.files.move}
              </button>
              <button type="button" onClick={() => setStep("remove")}>
                {text.files.remove}
              </button>
            </>
          )}
          {earlier && (
            <button type="button" onClick={() => setStep("earlier")}>
              {text.files.earlier}
            </button>
          )}
        </div>
      )}
      {step === "rename" && (
        <NameForm
          label={text.files.newName}
          value={entry.name}
          button={text.files.save}
          busy={busy}
          onName={(name) => void act(move(location, entry.id, folder, name))}
          onCancel={() => setStep("all")}
        />
      )}
      {step === "remove" && (
        <div role="alertdialog" aria-label={text.files.remove}>
          <p>{entry.kind === "folder" ? text.files.removingFolder(entry.name) : text.files.removing(entry.name)}</p>
          <div className="buttons">
            <button type="button" onClick={() => setStep("all")}>
              {text.files.no}
            </button>
            <button
              type="button"
              className="danger"
              disabled={busy}
              onClick={() => void act(removeFile(location, entry.id))}
            >
              {text.files.yes}
            </button>
          </div>
        </div>
      )}
    </li>
  );
}

type NameProps = {
  label: string;
  value: string;
  button: string;
  busy: boolean;
  onName: (name: string) => void;
  onCancel: () => void;
};

/** One line for a name. The ending of a file is not selected, because it usually stays. */
export function NameForm({ label, value, button, busy, onName, onCancel }: NameProps) {
  const go = (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault();
    const name = String(new FormData(event.currentTarget).get("name")).trim();
    if (name) onName(name);
  };
  const begin = (input: HTMLInputElement | null) => {
    if (!input || input === document.activeElement) return;
    input.focus();
    const end = value.lastIndexOf(".");
    input.setSelectionRange(0, end > 0 ? end : value.length);
  };
  return (
    <form className="name" onSubmit={go}>
      <label className="field">
        <span>{label}</span>
        <input ref={begin} name="name" defaultValue={value} maxLength={255} required autoComplete="off" />
      </label>
      <div className="buttons">
        <button type="submit" className="main" disabled={busy}>
          {button}
        </button>
        <button type="button" onClick={onCancel}>
          {text.files.cancel}
        </button>
      </div>
    </form>
  );
}
