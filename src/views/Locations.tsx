import { Cloud, HardDrive } from "lucide-react";
import { toLocation } from "../lib/route";
import { showExamples } from "../lib/store";
import { providers, summary, text } from "../lib/text";
import type { Location, Overview } from "../lib/types";
import { TwoDots } from "../ui/TwoDots";

export function LocationIcon({ location }: { location: Location }) {
  return location.provider === "s3" ? <Cloud aria-hidden /> : <HardDrive aria-hidden />;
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
                <small>{narrow ? summary(location) : `${providers[location.provider]}, ${location.address}`}</small>
              </span>
              <TwoDots place={location.place} />
            </a>
          </li>
        ))}
      </ul>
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
