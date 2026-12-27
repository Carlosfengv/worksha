import { useRef, useState } from "react";
import { addDays, format, startOfMonth, startOfWeek } from "date-fns";
import { zhCN } from "date-fns/locale/zh-CN";
import { Button } from "@/components/ui/button";
import { Calendar } from "@/components/ui/calendar";
import { Field, FieldLabel } from "@/components/ui/field";
import { Input } from "@/components/ui/input";
import {
  Popover,
  PopoverContent,
  PopoverTitle,
  PopoverTrigger,
} from "@/components/ui/popover";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
} from "@/components/ui/select";
import { useIcon } from "@/lib/icon-context";
import {
  timeBounds,
  timeRangeLabel,
  type TimeBounds,
} from "@/shared/lib/time-range";

export const datePresets = [
  ["all", "全部日期"],
  ["1", "今天"],
  ["7", "近 7 天"],
  ["30", "近 30 天"],
] as const;
export const usagePresets = [
  ["all", "全部调用日期"],
  ["1", "最近 24 小时"],
  ["7", "最近 7 天"],
  ["30", "最近 30 天"],
] as const;
export const pluginPresets = [
  ["1", "今天"],
  ["7", "近 7 天"],
  ["30", "近 30 天"],
  ["0", "全部时间"],
] as const;

// Calendar dates are civil days. Only the inputs cross the UTC+8 boundary.
function localInput(ms: number) {
  return new Date(ms + 8 * 3_600_000).toISOString().slice(0, 16);
}
function day(value: string) {
  return new Date(value.slice(0, 10) + "T12:00");
}
function wholeDays(first: Date, last: Date, latest?: string) {
  const end = format(addDays(last, 1), "yyyy-MM-dd") + "T00:00";
  return {
    start: format(first, "yyyy-MM-dd") + "T00:00",
    end: latest && end > latest ? latest : end,
  };
}

// Drilling into a chart can supply seconds or fractions of a second.
// Preserve their precision unless the field is edited.
function inputTime(value: string, original?: string) {
  if (original && value === localInput(Date.parse(original)))
    return Date.parse(original);
  return Date.parse(value + "+08:00");
}

function RangeEditor({
  bounds,
  pastOnly,
  onApply,
  onCancel,
}: {
  bounds?: TimeBounds;
  pastOnly?: boolean;
  onApply: (value: string) => void;
  onCancel: () => void;
}) {
  const [now] = useState(() => localInput(Date.now()));
  const today = day(now);
  const latest = pastOnly ? now : undefined;
  const [draft, setDraft] = useState(() =>
    bounds
      ? {
          start: localInput(Date.parse(bounds.start)),
          end: localInput(Date.parse(bounds.end)),
        }
      : wholeDays(today, today, latest),
  );
  const [anchor, setAnchor] = useState<Date>();
  const startMs = inputTime(draft.start, bounds?.start);
  const endMs = inputTime(draft.end, bounds?.end);
  const from = Number.isFinite(startMs) ? day(draft.start) : undefined;
  const to = Number.isFinite(endMs) ? day(localInput(endMs - 1)) : undefined;
  const [month, setMonth] = useState(from ?? today);
  const error =
    !draft.start || !draft.end
      ? "请填写开始和结束时间"
      : !(endMs > startMs)
        ? "结束时间须晚于开始时间"
        : latest && draft.end > latest
          ? "只能整理当前时间之前的活动"
          : null;
  const shortcuts = [
    ["今天", today, today],
    ["昨天", addDays(today, -1), addDays(today, -1)],
    ["本周", startOfWeek(today, { weekStartsOn: 1 }), today],
    ["本月", startOfMonth(today), today],
  ] as const;
  return (
    <div className="max-h-(--available-height) overflow-auto">
      <div className="flex items-center justify-between gap-3 border-b border-border-subtle px-4 py-3">
        <PopoverTitle>自定义时间范围</PopoverTitle>
        <span className="text-label text-fg-muted">北京时间 · UTC+8</span>
      </div>
      <div className="grid grid-cols-2 items-center divide-x divide-border-subtle">
        <Calendar
          className="w-full"
          mode="range"
          locale={zhCN}
          today={today}
          disabled={pastOnly ? { after: today } : undefined}
          month={month}
          onMonthChange={setMonth}
          selected={from && !error ? { from, to } : undefined}
          onSelect={(_, date) => {
            const clicked = day(format(date, "yyyy-MM-dd"));
            const first = anchor ?? clicked;
            setDraft(
              clicked < first
                ? wholeDays(clicked, first, latest)
                : wholeDays(first, clicked, latest),
            );
            setAnchor(anchor ? undefined : clicked);
          }}
        />
        <div className="flex min-w-0 flex-col gap-4 self-stretch justify-center p-4">
          <div className="flex items-center justify-between gap-1">
            {shortcuts.map(([label, first, last]) => (
              <Button
                key={label}
                size="sm"
                variant="tertiary"
                onClick={() => {
                  setDraft(wholeDays(first, last, latest));
                  setMonth(first);
                  setAnchor(undefined);
                }}
              >
                {label}
              </Button>
            ))}
          </div>
          {(["start", "end"] as const).map((key) => (
            <Field key={key}>
              <FieldLabel className="text-label">
                {key === "start" ? "开始时间" : "结束时间"}
              </FieldLabel>
              <Input
                type="datetime-local"
                value={draft[key]}
                max={latest}
                aria-invalid={key === "end" && !!error}
                onChange={({ target }) => {
                  setDraft({ ...draft, [key]: target.value });
                  setAnchor(undefined);
                  if (Number.isFinite(inputTime(target.value)))
                    setMonth(day(target.value));
                }}
              />
            </Field>
          ))}
          {error ? (
            <p role="alert" className="text-label text-fg-danger">
              {error}
            </p>
          ) : (
            <p className="text-label text-fg-muted">
              {pastOnly
                ? "今天可选到当前时间，不含结束时刻。"
                : "选择日期可查整天，统计不含结束时刻。"}
            </p>
          )}
        </div>
      </div>
      <div className="flex justify-end gap-2 border-t border-border-subtle px-4 py-3">
        <Button variant="tertiary" size="sm" onClick={onCancel}>
          取消
        </Button>
        <Button
          size="sm"
          disabled={!!error}
          onClick={() => {
            if (!error)
              onApply(
                new Date(startMs).toISOString() +
                  "/" +
                  new Date(endMs).toISOString(),
              );
          }}
        >
          应用
        </Button>
      </div>
    </div>
  );
}

type Props = {
  value: string;
  onChange: (value: string) => void;
  label: string;
  id?: string;
  disabled?: boolean;
  pastOnly?: boolean;
  size?: "sm" | "md";
  presets?: readonly (readonly [string, string])[];
};

export function TimeRangeFilter({
  value,
  onChange,
  label,
  id,
  disabled,
  pastOnly,
  presets,
  size = "sm",
}: Props) {
  const CalendarIcon = useIcon("calendar");
  const trigger = useRef<HTMLButtonElement>(null);
  const [editing, setEditing] = useState(false);
  const [selecting, setSelecting] = useState(false);
  const bounds = timeBounds(value);
  const summary = bounds && timeRangeLabel(bounds);
  return (
    <Popover open={editing} onOpenChange={setEditing}>
      {presets ? (
        <Select
          size={size}
          disabled={disabled}
          value={bounds ? "custom" : value}
          open={selecting}
          onOpenChange={setSelecting}
          onValueChange={(next) => {
            if (next === "custom") {
              setSelecting(false);
              setEditing(true);
            } else if (next) onChange(next);
          }}
        >
          <SelectTrigger
            ref={trigger}
            id={id}
            placeholder="选择时间范围"
            aria-label={label}
            icon={CalendarIcon}
            title={summary}
            className="min-w-0"
            wrapperClassName="min-w-0 max-w-64"
          />
          <SelectContent>
            {presets.map(([id, text]) => (
              <SelectItem key={id} value={id}>
                {text}
              </SelectItem>
            ))}
            <SelectItem value="custom" label={summary}>
              {bounds ? "编辑时间范围…" : "自定义时间…"}
            </SelectItem>
          </SelectContent>
        </Select>
      ) : (
        <PopoverTrigger
          render={
            <Button
              size={size}
              variant={bounds ? "secondary" : "tertiary"}
              active={!!bounds}
              disabled={disabled}
              id={id}
              leadingIcon={CalendarIcon}
              aria-label={label}
              title={summary}
            />
          }
        >
          {summary ?? "自定义"}
        </PopoverTrigger>
      )}
      <PopoverContent
        anchor={presets ? trigger : undefined}
        finalFocus={presets ? trigger : undefined}
        className="w-136 max-w-[92vw] p-0"
        sideOffset={6}
      >
        <RangeEditor
          bounds={bounds}
          pastOnly={pastOnly}
          onCancel={() => setEditing(false)}
          onApply={(next) => {
            setEditing(false);
            onChange(next);
          }}
        />
      </PopoverContent>
    </Popover>
  );
}
