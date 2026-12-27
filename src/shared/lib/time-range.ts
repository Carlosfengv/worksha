import { parseReportedDate } from "./reported-date";
import { formatCalendarDate, formatDateTime } from "./date-time";

export type TimeBounds = { start: string; end: string };

// Keep both endpoints together when a fixed interval travels through a select,
// URL, query key or desktop command. Presets remain relative until queried.
export function timeBounds(value?: string | null): TimeBounds | undefined {
  if (!value?.includes("/")) return;
  const [start, end, extra] = value.split("/");
  if (
    extra !== undefined ||
    start.length <= 10 ||
    !end ||
    end.length <= 10 ||
    !parseReportedDate(start) ||
    !parseReportedDate(end) ||
    !(Date.parse(start) < Date.parse(end))
  )
    return;
  return { start, end };
}

export function periodFields(value: string) {
  if (timeBounds(value)) return { window: value, days: undefined };
  return {
    window: undefined,
    days: value === "all" ? undefined : Number(value),
  };
}

export function timeRangeLabel({ start, end }: TimeBounds) {
  const from = formatDateTime(start, "full");
  const to = formatDateTime(end, "full");
  if (
    from.endsWith("00:00:00") &&
    to.endsWith("00:00:00") &&
    Date.parse(start) % 1000 === 0 &&
    Date.parse(end) % 1000 === 0
  ) {
    const first = formatCalendarDate(start);
    const last = formatCalendarDate(Date.parse(end) - 1);
    const offset = first.slice(0, 4) === last.slice(0, 4) ? 5 : 0;
    return first === last
      ? first + " 全天"
      : first.slice(offset) + " – " + last.slice(offset);
  }
  const sameDate = from.slice(0, 10) === to.slice(0, 10);
  const sameYear = from.slice(0, 4) === to.slice(0, 4);
  const short = (time: string) => time.slice(sameYear ? 5 : 0, -3);
  return short(from) + " – " + (sameDate ? to.slice(11, -3) : short(to));
}
