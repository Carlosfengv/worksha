import { Assessment, Verdict, type SaveQuality } from "./skill-assessment";
import { versionLabel } from "./skill-comparison";
import {
  Feedback,
  tokenCount,
  signalNames,
  type SaveFeedback,
} from "./skill-feedback";
import { useMemo } from "react";
import type { ColumnDef } from "@tanstack/react-table";
import { Button } from "@/components/ui/button";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import { sessionLink } from "@/features/sessions/display";
import { formatDateTime } from "@/shared/lib/date-time";
import { DataTable, useDataTable } from "@/shared/ui/data-table";
import type {
  SkillInvocation,
  SkillObservation,
  SkillResult,
  SkillRow,
  SkillSource,
} from "../../../../contracts/plugins/platform/types";

export const resultNames: Record<SkillResult, string> = {
  observed: "仅观测",
  returned: "已返回",
  error: "报错",
  unknown: "结果未知",
};
export const agentNames: Record<string, string> = {
  claude: "Claude Code",
  opencode: "OpenCode",
  codex: "Codex",
  hermes: "Hermes",
};
export function agentName(agent: string) {
  return agentNames[agent] ?? agent;
}

export function sourceState(source: SkillSource) {
  if (source.status === "disabled") return "已关闭";
  switch (source.status) {
    case "ready":
      return source.readable ? "已索引" : "未授权";
    case "partial":
      return source.readable ? "索引不完整，仅统计已读取的记录" : "暂不可用";
    case "missing":
      return source.agent === "hermes" ? "未找到会话库" : "未发现来源";
    case "denied":
      return "无读取权限";
    case "scanning":
      return "索引中";
    case "pending":
      return "等待索引";
    default:
      return "暂不可用";
  }
}

const displayName = (name?: string | null) => name ?? "名称未知";
function skillLabel(name?: string | null) {
  return (
    <span
      className="block max-w-60 truncate font-medium"
      title={displayName(name)}
    >
      {displayName(name)}
    </span>
  );
}

export function SkillMatrix({
  snapshot,
  agent,
  drill,
}: {
  snapshot: SkillObservation;
  agent: string;
  drill: (row: SkillRow, agent?: string) => void;
}) {
  const includeWrites = snapshot.totals.files != null;
  const insights = !!snapshot.totals.insights;
  const taskMode = !!snapshot.totals.insights?.tasks;
  const reviewed = snapshot.totals.insights?.tasks;
  const showVotes =
    !!reviewed && reviewed.satisfied + reviewed.dissatisfied > 0;
  const columns = useMemo<ColumnDef<SkillRow>[]>(
    () => [
      {
        id: "name",
        header: "Skill",
        cell: ({ row }) => skillLabel(row.original.name),
      },
      ...(taskMode
        ? ([
            {
              id: "sources",
              header: "Agent 与次数",
              cell: ({ row }) => (
                <div className="flex max-w-64 flex-wrap gap-1">
                  {Object.entries(row.original.agents).map(([id, count]) => (
                    <Button
                      key={id}
                      size="xs"
                      variant="tertiary"
                      aria-label={`查看 ${agentName(id)} 的 ${displayName(row.original.name)} ${id === "codex" ? "观测" : "调用"}，${count} 次`}
                      onClick={(event) => {
                        event.stopPropagation();
                        drill(row.original, id);
                      }}
                    >
                      {agentName(id)} · {count}{" "}
                      {id === "codex" ? "次观测" : "次调用"}
                    </Button>
                  ))}
                </div>
              ),
            },
            {
              id: "tasks",
              header: "关联任务",
              cell: ({ row }) => {
                const counts = row.original.totals.insights?.tasks;
                return counts?.total ? (
                  <span>
                    {counts.total} 个
                    {counts.shared > 0 && (
                      <span className="text-label text-fg-muted">
                        {" "}
                        · {counts.shared} 个共同参与
                      </span>
                    )}
                  </span>
                ) : (
                  "暂无成果"
                );
              },
            },
            {
              id: "analysis",
              header: "系统分析",
              cell: ({ row }) => {
                const t = row.original.totals;
                if (t.errors)
                  return (
                    <span className="text-fg-warning">
                      有 {t.errors} 次报错，建议复查
                    </span>
                  );
                if (t.unknown) return t.unknown + " 次结果未知";
                if (t.insights?.observed === t.attempts)
                  return "仅确认指令读取或注入";
                return t.returned + " 次工具已返回";
              },
            },
            ...(showVotes
              ? [
                  {
                    id: "reviews",
                    header: "关联任务评价",
                    accessorFn: (r: SkillRow) => {
                      const t = r.totals.insights?.tasks;
                      return t && t.satisfied + t.dissatisfied
                        ? "满意 " + t.satisfied + " · 不满意 " + t.dissatisfied
                        : "—";
                    },
                  },
                ]
              : []),
          ] satisfies ColumnDef<SkillRow>[])
        : ([
            ...snapshot.sources
              .filter((source) => agent === "all" || source.agent === agent)
              .map((source): ColumnDef<SkillRow> => ({
                id: source.agent,
                header:
                  source.agent === "codex"
                    ? "Codex 观测"
                    : source.agent === "hermes"
                      ? "Hermes 请求"
                      : agentName(source.agent),
                cell: ({ row }) => {
                  const count = row.original.agents[source.agent];
                  if (!count)
                    return source.readable && source.status === "ready"
                      ? "0"
                      : "—";
                  return (
                    <Button
                      variant="tertiary"
                      size="xs"
                      aria-label={`查看 ${agentName(source.agent)} 的 ${displayName(row.original.name)} ${source.agent === "codex" ? "观测" : "调用"}，${count} 次`}
                      onClick={(event) => {
                        event.stopPropagation();
                        drill(row.original, source.agent);
                      }}
                    >
                      {count}
                    </Button>
                  );
                },
              })),
            {
              id: "attempts",
              header: insights ? "合计" : "调用",
              accessorFn: (r) => r.totals.attempts,
            },
            ...(insights || includeWrites
              ? [
                  {
                    id: "delivery",
                    header:
                      insights && includeWrites
                        ? "回复 / 文件"
                        : insights
                          ? "回复"
                          : "关联文件",
                    accessorFn: (r: SkillRow) =>
                      [
                        ...(insights
                          ? [r.totals.insights?.replies ?? "—"]
                          : []),
                        ...(includeWrites ? [r.totals.files ?? "—"] : []),
                      ].join(" / "),
                  },
                ]
              : []),
          ] satisfies ColumnDef<SkillRow>[])),
      {
        id: "last",
        header: insights ? "最近观测" : "最近调用",
        accessorFn: (r) => formatDateTime(r.totals.lastAt),
      },
    ],
    [
      agent,
      drill,
      includeWrites,
      snapshot.sources,
      insights,
      taskMode,
      showVotes,
    ],
  );
  const { table } = useDataTable({
    data: snapshot.rows,
    columns,
    manualPagination: true,
    enableSorting: false,
  });
  return (
    <DataTable
      className="tabular-nums"
      table={table}
      showPagination={false}
      onRowActivate={(row) => drill(row.original)}
    />
  );
}

function ResultLabel({ result }: { result: SkillResult }) {
  return (
    <span
      className={
        result === "error"
          ? "text-fg-danger"
          : result === "unknown"
            ? "text-fg-muted"
            : "text-fg-default"
      }
    >
      {resultNames[result]}
    </span>
  );
}

export function SkillHistory({
  snapshot,
  open,
}: {
  snapshot: SkillObservation;
  open: (id: string) => void;
}) {
  const includeWrites = snapshot.totals.files != null;
  const insights = !!snapshot.totals.insights;
  const quality = !!snapshot.totals.quality;
  const columns = useMemo<ColumnDef<SkillInvocation>[]>(
    () => [
      {
        id: "at",
        header: insights ? "观测时间" : "调用时间",
        accessorFn: (r) => formatDateTime(r.occurredAt),
      },
      {
        id: "name",
        header: "Skill",
        cell: ({ row }) => skillLabel(row.original.name),
      },
      { id: "agent", header: "Agent", accessorFn: (r) => agentName(r.agent) },
      {
        id: "result",
        header: "返回状态",
        cell: ({ row }) => <ResultLabel result={row.original.result} />,
      },
      ...(insights
        ? [
            {
              id: "reply",
              header: "关联回复",
              accessorFn: (r: SkillInvocation) =>
                r.details?.reply
                  ? r.details.reply.shared
                    ? "共享"
                    : "有"
                  : "未确认",
            },
          ]
        : []),
      ...(includeWrites
        ? [
            {
              id: "files",
              header: "关联文件",
              accessorFn: (r: SkillInvocation) => r.fileCount ?? "—",
            },
          ]
        : []),
      {
        id: "session",
        header: "会话 / 项目",
        cell: ({ row }) => (
          <div className="max-w-60">
            <p className="truncate" title={row.original.sessionTitle}>
              {row.original.sessionTitle || "未命名会话"}
            </p>
            {row.original.project && (
              <p className="truncate text-label text-fg-muted">
                {row.original.project}
              </p>
            )}
          </div>
        ),
      },
      ...(quality
        ? [
            {
              id: "quality",
              header: "规则检查 / 版本",
              cell: ({ row }) => {
                const a = row.original.assessment;
                return a ? (
                  <div className="max-w-52 truncate" title={a.version?.label}>
                    <Verdict value={a.verdict} /> · {versionLabel(a.version)}
                    {a.sample && " · 基准"}
                  </div>
                ) : (
                  "—"
                );
              },
            } satisfies ColumnDef<SkillInvocation>,
          ]
        : []),
    ],
    [includeWrites, insights, quality],
  );
  const { table } = useDataTable({
    data: snapshot.calls,
    columns,
    manualPagination: true,
    enableSorting: false,
  });
  return (
    <DataTable
      className="tabular-nums"
      table={table}
      showPagination={false}
      onRowActivate={(row) => open(row.original.id)}
    />
  );
}

const operationNames: Record<string, string> = {
  write: "写入",
  edit: "编辑",
  delete: "删除",
  add: "新增",
};
export function SkillDetails({
  call,
  close,
  includeWrites,
  save,
  saveQuality,
  affectedReports,
  taskMode,
}: {
  call: SkillInvocation;
  close: () => void;
  includeWrites: boolean;
  save: SaveFeedback;
  saveQuality: SaveQuality;
  affectedReports?: number;
  taskMode?: boolean;
}) {
  const details = call.details;
  const reply = details?.reply;
  // The execution timeline omits messages and injected context. The conversation
  // view can expand every native anchor including the associated write receipt.
  const link = (anchor: string, title: string) => (
    <Button size="sm" variant="tertiary" asChild>
      <a
        href={`#${sessionLink(call.sessionId, { anchor, view: details ? undefined : "timeline" })}`}
        data-workspace-resource
        data-workspace-title={call.sessionTitle}
        onClick={close}
      >
        {title}
      </a>
    </Button>
  );
  return (
    <Dialog
      open
      onOpenChange={(open) => {
        if (!open) close();
      }}
    >
      <DialogContent className="max-h-[85vh] overflow-auto sm:max-w-2xl">
        <DialogHeader>
          <DialogTitle className="wrap-anywhere">
            {displayName(call.name)}
          </DialogTitle>
          <DialogDescription>
            {agentName(call.agent)} · {formatDateTime(call.occurredAt)} ·{" "}
            {resultNames[call.result]}
          </DialogDescription>
        </DialogHeader>
        <dl className="grid grid-cols-[auto_minmax(0,1fr)] gap-x-4 gap-y-2 text-body">
          <dt className="text-fg-muted">会话</dt>
          <dd className="wrap-anywhere">
            {call.sessionTitle || call.sessionId}{" "}
            {link(
              call.id,
              call.result === "observed" ? "定位观测" : "定位调用",
            )}
            {details?.readId && link(details.readId, "定位读取")}
          </dd>
          {details && (
            <>
              <dt className="text-fg-muted">观测依据</dt>
              <dd>
                {signalNames[details.signal]}
                {call.result === "observed" && " · 执行结果未知"}
                {details.profile && " · 配置 " + details.profile}
              </dd>
              <dt className="text-fg-muted">同回合参与</dt>
              <dd className="wrap-anywhere">
                {details.participants.join("、") || "未知"}
                {details.participantCount > details.participants.length &&
                  " 等 " + details.participantCount + " 个 Skill"}
              </dd>
            </>
          )}
        </dl>
        {details && (
          <div className="space-y-2 border-t border-border pt-3">
            <h3 className="text-body font-medium">同回合回复</h3>
            {reply ? (
              <>
                <div className="flex flex-wrap items-center gap-2 text-label text-fg-muted">
                  <span>{formatDateTime(reply.at)}</span>
                  {reply.shared && (
                    <span className="text-fg-warning">共享回复</span>
                  )}
                  {link(reply.id, "定位回复")}
                </div>
                {reply.references.map((reference, i) => (
                  <p key={i} className="font-mono text-label wrap-anywhere">
                    引用 · {reference}
                  </p>
                ))}
                {(!taskMode || reply.evaluation.feedback) && (
                  <Feedback
                    label="回复反馈"
                    target={reply.evaluation}
                    save={save}
                  />
                )}
              </>
            ) : (
              <p className="text-label text-fg-muted">没有可确认的后续回复。</p>
            )}
          </div>
        )}
        {includeWrites && (
          <div className="space-y-2 border-t border-border pt-3">
            <h3 className="text-body font-medium">
              同回合关联文件{call.fileCount != null && ` · ${call.fileCount}`}
            </h3>
            <p className="text-label text-fg-muted">
              {call.fileCount == null
                ? "缺少有效回执、可靠时间或回合信息，无法关联写入。"
                : call.fileCount === 0
                  ? "未观察到本次观测后、同一回合内的已确认写入。"
                  : taskMode
                    ? "仅含观测后同回合内已确认的写入。"
                    : "仅含观测后同回合内已确认的写入。共享文件的评价只计一次。"}
            </p>
            <ul className="divide-y divide-border">
              {call.fileEvents.map((file, index) => (
                <li key={`${file.writeId}:${index}`} className="space-y-1 py-2">
                  <p className="font-mono text-label wrap-anywhere">
                    {file.path}
                  </p>
                  <div className="flex flex-wrap items-center gap-2 text-label text-fg-muted">
                    <span>
                      {operationNames[file.operation] ?? file.operation} ·{" "}
                      {file.tool}
                    </span>
                    <span>{formatDateTime(file.occurredAt)}</span>
                    {file.shared && (
                      <span className="text-fg-warning">多次调用共享</span>
                    )}
                    {link(file.writeId, "定位写入")}
                  </div>
                  {file.evaluation &&
                    (!taskMode || file.evaluation.feedback) && (
                      <Feedback
                        label="文件反馈"
                        target={file.evaluation}
                        save={save}
                      />
                    )}
                </li>
              ))}
            </ul>
            {call.truncated && (
              <p className="text-label text-fg-muted">
                仅列出前 {call.fileEvents.length}{" "}
                条记录，完整记录可在原会话查看。
              </p>
            )}
          </div>
        )}
        {details &&
          (!taskMode ||
            details.contribution.feedback ||
            call.assessment?.checks.some(
              (check) => check.kind === "feedback",
            )) && (
            <div className="space-y-1 border-t border-border pt-3">
              <Feedback
                label="本次 Skill 贡献反馈"
                target={details.contribution}
                save={save}
              />
              <p className="text-label text-fg-muted">
                {taskMode
                  ? "单次贡献仅供已配置的采纳规则使用，任务评价独立保存。"
                  : "回复和文件评价只记录产物采纳情况。本次贡献需单独评价。"}
              </p>
            </div>
          )}
        {call.assessment && (
          <Assessment
            key={call.assessment.fingerprint}
            data={call.assessment}
            target={call.turnId ? details?.contribution.targetId : undefined}
            save={saveQuality}
            affectedReports={affectedReports}
          />
        )}
        <details className="space-y-2 border-t border-border pt-3">
          <summary className="cursor-pointer text-body font-medium">
            模型、Token 与调用信息
          </summary>
          <dl className="grid grid-cols-[auto_minmax(0,1fr)] gap-x-4 gap-y-2 text-body">
            {details && (
              <>
                <dt className="text-fg-muted">Token</dt>
                <dd className="tabular-nums">
                  触发响应 {tokenCount(details.responseTokens)} · 所在回合{" "}
                  {tokenCount(details.turnTokens)}
                  {details.turnResponses > 0 && (
                    <span className="text-label text-fg-muted">
                      （{details.measuredResponses}/{details.turnResponses}{" "}
                      个响应有用量）
                    </span>
                  )}
                </dd>
              </>
            )}
            <dt className="text-fg-muted">项目</dt>
            <dd className="wrap-anywhere">{call.project || "未知"}</dd>
            <dt className="text-fg-muted">模型</dt>
            <dd className="wrap-anywhere">{call.model || "未知"}</dd>
            <dt className="text-fg-muted">调用耗时</dt>
            <dd>
              {call.durationMs == null
                ? "未知"
                : `${call.durationMs.toLocaleString()} ms`}
            </dd>
            <dt className="text-fg-muted">回合</dt>
            <dd className="font-mono text-label wrap-anywhere">
              {call.turnId ?? "未知"}
            </dd>
            {call.responseId && (
              <>
                <dt className="text-fg-muted">响应</dt>
                <dd className="font-mono text-label wrap-anywhere">
                  {call.responseId}
                </dd>
              </>
            )}
          </dl>
        </details>
      </DialogContent>
    </Dialog>
  );
}
