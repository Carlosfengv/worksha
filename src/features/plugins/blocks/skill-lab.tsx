import { useMemo, useState } from "react";
import type { ColumnDef } from "@tanstack/react-table";
import { Button } from "@/components/ui/button";
import { Checkbox } from "@/components/ui/checkbox";
import {
  Combobox,
  ComboboxInput,
  ComboboxContent,
  ComboboxEmpty,
  ComboboxList,
  ComboboxItem,
} from "@/components/ui/combobox";
import {
  Table,
  TableHead,
  TableRow,
  TableCell,
  TableBody,
  TableHeader,
} from "@/components/ui/table";
import { DataTable, useDataTable } from "@/shared/ui/data-table";
import { formatDateTime } from "@/shared/lib/date-time";
import type {
  SkillLab,
  SkillSample,
  SkillVersion,
  SkillQualityAction,
} from "../../../../contracts/plugins/platform/types";
import {
  comparePoints,
  versionKey,
  versionLabel,
  summary,
} from "./skill-comparison";
import { Verdict, type SaveQuality } from "./skill-assessment";
import { ratings } from "./skill-feedback";
import { agentName } from "./skill-records";
import { RuleEditor } from "./skill-rules";
import { SkillReports } from "./skill-reports";

function Versions({ lab }: { lab: SkillLab }) {
  const count = (knownOnly: boolean) =>
    lab.cohorts.reduce(
      (n, c) =>
        n +
        (knownOnly && !c.version
          ? 0
          : c.counts.pass + c.counts.fail + c.counts.unknown),
      0,
    );
  return (
    <details className="space-y-2">
      <summary className="cursor-pointer text-body font-medium">
        版本概览 · 全部时间 · {count(true)}/{count(false)} 条有版本信息
      </summary>
      <p className="text-label text-fg-muted">
        记录版本、注入正文指纹与手动标注独立分组。指纹只代表指令正文。版本未知的记录无法对照，待判定不计入规则通过率。
      </p>
      <Table size="sm" aria-label="版本概览">
        <TableHeader>
          <TableRow>
            {["版本", "规则通过率 · 通过 / 已判定", "未通过", "基准样本"].map(
              (s) => (
                <TableHead key={s}>{s}</TableHead>
              ),
            )}
          </TableRow>
        </TableHeader>
        <TableBody>
          {lab.cohorts.map((c) => (
            <TableRow key={c.version ? versionKey(c.version) : "unknown"}>
              <TableCell title={c.version?.label}>
                {versionLabel(c.version)}
              </TableCell>
              <TableCell>{summary(c.counts)}</TableCell>
              <TableCell>{c.counts.fail}</TableCell>
              <TableCell>{c.selected}</TableCell>
            </TableRow>
          ))}
        </TableBody>
      </Table>
    </details>
  );
}

function VersionPicker({
  label,
  versions,
  value,
  change,
  optional = false,
}: {
  label: string;
  versions: Map<string, SkillVersion>;
  value: string;
  change: (v: string) => void;
  optional?: boolean;
}) {
  const display = (key: string) =>
    key ? versionLabel(versions.get(key)) : optional ? "单版检查" : "";
  return (
    <div className="w-60 space-y-1 text-label">
      {label}
      <Combobox<string>
        items={[...(optional ? [""] : []), ...versions.keys()]}
        value={value}
        itemToStringLabel={display}
        onValueChange={(v) => change(v ?? "")}
        limit={150}
      >
        <ComboboxInput
          aria-label={label}
          placeholder="选择版本"
          triggerAriaLabel={"搜索" + label}
        />
        <ComboboxContent>
          <ComboboxEmpty>没有匹配版本</ComboboxEmpty>
          <ComboboxList>
            {(key: string) => (
              <ComboboxItem key={key} value={key}>
                {display(key)}
              </ComboboxItem>
            )}
          </ComboboxList>
        </ComboboxContent>
      </Combobox>
    </div>
  );
}

type Run = (action: SkillQualityAction) => Promise<boolean>;
type Inspect = (id: string) => void;
function Runner({
  lab,
  run,
  inspect,
  busy,
}: {
  lab: SkillLab;
  run: Run;
  inspect: Inspect;
  busy: boolean;
}) {
  const versions = new Map(
    lab.samples.map((s) => [versionKey(s.version), s.version]),
  );
  const [left, setLeft] = useState(() =>
    versions.size === 1 ? versionKey(lab.samples[0].version) : "",
  );
  const [right, setRight] = useState("");
  const [selection, setSelection] = useState<Record<string, string>>({});
  const rows = useMemo(
    () =>
      lab.samples.filter(
        (s) => !left || [left, right].includes(versionKey(s.version)),
      ),
    [lab.samples, left, right],
  );
  const chosen = rows.filter((s) => selection[s.targetId]);
  const selected = (key: string) =>
    chosen.some((s) => versionKey(s.version) === key);
  const duplicate = new Set(chosen.map((s) => s.turnId)).size !== chosen.length;
  const stale =
    Object.keys(selection).length !== chosen.length ||
    chosen.some((s) => selection[s.targetId] !== s.point.fingerprint);
  const comparison = comparePoints(
    chosen.map((s) => ({
      ...s.point,
      candidate: versionKey(s.version) === right,
    })),
  );
  const eligible = comparison.matched.length;
  function selectionProblem() {
    if (stale) return "样本已变化，请重新勾选。";
    if (chosen.some((s) => !s.turnId)) return "缺少独立回合，请取消相应样本。";
    if (duplicate) return "同一回合只可选择一条记录。";
    if (lab.runs.length >= 12) return "已有 12 份报告，请先删除旧报告。";
    if (!left || !versions.has(left)) return "请先选择基线版本。";
    if (right === left) return "请选择两个不同版本。";
    if (!right) return selected(left) ? null : "请选择基线样本。";
    if (!selected(left) || !selected(right))
      return "两个版本各需至少一个样本。";
    if (eligible) return null;
    if (chosen.some((s) => !s.point.comparable))
      return "缺少已知模型或回合，无法配对。请补充样本或改用单版检查。";
    if (chosen.some((s) => s.point.verdict === "unknown"))
      return "两侧均需有明确判定。请补齐证据或改用单版检查。";
    return "没有匹配组。请核对任务、输入与环境、Agent、配置和模型。";
  }
  const warning = selectionProblem();
  const ready = !warning;
  const columns = useMemo<ColumnDef<SkillSample>[]>(
    () => [
      {
        id: "pick",
        header: "选择",
        cell: ({ row }) => {
          const s = row.original;
          return (
            <Checkbox
              aria-label={"选择 " + s.scenario + " " + versionLabel(s.version)}
              checked={!!selection[s.targetId]}
              disabled={
                !left ||
                busy ||
                (!selection[s.targetId] && Object.keys(selection).length >= 32)
              }
              onCheckedChange={(v) =>
                setSelection((previous) => {
                  const next = { ...previous };
                  if (v) next[s.targetId] = s.point.fingerprint;
                  else delete next[s.targetId];
                  return next;
                })
              }
            />
          );
        },
      },
      {
        id: "task",
        header: "测试任务 / 输入与环境",
        cell: ({ row }) => (
          <div className="max-w-56 whitespace-normal wrap-anywhere">
            {row.original.scenario}
            <p className="text-label text-fg-muted">
              {row.original.environment}
            </p>
          </div>
        ),
      },
      {
        id: "version",
        header: "版本",
        accessorFn: (s) => versionLabel(s.version),
      },
      {
        id: "source",
        header: "来源 / 模型",
        cell: ({ row }) => (
          <div>
            {agentName(row.original.agent)} {row.original.profile}
            <p className="text-label text-fg-muted">
              {row.original.model || "未知模型"}
            </p>
          </div>
        ),
      },
      {
        id: "feedback",
        header: "贡献反馈",
        accessorFn: (s) =>
          s.contribution ? ratings[s.contribution] : "未评价",
      },
      {
        id: "result",
        header: "规则检查",
        cell: ({ row }) => <Verdict value={row.original.point.verdict} />,
      },
      {
        id: "time",
        header: "观测时间",
        accessorFn: (s) => formatDateTime(s.occurredAt),
      },
      {
        id: "view",
        header: "证据",
        cell: ({ row }) => (
          <Button
            size="xs"
            variant="tertiary"
            onClick={() => inspect(row.original.targetId)}
          >
            查看调用
          </Button>
        ),
      },
    ],
    [selection, busy, inspect, left],
  );
  const { table } = useDataTable({
    data: rows,
    columns,
    enableSorting: false,
    autoResetPageIndex: false,
  });
  return (
    <div className="space-y-3">
      <div className="flex flex-wrap gap-3">
        <VersionPicker
          label="基线版本"
          versions={versions}
          value={left}
          change={(key) => {
            setLeft(key);
            setSelection({});
            table.setPageIndex(0);
          }}
        />
        <VersionPicker
          label="候选版本"
          versions={versions}
          value={right}
          change={(key) => {
            setRight(key);
            setSelection({});
            table.setPageIndex(0);
          }}
          optional
        />
      </div>
      <DataTable table={table} showPagination={rows.length > 10} />
      <div className="flex flex-wrap items-center gap-2 text-label text-fg-muted">
        <span role="status">
          已选 {chosen.length} / 32
          {right && (
            <>
              {" "}
              · 可比 {comparison.pairs.length} 组 · 纳入 {eligible} 条 · 排除{" "}
              {chosen.length - eligible} 条
            </>
          )}
        </span>
        {warning && (
          <span
            role="status"
            className={chosen.length || stale ? "text-fg-warning" : undefined}
          >
            {warning}
          </span>
        )}
        <Button
          className="ml-auto"
          variant="tertiary"
          size="sm"
          onClick={() => setSelection({})}
          disabled={busy}
        >
          清空选择
        </Button>
        <Button
          size="sm"
          disabled={!ready || busy}
          onClick={async () => {
            const baseline = versions.get(left);
            if (
              baseline &&
              ready &&
              (await run({
                kind: "run",
                baseline,
                candidate: versions.get(right) ?? null,
                targets: selection,
              }))
            )
              setSelection({});
          }}
        >
          {right ? "生成对照报告" : "生成单版报告"}
        </Button>
      </div>
    </div>
  );
}

export function SkillLabView({
  lab,
  includeWrites,
  save,
  inspect,
}: {
  lab: SkillLab;
  includeWrites: boolean;
  save: SaveQuality;
  inspect: Inspect;
}) {
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState(false);
  const [reportId, setReportId] = useState("");
  const run: Run = async (action) => {
    setError(false);
    setBusy(true);
    try {
      await save(action);
      if (action.kind === "run" || action.kind === "delete-run")
        setReportId("");
      return true;
    } catch {
      setError(true);
      return false;
    } finally {
      setBusy(false);
    }
  };
  return (
    <div className="space-y-5">
      <RuleEditor
        key={JSON.stringify(lab.rules)}
        rules={lab.rules}
        includeWrites={includeWrites}
        save={(rules) => run({ kind: "set-rules", rules })}
        busy={busy}
      />
      <Versions lab={lab} />
      <section className="space-y-2 border-t border-border pt-4">
        <h3 className="text-body font-medium">
          历史样本对照 · {lab.samples.length} 个样本
        </h3>
        <p className="text-label text-fg-muted">
          用当前规则复查历史记录，不重新运行 Skill
          或调用模型。对照只纳入任务、输入与环境、Agent、配置及已知模型相同且两侧都有判定的组。
        </p>
        {lab.samples.length ? (
          <Runner lab={lab} busy={busy} run={run} inspect={inspect} />
        ) : (
          <p className="rounded-lg bg-surface-subtle p-4 text-body">
            从调用明细打开一条记录，选择「加入基准」并标注任务、输入与环境。
          </p>
        )}
      </section>
      {error && (
        <p role="alert" className="text-body text-fg-danger">
          操作未确认，请检查输入、授权和存储上限，刷新后重试。
        </p>
      )}
      {busy && (
        <p role="status" className="text-label text-fg-muted">
          正在核对评测记录…
        </p>
      )}
      {lab.runs.length > 0 && (
        <SkillReports
          lab={lab}
          selected={reportId}
          select={setReportId}
          busy={busy}
          remove={(id) => run({ kind: "delete-run", id })}
          inspect={inspect}
        />
      )}
    </div>
  );
}
