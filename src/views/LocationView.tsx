import { ArrowLeft, Check, Cloud, FolderOpen, HardDrive, History } from "lucide-react";
import { useEffect, useState } from "react";
import { inApp } from "../lib/engine";
import { choice, kindOf } from "../lib/providers";
import { toEdit, toLocations } from "../lib/route";
import { decide, decideDeletions, openFolder, pause, remove, retry, room } from "../lib/store";
import { detail, happened, placeOf, say, summary, text } from "../lib/text";
import type { Abilities, Conflict, Location } from "../lib/types";
import { TwoDots } from "../ui/TwoDots";
import { FilesView, icons } from "./FilesView";
import { PhotoAccess } from "./PhotoAccess";

const tabs = { activity: text.activity, files: text.files.tab, here: text.onThisDevice } as const;
type Tab = keyof typeof tabs;

type Props = { location: Location; can: Abilities; narrow: boolean };

export function LocationView({ location, can, narrow }: Props) {
  const [tab, setTab] = useState<Tab>("activity");
  const [removing, setRemoving] = useState(false);
  const [free, setFree] = useState<number | null>(null);
  const { id, paused, problem } = location;
  const away = paused || problem !== null || location.place === "unreachable";
  useEffect(() => {
    let current = true;
    setFree(null);
    const ask = async () => {
      const found = await room(id).catch(() => null);
      if (current) setFree(found?.free ?? null);
    };
    if (!away) void ask();
    return () => {
      current = false;
    };
  }, [id, away]);
  const all = (Object.keys(tabs) as Tab[]).filter((name) => name !== "here" || can.keep);
  return (
    <article className="page">
      {narrow && (
        <a className="back" href={toLocations}>
          <ArrowLeft aria-hidden /> {text.back}
        </a>
      )}
      <header>
        <h1>{location.name}</h1>
        <p>
          {kindOf(location.provider, location.options)}, {location.address}
          {location.readOnly && `, ${text.readOnly.toLowerCase()}`}
          {free !== null && `, ${text.free(free)}`}
        </p>
        {location.folder && !inApp && <p className="path">{location.folder}</p>}
      </header>
      <div className="summary">
        <TwoDots place={placeOf(location)} big />
        <div>
          <b>{summary(location)}</b>
          <p>{detail(location)}</p>
        </div>
      </div>
      <div className="buttons">
        {location.folder && inApp && (
          <button type="button" className="main" onClick={() => void openFolder(id)}>
            <FolderOpen aria-hidden /> {text.actions.open}
          </button>
        )}
        {problem?.code === "login" && can.manage && choice(location.options.preset ?? "")?.browser && (
          <a className="main" href={toEdit(id)}>
            {text.login.again}
          </a>
        )}
        {(problem || location.place === "unreachable") && !paused && (
          <button type="button" onClick={() => void retry(id)}>
            {text.actions.retry}
          </button>
        )}
        {can.pause && (
          <button type="button" onClick={() => void pause(id, !paused)}>
            {paused ? text.actions.resume : text.actions.pause}
          </button>
        )}
        {can.manage && <a href={toEdit(id)}>{text.actions.edit}</a>}
        {can.manage && (
          <button type="button" onClick={() => setRemoving(true)}>
            {text.actions.remove}
          </button>
        )}
      </div>
      {removing && <Removal location={location} onClose={() => setRemoving(false)} />}
      {location.photos && <PhotoAccess />}
      {location.deletions > 0 && (
        <section className="notice">
          <b>{text.deletions.title(location.deletions)}</b>
          <p>{text.deletions.hint}</p>
          <div className="buttons">
            <button type="button" onClick={() => void decideDeletions(id, false)}>
              {text.deletions.no}
            </button>
            <button type="button" onClick={() => void decideDeletions(id, true)}>
              {text.deletions.yes}
            </button>
          </div>
        </section>
      )}
      {location.conflicts.length > 0 && (
        <section className="notice">
          <b>{text.conflicts.title}</b>
          <p>{text.conflicts.hint}</p>
          {location.conflicts.map((conflict) => (
            <Decision key={conflict.id} id={id} conflict={conflict} />
          ))}
        </section>
      )}
      {location.shared.length > 0 && (
        <section className="notice">
          <b>{text.shared.title}</b>
          <p>{text.shared.hint}</p>
          <ul>
            {location.shared.map(({ name, who }) => (
              <li key={name}>{text.shared.who(name, who)}</li>
            ))}
          </ul>
        </section>
      )}
      <Unable title={text.refused} files={location.refused} />
      <Unable title={text.missing} files={location.missing} />
      <fieldset className="tabs" aria-label={location.name}>
        {all.map((name) => (
          <button key={name} type="button" aria-pressed={name === tab} onClick={() => setTab(name)}>
            {tabs[name]}
          </button>
        ))}
      </fieldset>
      {tab === "activity" && <Recent location={location} />}
      {tab === "files" && !paused && <FilesView location={location} can={can} />}
      {tab === "here" && <Kept location={location} can={can} />}
    </article>
  );
}

/** Files that something did not work with, and why. */
function Unable({ title, files }: { title: string; files: Location["refused"] }) {
  if (files.length === 0) return null;
  return (
    <section className="notice">
      <b>{title}</b>
      <ul>
        {files.map(({ name, reason }) => (
          <li key={name}>
            {name}: {say(reason)}
          </li>
        ))}
      </ul>
    </section>
  );
}

function Removal({ location, onClose }: { location: Location; onClose: () => void }) {
  const [lost, setLost] = useState<string | null>(null);
  const go = async () => {
    const problem = await remove(location.id, lost !== null);
    if (problem?.code === "waiting") setLost(problem.message);
  };
  return (
    <section className="notice" role="alertdialog" aria-label={text.removal.title(location.name)}>
      <b>{text.removal.title(location.name)}</b>
      <p>{lost ? text.removal.lost(lost) : text.removal.body}</p>
      <div className="buttons">
        <button type="button" onClick={onClose}>
          {text.removal.no}
        </button>
        <button type="button" className="danger" onClick={() => void go()}>
          {lost ? text.removal.anyway : text.removal.yes}
        </button>
      </div>
    </section>
  );
}

function Decision({ id, conflict }: { id: string; conflict: Conflict }) {
  const choose = (choice: "both" | "mine" | "other") => () => void decide(id, conflict.id, choice);
  return (
    <div className="decision">
      <span>{conflict.other.replace(/^\//, "")}</span>
      <div className="buttons">
        <button type="button" onClick={choose("both")}>
          {text.conflicts.both}
        </button>
        <button type="button" onClick={choose("mine")}>
          {text.conflicts.mine}
        </button>
        <button type="button" onClick={choose("other")}>
          {text.conflicts.other}
        </button>
      </div>
    </div>
  );
}

function Recent({ location }: { location: Location }) {
  if (location.activity.length === 0) {
    return (
      <ul className="rows">
        <li>
          <History aria-hidden />
          <span className="names">
            <b>{text.noActivity}</b>
            <small>{text.noActivityHint}</small>
          </span>
        </li>
      </ul>
    );
  }
  return (
    <ul className="rows">
      {location.activity.map((activity, place) => {
        const Icon = icons[activity.kind];
        return (
          // biome-ignore lint/suspicious/noArrayIndexKey: two folders can have a file with the same name
          <li key={`${activity.name} ${place}`}>
            <Icon aria-hidden />
            <span className="names">
              <b>{activity.name}</b>
              <small>{happened(activity)}</small>
            </span>
            <TwoDots place={activity.place} />
          </li>
        );
      })}
    </ul>
  );
}

function Kept({ location, can }: { location: Location; can: Abilities }) {
  return (
    <ul className="rows">
      {can.limit && (
        <li>
          <HardDrive aria-hidden />
          <span className="names">
            <b>{text.used(location.space.used, location.space.limit)}</b>
            <small>{text.usedHint}</small>
          </span>
        </li>
      )}
      {location.everything && (
        <li>
          <Check aria-hidden />
          <span className="names">
            <b>{text.keptAll}</b>
            <small>{text.keptAllHint}</small>
          </span>
        </li>
      )}
      {location.kept.map(({ id, name }) => (
        <li key={id}>
          <Check aria-hidden />
          <span className="names">
            <b>{name}</b>
            <small>{text.kept}</small>
          </span>
        </li>
      ))}
      {location.kept.length === 0 && !location.everything && (
        <li>
          <Cloud aria-hidden />
          <span className="names">
            <b>{text.nothingKept}</b>
            <small>{text.nothingKeptHint}</small>
          </span>
        </li>
      )}
    </ul>
  );
}
