import { places } from "../lib/text";
import type { Place } from "../lib/types";

/** The sign of Mountli. The left dot is this device, the right one is the server. Filled means the file is there. */
export function TwoDots({ place, big = false }: { place: Place; big?: boolean }) {
  const here = place !== "server";
  const there = place === "both" || place === "server" || place === "conflict";
  const cut = place === "conflict" || place === "unreachable";
  return (
    <svg className={`dots ${place}${big ? " big" : ""}`} viewBox="0 0 33 12" role="img" aria-label={places[place]}>
      <circle className={here ? "full" : ""} cx="6" cy="6" r="4.5" />
      {cut ? <path d="M11 6h3.5M18.5 6H22" /> : <path className={place === "sending" ? "moving" : ""} d="M11 6h11" />}
      <circle className={there ? "full" : ""} cx="27" cy="6" r="4.5" />
    </svg>
  );
}
