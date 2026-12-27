import { datePresets, TimeRangeFilter } from "@/shared/ui/time-range-filter";

export function SessionDateFilter({
  value,
  onChange,
}: {
  value: string;
  onChange: (value: string) => void;
}) {
  return (
    <TimeRangeFilter
      label="会话开始日期"
      presets={datePresets}
      value={value}
      onChange={onChange}
    />
  );
}
