import { ChevronLeft, ChevronRight, Download, X } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import { addressOf } from "../lib/engine";
import { lookOf } from "../lib/preview";
import { text } from "../lib/text";
import type { Entry } from "../lib/types";

/** More than this is no fun in a browser. */
const MOST = 1 << 20;

type Props = { location: string; entry: Entry; all: Entry[]; onShow: (entry: Entry) => void; onClose: () => void };

/** One file over everything else, with the way to the one before and after it. */
export function Preview({ location, entry, all, onShow, onClose }: Props) {
  const dialog = useRef<HTMLDialogElement>(null);
  useEffect(() => dialog.current?.showModal(), []);
  const at = all.findIndex(({ id }) => id === entry.id);
  const [before, after] = [all[at - 1], all[at + 1]];
  const turn = (event: React.KeyboardEvent) => {
    // The arrows belong to a film or a text while somebody is in it.
    if ((event.target as Element).closest("video, audio, pre")) return;
    if (event.key === "ArrowLeft" && before) onShow(before);
    if (event.key === "ArrowRight" && after) onShow(after);
  };
  return (
    <dialog ref={dialog} className="preview" aria-label={entry.name} onClose={onClose} onKeyDown={turn}>
      <header>
        <b>{entry.name}</b>
        <span className="tools">
          <button
            type="button"
            className="pin"
            aria-label={text.files.previous}
            disabled={!before}
            onClick={() => before && onShow(before)}
          >
            <ChevronLeft aria-hidden />
          </button>
          <button
            type="button"
            className="pin"
            aria-label={text.files.next}
            disabled={!after}
            onClick={() => after && onShow(after)}
          >
            <ChevronRight aria-hidden />
          </button>
          <a className="pin" aria-label={text.files.download} href={addressOf(location, entry.id)} download>
            <Download aria-hidden />
          </a>
          <button type="button" className="pin" aria-label={text.files.close} onClick={() => dialog.current?.close()}>
            <X aria-hidden />
          </button>
        </span>
      </header>
      <Content key={entry.id} location={location} entry={entry} />
    </dialog>
  );
}

function Content({ location, entry }: { location: string; entry: Entry }) {
  const [failed, setFailed] = useState(false);
  const address = addressOf(location, entry.id, true);
  const fail = () => setFailed(true);
  if (failed) return <p role="alert">{text.files.unreadable}</p>;
  switch (lookOf(entry.name)) {
    case "image":
      return <img src={address} alt={entry.name} onError={fail} />;
    case "video":
      // biome-ignore lint/a11y/useMediaCaption: nobody knows whether there are any
      return <video src={address} controls onError={fail} />;
    case "audio":
      // biome-ignore lint/a11y/useMediaCaption: nobody knows whether there are any
      return <audio src={address} controls onError={fail} />;
    default:
      return <Words address={address} long={entry.size > MOST} onFail={fail} />;
  }
}

function Words({ address, long, onFail }: { address: string; long: boolean; onFail: () => void }) {
  const [words, setWords] = useState<string | null>(null);
  // biome-ignore lint/correctness/useExhaustiveDependencies: another address is another component
  useEffect(() => {
    const headers: HeadersInit = long ? { Range: `bytes=0-${MOST - 1}` } : {};
    fetch(address, { headers })
      .then((answer) => (answer.ok ? answer.text() : Promise.reject(answer.status)))
      .then(setWords, onFail);
  }, []);
  if (words === null) return <p>{text.files.loading}</p>;
  return (
    <>
      {long && <p>{text.files.beginning}</p>}
      {/* biome-ignore lint/a11y/noNoninteractiveTabindex: a long text has to scroll without a mouse */}
      <pre tabIndex={0}>{words}</pre>
    </>
  );
}
