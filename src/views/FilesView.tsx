import { ChevronRight, Ellipsis, File, Folder, FolderPlus, History, Image, Pin, Trash2, Upload } from "lucide-react";
import { type DragEvent, Fragment, type RefObject, useCallback, useEffect, useRef, useState } from "react";
import { addressOf, inApp, toProblem } from "../lib/engine";
import { ago, bytes } from "../lib/format";
import { lookOf } from "../lib/preview";
import { createFolder, free, keep, list, move } from "../lib/store";
import { text } from "../lib/text";
import type { Abilities, Entry, Kind, Listing, Location } from "../lib/types";
import { upload, useUploads } from "../lib/uploads";
import { TwoDots } from "../ui/TwoDots";
import { Actions, NameForm } from "./Actions";
import { Preview } from "./Preview";
import { Search } from "./Search";
import { Trash } from "./Trash";
import { Uploads } from "./Uploads";
import { Versions } from "./Versions";

export const icons: Record<Kind, typeof File> = { file: File, folder: Folder, image: Image };

/**
 * Everything in a location, and what of it is on this device. In the app, files are opened in the folder that the system
 * shows. A browser has no such folder, so there, everything can be done here.
 */
export function FilesView({ location, can }: { location: Location; can: Abilities }) {
  const [folder, setFolder] = useState<number | null>(null);
  const [listing, setListing] = useState<Listing | null>(null);
  const [words, setWords] = useState("");
  const [wrong, setWrong] = useState<string | null>(null);
  const [open, setOpen] = useState<number | null>(null);
  const [shown, setShown] = useState<Entry | null>(null);
  const [moving, setMoving] = useState<Entry | null>(null);
  const [trash, setTrash] = useState(false);
  const bin = useRef<HTMLButtonElement>(null);
  const change = !inApp && !location.readOnly;
  const fail = (reason: unknown) => setWrong(toProblem(reason).message);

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
  const arriving = useUploads(({ uploads }) => uploads.length);
  // biome-ignore lint/correctness/useExhaustiveDependencies: a file that has arrived is in the list at once
  useEffect(() => {
    void look();
    // Files arrive and leave while somebody looks at them.
    const again = setInterval(() => void look(), 3000);
    return () => clearInterval(again);
  }, [look, arriving]);

  const act = async (work: Promise<unknown>) => {
    await work;
    await look();
  };
  const enter = (id: number | null) => {
    setFolder(id);
    setOpen(null);
  };
  const close = async () => {
    setOpen(null);
    await look();
  };
  const place = async (entry: Entry) => {
    try {
      await move(location.id, entry.id, folder, entry.name);
      setMoving(null);
      await look();
    } catch (reason) {
      fail(reason);
    }
  };
  // Until the server has answered, the folder from before is shown. Nothing may end up in there by mistake.
  const arrived = listing !== null && (folder === null ? listing.way.length === 0 : listing.folder === folder);
  const searching = words.trim() !== "";
  const visible = listing?.entries.filter((entry) => entry.kind !== "folder" && lookOf(entry.name)) ?? [];

  const rows = (
    <ul className="rows">
      {listing?.entries.map((entry) => (
        <Fragment key={entry.id}>
          <Row
            location={location.id}
            entry={entry}
            open={open === entry.id}
            onOpen={entry.kind === "folder" ? () => enter(entry.id) : () => setShown(entry)}
            onMore={
              !inApp || (location.versions && !location.readOnly && entry.kind !== "folder")
                ? () => setOpen(open === entry.id ? null : entry.id)
                : null
            }
            onKeep={can.keep ? () => void act(keep(location.id, entry.id, !entry.kept)) : null}
            onFree={can.keep || inApp ? () => void act(free(location.id, entry.id)) : null}
          />
          {open === entry.id &&
            (inApp ? (
              <Versions location={location.id} entry={entry} onRestored={look} />
            ) : (
              <Actions
                location={location.id}
                entry={entry}
                folder={listing.folder}
                change={change}
                earlier={location.versions && change && entry.kind !== "folder"}
                onMove={() => {
                  setMoving(entry);
                  setOpen(null);
                }}
                onChanged={look}
                onDone={close}
              />
            ))}
        </Fragment>
      ))}
    </ul>
  );

  if (trash) {
    const leave = async () => {
      setTrash(false);
      await look();
      bin.current?.focus();
    };
    return <Trash location={location} onBack={() => void leave()} />;
  }
  return (
    <section aria-label={text.files.tab}>
      <Search
        location={location.id}
        words={words}
        onWords={setWords}
        onChoose={(hit) => {
          const inside = hit.kind === "folder";
          enter(inside ? hit.id : hit.folder);
          // What can be done with the file is open already.
          if (!inside && !inApp) setOpen(hit.id);
          setWords("");
        }}
      />
      {!searching && (
        <Tools
          location={location.id}
          folder={change && listing ? listing.folder : null}
          ready={arrived}
          bin={bin}
          onDone={look}
          onTrash={location.trash ? () => setTrash(true) : null}
        />
      )}
      {!inApp && <Uploads location={location.id} />}
      {moving && (
        <section className="notice calm" aria-label={text.files.move}>
          <b>{text.files.moving(moving.name)}</b>
          <p>{text.files.movingHint}</p>
          <div className="buttons">
            <button type="button" className="main" onClick={() => void place(moving)}>
              {text.files.moveHere}
            </button>
            <button type="button" onClick={() => setMoving(null)}>
              {text.files.cancel}
            </button>
          </div>
        </section>
      )}
      {listing && listing.way.length > 0 && !searching && (
        <nav className="way" aria-label={text.files.tab}>
          <button type="button" className="link" onClick={() => enter(null)}>
            {text.files.top}
          </button>
          {listing.way.map((step, at) => (
            <span key={step.id}>
              <ChevronRight aria-hidden />
              {at === listing.way.length - 1 ? (
                <b>{step.name}</b>
              ) : (
                <button type="button" className="link" onClick={() => enter(step.id)}>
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
      {listing?.entries.length === 0 && !searching && <p className="hint">{text.files.empty}</p>}
      {searching ? null : change && listing ? (
        <Target ready={arrived} onFiles={(files) => upload(location.id, listing.folder, files)}>
          {rows}
        </Target>
      ) : (
        rows
      )}
      {shown && (
        <Preview location={location.id} entry={shown} all={visible} onShow={setShown} onClose={() => setShown(null)} />
      )}
    </section>
  );
}

type ToolsProps = {
  location: string;
  /** Nothing if nobody may change anything here. */
  folder: number | null;
  ready: boolean;
  bin: RefObject<HTMLButtonElement | null>;
  onDone: () => unknown;
  onTrash: (() => void) | null;
};

/** Uploading, a new folder, and what was deleted. */
function Tools({ location, folder, ready, bin, onDone, onTrash }: ToolsProps) {
  const [naming, setNaming] = useState(false);
  const [wrong, setWrong] = useState<string | null>(null);
  const create = async (name: string) => {
    try {
      await createFolder(location, folder, name);
      setNaming(false);
      setWrong(null);
      await onDone();
    } catch (reason) {
      setWrong(toProblem(reason).message);
    }
  };
  if (naming) {
    return (
      <div className="new">
        {wrong && (
          <p className="wrong" role="alert">
            {wrong}
          </p>
        )}
        <NameForm
          label={text.files.folderName}
          value=""
          button={text.files.create}
          busy={!ready}
          onName={(name) => void create(name)}
          onCancel={() => setNaming(false)}
        />
      </div>
    );
  }
  if (folder === null && !onTrash) return null;
  return (
    <div className="buttons new">
      {folder !== null && (
        <>
          <label aria-disabled={!ready}>
            <Upload aria-hidden /> {text.uploads.button}
            <input
              type="file"
              multiple
              disabled={!ready}
              onChange={(event) => {
                upload(location, folder, event.target.files ?? []);
                event.target.value = "";
              }}
            />
          </label>
          <button type="button" disabled={!ready} onClick={() => setNaming(true)}>
            <FolderPlus aria-hidden /> {text.files.newFolder}
          </button>
        </>
      )}
      {onTrash && (
        <button ref={bin} type="button" onClick={onTrash}>
          <Trash2 aria-hidden /> {text.trash.title}
        </button>
      )}
    </div>
  );
}

type TargetProps = { ready: boolean; onFiles: (files: File[]) => void; children: React.ReactNode };

/** Takes files that somebody drags into the window. */
function Target({ ready, onFiles, children }: TargetProps) {
  const [over, setOver] = useState(false);
  const has = (event: DragEvent) => event.dataTransfer.types.includes("Files");
  return (
    // biome-ignore lint/a11y/noStaticElementInteractions: the button above does the same without a mouse
    <div
      className={over ? "target over" : "target"}
      onDragOver={(event) => {
        if (!has(event)) return;
        event.preventDefault();
        setOver(true);
      }}
      onDragLeave={(event) => {
        if (!event.currentTarget.contains(event.relatedTarget as Node | null)) setOver(false);
      }}
      onDrop={(event) => {
        if (!has(event)) return;
        event.preventDefault();
        setOver(false);
        if (!ready) return;
        // A folder has no content to send.
        const items = [...event.dataTransfer.items].filter((item) => !item.webkitGetAsEntry?.()?.isDirectory);
        onFiles(items.map((item) => item.getAsFile()).filter((file) => file !== null));
      }}
    >
      {over && <p className="drop">{text.uploads.drop}</p>}
      {children}
    </div>
  );
}

type RowProps = {
  location: string;
  entry: Entry;
  open: boolean;
  onOpen: () => void;
  onMore: (() => void) | null;
  onKeep: (() => void) | null;
  onFree: (() => void) | null;
};

function Row({ location, entry, open, onOpen, onMore, onKeep, onFree }: RowProps) {
  const Icon = icons[entry.kind];
  const folder = entry.kind === "folder";
  const facts = [
    folder ? null : bytes(entry.size),
    entry.modified ? ago(entry.modified) : null,
    entry.taken === null ? null : text.taken(entry.taken),
  ];
  const more = inApp ? text.files.earlier : text.files.more;
  const MoreIcon = inApp ? History : Ellipsis;
  return (
    <li>
      <Icon aria-hidden />
      <span className="names">
        {folder || (!inApp && lookOf(entry.name)) ? (
          <button type="button" className="plain" onClick={onOpen}>
            {entry.name}
          </button>
        ) : inApp ? (
          <b>{entry.name}</b>
        ) : (
          <a className="plain" href={addressOf(location, entry.id)} download>
            {entry.name}
          </a>
        )}
        <small>{entry.kept && entry.taken === null ? text.files.keeping : facts.filter(Boolean).join(", ")}</small>
      </span>
      <span className="tools">
        {onFree && !folder && !entry.kept && entry.place === "both" && entry.size > 0 && (
          <button type="button" className="link" title={text.files.freeHint} onClick={onFree}>
            {text.files.free}
          </button>
        )}
        {onMore && (
          <button
            type="button"
            className="pin"
            aria-expanded={open}
            aria-label={`${more}: ${entry.name}`}
            title={more}
            onClick={onMore}
          >
            <MoreIcon aria-hidden />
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
