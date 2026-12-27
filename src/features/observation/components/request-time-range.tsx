import { TimeRangeFilter } from "@/shared/ui/time-range-filter";
import { timeBounds } from "@/shared/lib/time-range";
import type { InvocationRange } from "../invocation-log-data";

export type RequestPeriod = {
  range: InvocationRange;
  start?: string;
  end?: string;
};

export function RequestTimeRange({
  range,
  start,
  end,
  label = "请求时间范围",
  onChange,
}: {
  range: string;
  start?: string | null;
  end?: string | null;
  label?: string;
  onChange: (period: RequestPeriod) => void;
}) {
  const custom = start + "/" + end;
  return (
    <TimeRangeFilter
      label={label}
      value={range === "custom" ? (timeBounds(custom) ? custom : "") : range}
      presets={[
        ["all", "全部时间"],
        ["today", "今天"],
        ["7", "最近 7 天"],
        ["30", "最近 30 天"],
      ]}
      onChange={(next) => {
        const bounds = timeBounds(next);
        if (bounds) onChange({ range: "custom", ...bounds });
        else if (
          next === "all" ||
          next === "today" ||
          next === "7" ||
          next === "30"
        ) {
          onChange({ range: next, start: undefined, end: undefined });
        }
      }}
    />
  );
}
