import { language } from "./language";

const UNITS = {
  en: ["bytes", "kB", "MB", "GB", "TB", "PB"],
  de: ["Bytes", "kB", "MB", "GB", "TB", "PB"],
  fr: ["octets", "ko", "Mo", "Go", "To", "Po"],
  it: ["byte", "kB", "MB", "GB", "TB", "PB"],
}[language];
/** All of them as in Switzerland, apart from English. */
const LOCALE = { en: "en-GB", de: "de-CH", fr: "fr-CH", it: "it-CH" }[language];
const NOW = { en: "just now", de: "gerade eben", fr: "à l'instant", it: "proprio ora" }[language];

/** Decimal units, as the file managers of Mac and Linux and every provider count. */
export function bytes(count: number): string {
  let unit = 0;
  let value = count;
  // 999.5 would be rounded to 1000, so the next unit starts a little earlier.
  while (value >= 999.5 && unit < UNITS.length - 1) {
    value /= 1000;
    unit++;
  }
  const digits = unit === 0 || value >= 99.95 ? 0 : 1;
  const number = new Intl.NumberFormat(LOCALE, { maximumFractionDigits: digits, useGrouping: false });
  return `${number.format(value)} ${UNITS[unit]}`;
}

const relative = new Intl.RelativeTimeFormat(LOCALE, { numeric: "auto" });

const exact = new Intl.DateTimeFormat(LOCALE, { dateStyle: "medium", timeStyle: "short" });
const day = new Intl.DateTimeFormat(LOCALE, { day: "2-digit", month: "2-digit", year: "numeric" });
const clock = new Intl.DateTimeFormat(LOCALE, { hour: "2-digit", minute: "2-digit" });

/** "1 Jan 2027, 13:30", from seconds since 1970. In Switzerland, that is "01.01.2027, 13.30 Uhr". */
export const moment = (at: number) =>
  language === "de"
    ? `${day.format(at * 1000)}, ${clock.format(at * 1000).replace(":", ".")} Uhr`
    : exact.format(at * 1000);

/** "3 minutes ago". Both times are in seconds since 1970. */
export function ago(at: number, now = Date.now() / 1000): string {
  const seconds = Math.max(0, now - at);
  if (seconds < 60) return NOW;
  if (seconds < 3600) return relative.format(-Math.floor(seconds / 60), "minute");
  if (seconds < 86_400) return relative.format(-Math.floor(seconds / 3600), "hour");
  return relative.format(-Math.floor(seconds / 86_400), "day");
}
