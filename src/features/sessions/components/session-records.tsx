import { useMemo } from "react";
import type { ColumnDef } from "@tanstack/react-table";
import { Badge } from "@/components/ui/badge";
import { DataTable, useDataTable } from "@/shared/ui/data-table";
import {
  InfoItem,
  InfoItemContent,
  InfoItemDescription,
  InfoItemLeading,
  InfoItemTitle,
  InfoItemTrailing,
} from "@/components/ui/info-item";
import { useAgentDirectory } from "@/shared/hooks/use-agent-directory";
import { EntityMark } from "@/shared/ui/entity-mark";
import { cn } from "@/lib/utils";
import { formatCacheRatio } from "@/shared/lib/usage-metrics";
import {
  date,
  number,
  projectLabel,
  sessionActivityLabel,
  sessionAgentLabel,
  sessionDuration,
  sessionRouteLabel,
} from "../display";
import type { NativeSession } from "../types";

const titleSources: Record<NativeSession["titleSource"], string> = {
  native_title: "原生标题",
  first_user_message: "首条用户消息",
  fallback: "标题待识别",
};

function projectName(session: NativeSession) {
  return session.projectHidden ? "项目已隐藏" : projectLabel(session);
}

function SessionStatus({ session }: { session: NativeSession }) {
  return (
    <Badge
      size="sm"
      status={session.activityStatus === "running" ? "success" : "neutral"}
      variant={session.activityStatus === "running" ? "dot" : "solid"}
    >
      {sessionActivityLabel(session)}
    </Badge>
  );
}

export function SessionRecords({
  items,
  href,
  onSelect,
  selectedId,
  compact = false,
  agentProfile = false,
  flush = false,
}: {
  items: NativeSession[];
  href: (session: NativeSession) => string;
  onSelect?: (session: NativeSession) => void;
  selectedId?: string;
  compact?: boolean;
  agentProfile?: boolean;
  flush?: boolean;
}) {
  const { agentNames } = useAgentDirectory();
  const columns = useMemo<ColumnDef<NativeSession>[]>(
    () => [
      {
        id: "title",
        header: () => (
          <span
            className={cn("block text-label text-fg-muted", flush && "ps-3.5")}
          >
            会话标题
          </span>
        ),
        size: compact ? undefined : 272,
        cell: ({ row: { original: session } }) => {
          const agent = sessionAgentLabel(session, agentNames);
          const model = session.primaryModel ?? "模型未知";
          const project = projectName(session);
          const calls =
            session.modelCalls +
            session.mcpCalls +
            session.skillCalls +
            session.toolCalls;
          const metadata = `${project} · ${agent} · ${model}`;
          const titleDetails = `${session.externalSourceId ? "来源会话" : titleSources[session.titleSource]} · 耗时 ${sessionDuration(session)}`;
          return (
            <InfoItem
              className={cn(
                compact ? "min-h-11 px-0 py-0" : "min-h-12 max-w-72 px-0 py-0",
                flush &&
                  (compact
                    ? "max-w-[100cqw] px-3.5"
                    : "max-w-[clamp(10rem,25cqw,18rem)] ps-3.5"),
              )}
            >
              <InfoItemLeading className="size-6 shrink-0 rounded-md bg-surface-raised">
                <EntityMark kind="agent" name={agent} size={14} />
              </InfoItemLeading>
              <InfoItemContent className="gap-0.5">
                <div className="flex min-w-0 items-center justify-between gap-2">
                  <InfoItemTitle className="min-w-0 flex-1">
                    <a
                      className="block truncate font-medium hover:underline"
                      title={session.title}
                      href={href(session)}
                      data-workspace-resource
                      data-workspace-title={session.title}
                    >
                      {session.title}
                    </a>
                  </InfoItemTitle>
                  {session.partial && (
                    <Badge size="sm" title="部分记录无法读取，打开会话查看详情">
                      部分读取
                    </Badge>
                  )}
                  {compact && (
                    <InfoItemTrailing>
                      {session.activityStatus ? (
                        <SessionStatus session={session} />
                      ) : (
                        <span className="shrink-0 font-mono text-label text-fg-subtle">
                          {date(session.updatedAt)}
                        </span>
                      )}
                    </InfoItemTrailing>
                  )}
                </div>
                {compact ? (
                  <div className="flex min-w-0 items-center gap-1.5 text-label whitespace-nowrap text-fg-muted">
                    <Badge
                      size="sm"
                      className="shrink-0 overflow-hidden"
                      title={project}
                    >
                      <span className="block max-w-[clamp(2.5rem,18cqw,5rem)] truncate">
                        {project}
                      </span>
                    </Badge>
                    <span className="min-w-0 truncate" title={metadata}>
                      {agent} · {model}
                    </span>
                    <span className="shrink-0 tabular-nums">
                      {session.externalSourceId
                        ? session.modelCalls + session.mcpCalls > 0
                          ? `${number(session.modelCalls)} 模型 · ${number(session.mcpCalls)} MCP · `
                          : ""
                        : session.status === "observed"
                          ? "消息未知 · "
                          : `${number(session.messageCount)} 消息 · `}
                      {!session.externalSourceId && `${number(calls)} 调用 · `}
                      {number(session.usage.totalTokens)} Token
                      {session.cacheRatio != null &&
                        ` · 缓存 ${formatCacheRatio(session.cacheRatio)}`}
                    </span>
                  </div>
                ) : !agentProfile ? (
                  <InfoItemDescription
                    className="truncate"
                    title={titleDetails}
                  >
                    {titleDetails}
                  </InfoItemDescription>
                ) : null}
              </InfoItemContent>
            </InfoItem>
          );
        },
      },
      {
        id: "project",
        size: 92,
        header: () => (
          <span className="text-label text-fg-muted">
            {agentProfile ? "项目" : "所属项目"}
          </span>
        ),
        cell: ({ row: { original: session } }) => {
          const project = projectName(session);
          return (
            <Badge size="sm" className="overflow-hidden" title={project}>
              <span className="block max-w-20 truncate">{project}</span>
            </Badge>
          );
        },
      },
      {
        id: "model",
        size: 220,
        header: () => (
          <span className="text-label text-fg-muted">
            {agentProfile ? "主用模型" : "Agent · 主用模型"}
          </span>
        ),
        cell: ({ row: { original: session } }) => {
          const agent = sessionAgentLabel(session, agentNames);
          const model = session.primaryModel ?? "模型未知";
          return (
            <div className="max-w-48 space-y-0.5">
              {!agentProfile && (
                <p className="flex items-center gap-1.5" title={agent}>
                  <EntityMark kind="agent" name={agent} size={14} />
                  <span className="truncate">{agent}</span>
                </p>
              )}
              <p
                className="flex items-center gap-1.5 font-mono text-label text-fg-muted"
                title={model}
              >
                <EntityMark
                  kind="model"
                  name={session.primaryModel ?? ""}
                  size={13}
                />
                <span className="truncate">{model}</span>
              </p>
            </div>
          );
        },
      },
      {
        id: "records",
        size: 258,
        header: () => (
          <span className="text-label text-fg-muted">消息与调用记录</span>
        ),
        cell: ({ row: { original: session } }) => {
          const records = session.externalSourceId
            ? session.modelCalls > 0 || session.mcpCalls > 0
              ? `${number(session.modelCalls)} 模型 · ${number(session.mcpCalls)} MCP · 明细见正文`
              : "来源会话 · 明细见正文"
            : session.status === "observed"
              ? `消息未知 · ${number(session.modelCalls)} 模型`
              : `${number(session.messageCount)} 消息 · ${number(session.modelCalls)} 模型 · ${number(session.mcpCalls)} MCP · ${number(session.skillCalls)} Skill · ${number(session.toolCalls)} 工具`;
          return (
            <span
              className="block max-w-[clamp(9rem,25cqw,16rem)] truncate text-label text-fg-muted tabular-nums"
              title={records}
            >
              {records}
            </span>
          );
        },
      },
      {
        id: "usage",
        size: 136,
        header: () => (
          <span className="block text-right text-label text-fg-muted">
            {agentProfile ? "Token / 缓存" : "Token / 缓存 · 归属"}
          </span>
        ),
        cell: ({ row: { original: session } }) => {
          const cacheLabel =
            session.cacheRatio != null
              ? `缓存 ${formatCacheRatio(session.cacheRatio)}`
              : session.status === "observed"
                ? null
                : "缓存未知";
          const routeLabel = !agentProfile ? sessionRouteLabel(session) : null;
          const secondary = [cacheLabel, routeLabel]
            .filter(Boolean)
            .join(" · ");
          const cacheDetail =
            session.status === "observed"
              ? `${number(session.usage.totalTokens)} tok`
              : `${number(session.usage.totalTokens)} tok · 缓存命中率 ${formatCacheRatio(session.cacheRatio)} · 缓读 ${number(session.usage.cachedInputTokens)} / 缓写 ${number(session.usage.cacheWriteInputTokens)}`;
          return (
            <div className="ml-auto max-w-36 text-right font-mono text-label text-fg-muted tabular-nums">
              <p className="truncate text-fg-default" title={cacheDetail}>
                {number(session.usage.totalTokens)} tok
              </p>
              {secondary && (
                <p
                  className="truncate"
                  title={
                    routeLabel ? `${cacheDetail} · ${routeLabel}` : cacheDetail
                  }
                >
                  {secondary}
                </p>
              )}
            </div>
          );
        },
      },
      {
        id: "status",
        size: 88,
        header: () => (
          <span
            className={cn(
              "block text-label text-fg-muted",
              flush && "pe-3.5 text-right",
            )}
          >
            状态
          </span>
        ),
        cell: ({ row: { original: session } }) => (
          <div className={cn(flush && "flex justify-end pe-3.5")}>
            <SessionStatus session={session} />
          </div>
        ),
      },
    ],
    [agentNames, agentProfile, compact, flush, href],
  );
  const { table } = useDataTable({
    data: items,
    columns,
    getRowId: (session) => session.id,
    manualPagination: true,
    enableRowSelection: false,
    enableSorting: false,
    enableHiding: false,
    state: {
      columnVisibility: {
        project: !compact,
        model: !compact,
        records: !compact && !agentProfile,
        usage: !compact,
        status: !compact,
      },
    },
  });
  const tableNode = (
    <DataTable
      table={table}
      className={flush ? "relative -mx-3 -my-px w-auto" : undefined}
      role="region"
      aria-label="会话记录"
      data-workspace-row-preview={onSelect ? true : undefined}
      showPagination={false}
      onRowActivate={(row) => {
        if (onSelect) onSelect(row.original);
        else window.location.hash = href(row.original);
      }}
      activeRowId={selectedId}
      emptyMessage="没有匹配会话"
    />
  );
  return flush ? (
    <div className="@container overflow-hidden" data-session-table-viewport>
      {tableNode}
    </div>
  ) : (
    tableNode
  );
}
