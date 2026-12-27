import { useState } from "react";
import { Button } from "@/components/ui/button";
import { Checkbox } from "@/components/ui/checkbox";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
} from "@/components/ui/select";
import type { JournalCadence } from "../../../contracts/plugins/platform/types";

export const reportPeriods = [
  ["hourly", "小时报"],
  ["daily", "日报"],
  ["weekly", "周报"],
  ["monthly", "月报"],
  ["manual", "自定义时段"],
] as const;

export type ReportPeriod = (typeof reportPeriods)[number][0];

export function reportPeriod(cadence: JournalCadence): ReportPeriod {
  return cadence === "manual" ||
    cadence === "daily" ||
    cadence === "weekly" ||
    cadence === "monthly"
    ? cadence
    : "hourly";
}

export function scheduleSummary(schedules: JournalCadence[]) {
  const labels = schedules.map((c) =>
    reportPeriod(c) === "hourly"
      ? `每 ${c[0]} 小时`
      : reportPeriods.find(([period]) => period === c)?.[1],
  );
  return labels.length ? labels.join(" · ") : "仅手动";
}

export const manualWindows = [
  ["1h", "最近 1 小时"],
  ["2h", "最近 2 小时"],
  ["4h", "最近 4 小时"],
  ["daily", "今天到现在"],
  ["weekly", "本周到现在"],
  ["monthly", "本月到现在"],
  ["previous-daily", "昨天"],
  ["previous-weekly", "上周"],
  ["previous-monthly", "上月"],
] as const;

export function JournalSchedules({
  active,
  allowed,
  disabled,
  onSave,
}: {
  active: JournalCadence[];
  allowed: JournalCadence[];
  disabled: boolean;
  onSave: (next: JournalCadence[]) => void;
}) {
  const [chosen, setChosen] = useState(active);
  const hours = allowed.filter(
    (c) => c !== "manual" && reportPeriod(c) === "hourly",
  );
  const recommended = allowed.filter(
    (c) => c !== "manual" && (reportPeriod(c) !== "hourly" || c === hours[0]),
  );
  const calendar = [
    ["daily", "日报", "每天 08:00 回顾昨天"],
    ["weekly", "周报", "周一 08:10 回顾上周"],
    ["monthly", "月报", "每月 1 日 08:20 回顾上月"],
  ] as const;
  const hour = chosen.find((c) => reportPeriod(c) === "hourly");
  const changed =
    active.length !== chosen.length || chosen.some((c) => !active.includes(c));
  return (
    <section aria-label="自动整理" className="space-y-3">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <h3 className="text-body font-medium">自动整理</h3>
        <Button
          size="sm"
          variant="ghost"
          disabled={disabled}
          onClick={() => setChosen(recommended)}
        >
          使用推荐组合
        </Button>
      </div>
      {hours.length > 0 && (
        <div className="flex flex-wrap items-center gap-2">
          <label className="flex items-center gap-2 text-label">
            <Checkbox
              disabled={disabled}
              checked={!!hour}
              onCheckedChange={(checked) =>
                setChosen(
                  checked
                    ? [hours[0], ...chosen]
                    : chosen.filter((c) => c !== hour),
                )
              }
            />
            小时报
          </label>
          <div className="w-36">
            <Select
              value={hour ?? hours[0]}
              onValueChange={(next) => {
                const selected = hours.find((c) => c === next);
                if (selected)
                  setChosen([selected, ...chosen.filter((c) => c !== hour)]);
              }}
            >
              <SelectTrigger
                disabled={disabled || !hour}
                aria-label="小时报间隔"
              />
              <SelectContent>
                {hours.map((c) => (
                  <SelectItem key={c} value={c}>
                    每 {c[0]} 小时
                  </SelectItem>
                ))}
              </SelectContent>
            </Select>
          </div>
          <span className="text-label text-fg-muted">整点后 3 分钟</span>
        </div>
      )}
      {calendar
        .filter(([c]) => allowed.includes(c))
        .map(([c, name, desc]) => (
          <label key={c} className="flex items-center gap-2 text-label">
            <Checkbox
              disabled={disabled}
              checked={chosen.includes(c)}
              aria-label={name}
              onCheckedChange={(checked) =>
                setChosen(
                  checked
                    ? [...chosen, c]
                    : chosen.filter((item) => item !== c),
                )
              }
            />
            {name}
            <span className="text-fg-muted">{desc}</span>
          </label>
        ))}
      <p className="text-label text-fg-muted">
        按本机时区整理，各周期独立调用所选模型，可能产生额外费用。无有效活动时跳过。全部关闭后仍可手动整理。
      </p>
      <div className="flex flex-wrap items-center gap-2">
        <Button
          size="sm"
          variant="secondary"
          disabled={disabled || !changed}
          onClick={() => onSave(allowed.filter((c) => chosen.includes(c)))}
        >
          保存周期
        </Button>
        <span className="text-label text-fg-muted">
          {changed ? "待保存" : "已设置"}　{scheduleSummary(chosen)}
        </span>
      </div>
    </section>
  );
}
