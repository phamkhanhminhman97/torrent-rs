import { t, locale } from "./i18n.js";

const UNITS = ["B", "kB", "MB", "GB", "TB"];

const number = (value, digits = 0) =>
  new Intl.NumberFormat(locale(), { maximumFractionDigits: digits }).format(value);

export const count = (value) => number(value);

/// Decimal units, the way Finder shows sizes.
export function bytes(value) {
  let unit = 0;
  while (value >= 999.5 && unit < UNITS.length - 1) {
    value /= 1000;
    unit++;
  }
  return `${number(value, unit < 2 ? 0 : value < 100 ? 1 : 0)} ${UNITS[unit]}`;
}

export const speed = (value) => bytes(value) + "/s";

/// Rounds down, so 100% only ever means finished.
export const percent = (progress) => Math.floor(Math.min(1, progress) * 100 + 1e-9) + "%";

export function duration(seconds) {
  const minutes = Math.ceil(seconds / 60);
  if (minutes <= 1) return t.underMinute;
  if (minutes < 60) return t.minutes(minutes);
  const hours = Math.floor(minutes / 60);
  if (hours < 24) return t.hours(hours, minutes % 60);
  return t.days(Math.round(hours / 24));
}

export const date = (unix) =>
  new Intl.DateTimeFormat(locale(), { dateStyle: "medium", timeStyle: "short" }).format(unix * 1000);
