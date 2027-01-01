import { Plus } from "lucide-react";
import { forEditing, kindOf } from "../lib/providers";
import { toAdd, toLocation } from "../lib/route";
import { showExamples } from "../lib/store";
import { placeOf, summary, text } from "../lib/text";
import type { Location, Overview } from "../lib/types";
import { TwoDots } from "../ui/TwoDots";
import { groupIcons } from "./AddView";

export function LocationIcon({ location }: { location: Location }) {
  const Icon = groupIcons[forEditing(location.provider)?.group ?? "clouds"];
  return <Icon aria-hidden />;
}

/** The column on the left of a computer, and the first screen of a phone. */
type Props = { overview: Overview; shown: string | null; narrow: boolean };

export function Locations({ overview, shown, narrow }: Props) {
  const Heading = narrow ? "h1" : "h2";
  return (
    <section className="locations" aria-labelledby="locations">
      <Heading id="locations">{text.locations}</Heading>
      <ul>
        {overview.locations.map((location) => (
          <li key={location.id}>
            <a
              className="location"
              href={toLocation(location.id)}
              aria-current={location.id === shown ? "page" : undefined}
            >
              <LocationIcon location={location} />
              <span className="names">
                <b>{location.name}</b>
                <small>
                  {narrow ? summary(location) : `${kindOf(location.provider, location.options)}, ${location.address}`}
                </small>
              </span>
              <TwoDots place={placeOf(location)} />
            </a>
          </li>
        ))}
      </ul>
      {overview.can.manage && (
        <a className="location add" href={toAdd}>
          <Plus aria-hidden /> {text.add.title}
        </a>
      )}
      {overview.examples && (
        <p className="note">
          {text.examples.note}{" "}
          <button type="button" className="link" onClick={() => void showExamples(false)}>
            {text.examples.hide}
          </button>
        </p>
      )}
    </section>
  );
}
