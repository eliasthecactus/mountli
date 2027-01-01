const UNITS = ["bytes", "kB", "MB", "GB", "TB", "PB"];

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
  return `${value.toFixed(digits).replace(/\.0$/, "")} ${UNITS[unit]}`;
}

const relative = new Intl.RelativeTimeFormat("en", { numeric: "auto" });

const exact = new Intl.DateTimeFormat("en-GB", { dateStyle: "medium", timeStyle: "short" });

/** "1 Jan 2027, 13:30", from seconds since 1970. */
export const moment = (at: number) => exact.format(at * 1000);

/** "3 minutes ago". Both times are in seconds since 1970. */
export function ago(at: number, now = Date.now() / 1000): string {
  const seconds = Math.max(0, now - at);
  if (seconds < 60) return "just now";
  if (seconds < 3600) return relative.format(-Math.floor(seconds / 60), "minute");
  if (seconds < 86_400) return relative.format(-Math.floor(seconds / 3600), "hour");
  return relative.format(-Math.floor(seconds / 86_400), "day");
}
