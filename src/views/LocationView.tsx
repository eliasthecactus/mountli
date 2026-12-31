import { ArrowLeft, Check, Cloud, File, Folder, HardDrive, Image } from "lucide-react";
import { useState } from "react";
import { toLocations } from "../lib/route";
import { detail, happened, providers, summary, text } from "../lib/text";
import type { Kind, Location } from "../lib/types";
import { TwoDots } from "../ui/TwoDots";

const icons: Record<Kind, typeof File> = { file: File, folder: Folder, image: Image };
const tabs = ["activity", "onThisDevice"] as const;

export function LocationView({ location, narrow }: { location: Location; narrow: boolean }) {
  const [tab, setTab] = useState<(typeof tabs)[number]>("activity");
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
          {providers[location.provider]}, {location.address}
          {location.readOnly && `, ${text.readOnly.toLowerCase()}`}
        </p>
      </header>
      <div className="summary">
        <TwoDots place={location.place} big />
        <div>
          <b>{summary(location)}</b>
          <p>{detail(location)}</p>
        </div>
      </div>
      <fieldset className="tabs" aria-label={location.name}>
        {tabs.map((name) => (
          <button key={name} type="button" aria-pressed={name === tab} onClick={() => setTab(name)}>
            {text[name]}
          </button>
        ))}
      </fieldset>
      {tab === "activity" ? <Recent location={location} /> : <Kept location={location} />}
    </article>
  );
}

function Recent({ location }: { location: Location }) {
  return (
    <ul className="rows">
      {location.activity.map((activity) => {
        const Icon = icons[activity.kind];
        return (
          <li key={activity.name}>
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

function Kept({ location }: { location: Location }) {
  return (
    <ul className="rows">
      <li>
        <HardDrive aria-hidden />
        <span className="names">
          <b>{text.used(location.space.used, location.space.limit)}</b>
          <small>{text.usedHint}</small>
        </span>
      </li>
      {location.kept.map((name) => (
        <li key={name}>
          <Check aria-hidden />
          <span className="names">
            <b>{name}</b>
            <small>{text.kept}</small>
          </span>
        </li>
      ))}
      {location.kept.length === 0 && (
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
