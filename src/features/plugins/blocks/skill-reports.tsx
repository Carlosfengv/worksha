import { useMemo, useState } from "react";
import type { ColumnDef } from "@tanstack/react-table";
import { Button } from "@/components/ui/button";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
} from "@/components/ui/select";
import { DataTable, useDataTable } from "@/shared/ui/data-table";
import { formatDateTime } from "@/shared/lib/date-time";
import type {
  SkillBenchmark,
  SkillLab,
  SkillPoint,
} from "../../../../contracts/plugins/platform/types";
import {
  comparePoints,
  count,
  checkNames,
  summary,
  versionLabel,
  remedies,
} from "./skill-comparison";
import { Verdict } from "./skill-assessment";
import { ruleText } from "./skill-rules";
import { tokenCount } from "./skill-feedback";

function delta(value: number | null) {
  return value === null
    ? "—"
    : (value > 0 ? "+" : "") +
        value.toLocaleString(undefined, { maximumFractionDigits: 2 });
}
function Results({
  lab,
  report,
  inspect,
}: {
  lab: SkillLab;
  report: SkillBenchmark;
  inspect: (id: string) => void;
}) {
  const { points, baseline, candidate } = report;
  const comparison = useMemo(() => comparePoints(points), [points]);
  const columns = useMemo<ColumnDef<SkillPoint>[]>(() => {
    const samples = new Map(lab.samples.map((s) => [s.targetId, s]));
    return [
      {
        id: "case",
        header: "样本",
        cell: ({ row }) => {
          const p = row.original;
          const current = samples.get(p.targetId);
          const group =
            !p.comparable || p.verdict === "unknown"
              ? -1
              : comparison.pairs.findIndex((pair) => pair.group === p.group);
          return (
            <div className="max-w-60 whitespace-normal wrap-anywhere">
              {current?.point.fingerprint === p.fingerprint
                ? current.scenario + " · " + current.environment
                : "证据已变化 · " + p.targetId.slice(-8)}
              {candidate && (
                <p className="text-label text-fg-muted">
                  {group < 0
                    ? "未纳入对照"
                    : "第 " +
                      (group + 1) +
                      " 组 · 通过率 " +
                      delta(comparison.pairs[group].delta) +
                      " 个百分点"}
                </p>
              )}
            </div>
          );
        },
      },
      {
        id: "version",
        header: "版本",
        accessorFn: (p) => versionLabel(p.candidate ? candidate : baseline),
      },
      {
        id: "verdict",
        header: "判定",
        cell: ({ row }) => <Verdict value={row.original.verdict} />,
      },
      {
        id: "issues",
        header: "未通过或待判定项",
        cell: ({ row }) => {
          const p = row.original;
          return (
            <div className="max-w-60 whitespace-normal">
              {p.issues.map((key) => checkNames[key]).join("、") || "—"}
              {p.verdict === "fail" &&
                p.issues.map((key) => (
                  <p className="text-label text-fg-muted" key={key}>
                    {remedies[key]}
                  </p>
                ))}
            </div>
          );
        },
      },
      {
        id: "tokens",
        header: "回合 Token",
        accessorFn: (p) => tokenCount(p.tokens),
      },
      {
        id: "duration",
        header: "耗时（ms）",
        accessorFn: (p) => p.durationMs ?? "—",
      },
      {
        id: "open",
        header: "当前证据",
        cell: ({ row }) => (
          <Button
            variant="tertiary"
            size="xs"
            onClick={() => inspect(row.original.targetId)}
          >
            复查样本
          </Button>
        ),
      },
    ];
  }, [baseline, candidate, comparison, inspect, lab.samples]);
  const { table } = useDataTable({
    data: points,
    columns,
    manualPagination: true,
    enableSorting: false,
  });
  return (
    <div className="space-y-3 text-body">
      {report.stale && (
        <p role="status" className="text-fg-warning">
          已过期 ·
          规则、判定口径、标注或证据已变化。保留原始判定，重新选样可按当前口径检查。
        </p>
      )}
      <p className="text-label text-fg-muted wrap-anywhere">
        运行时规则 · {ruleText(report.rules, report.stale)}
      </p>
      {!candidate && (
        <p>
          单版 {versionLabel(baseline)} · 规则通过率 {summary(count(points))}
        </p>
      )}
      {candidate && (
        <>
          {comparison.pairs.length ? (
            <div className="space-y-1 rounded-lg bg-surface-subtle p-3 tabular-nums">
              <p className="font-medium">
                配对通过率变化 {delta(comparison.pass.value)} 个百分点 ·{" "}
                {comparison.pass.n === 1
                  ? "仅 1 组历史样本"
                  : comparison.pass.n + " 组历史样本"}
              </p>
              <p>
                可比样本 {comparison.matched.length}/{points.length} 条 · 基线{" "}
                {versionLabel(baseline)} 对照候选 {versionLabel(candidate)}
              </p>
              {[false, true].map((side) => {
                const rows = comparison.matched.filter(
                  (p) => p.candidate === side,
                );
                const counts = count(rows);
                return (
                  <p key={String(side)}>
                    {side ? "候选" : "基线"} · 规则通过 {counts.pass}/
                    {rows.length} 条
                  </p>
                );
              })}
              <p>
                改善 {comparison.improved} · 退化 {comparison.regressed} ·
                重复结果不一致 {comparison.variable}
              </p>
              <p>
                平均回合 Token 变化 {delta(comparison.tokens.value)}（
                {comparison.tokens.n} 组） · 平均耗时变化{" "}
                {delta(comparison.duration.value)} ms（{comparison.duration.n}{" "}
                组）
              </p>
              <p className="text-label text-fg-muted">
                候选减基线。仅比较同组的明确判定，组内取平均，各组等权。用量和耗时只比较双方有完整读数的样本。历史差异不能证明因果。
              </p>
            </div>
          ) : (
            <p className="text-fg-warning">
              没有可比组。请核对任务、输入与环境、Agent、配置、模型及双方判定。
            </p>
          )}
        </>
      )}
      <DataTable table={table} showPagination={false} />
    </div>
  );
}
export function SkillReports({
  lab,
  selected,
  select,
  busy,
  remove,
  inspect,
}: {
  lab: SkillLab;
  selected: string;
  select: (id: string) => void;
  busy: boolean;
  remove: (id: string) => Promise<boolean>;
  inspect: (id: string) => void;
}) {
  const [confirm, setConfirm] = useState("");
  const report = lab.runs.find((r) => r.id === selected) ?? lab.runs[0];
  return (
    <section
      aria-label="基准报告"
      className="space-y-3 border-t border-border pt-4"
    >
      <div className="flex flex-wrap items-center gap-2">
        <h3 className="text-body font-medium">基准报告 · {lab.runs.length}</h3>
        <Select
          value={report.id}
          size="sm"
          onValueChange={(v) => {
            if (v) {
              select(v);
              setConfirm("");
            }
          }}
        >
          <SelectTrigger aria-label="历史报告" contentSized />
          <SelectContent>
            {lab.runs.map((r) => (
              <SelectItem key={r.id} value={r.id}>
                {formatDateTime(r.createdAt, "full")} · {r.points.length} 条
                {r.stale ? " · 已过期" : ""}
              </SelectItem>
            ))}
          </SelectContent>
        </Select>
        <div className="ml-auto flex gap-1">
          {confirm === report.id ? (
            <>
              <Button
                size="xs"
                disabled={busy}
                variant="secondary"
                onClick={() => setConfirm("")}
              >
                取消
              </Button>
              <Button
                size="xs"
                disabled={busy}
                onClick={() => void remove(report.id)}
              >
                确认删除报告
              </Button>
            </>
          ) : (
            <Button
              size="xs"
              variant="ghost"
              disabled={busy}
              onClick={() => setConfirm(report.id)}
            >
              删除报告
            </Button>
          )}
        </div>
      </div>
      <Results lab={lab} report={report} inspect={inspect} />
    </section>
  );
}
