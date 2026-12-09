import type { ColumnDef } from "@tanstack/react-table";
import { useMemo } from "react";
import {
  SectionedDataTable,
  type SectionedDataTableDimension,
} from "@/components/blocks/grouped-data-table-02";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { bytes, number } from "@/features/sessions/display";
import { useAgentDirectory } from "@/shared/hooks/use-agent-directory";
import { compactNumber } from "@/shared/lib/format";
import type { HiddenProject, ProjectSummary } from "../types";
import { HideProject } from "./project-visibility";

type ProjectRecordRow = ProjectSummary & {
  statusGroup: "listening" | "ready" | "unavailable";
  primaryAgentGroup: string;
  kindGroup: ProjectSummary["projectKind"];
};

function deriveStatusGroup(
  project: ProjectSummary,
): ProjectRecordRow["statusGroup"] {
  if (project.locationState !== "available") return "unavailable";
  if ((project.listenerCount ?? project.knownListenerCount) > 0) {
    return "listening";
  }
  return "ready";
}

function derivePrimaryAgent(
  project: ProjectSummary,
  agentNames: Record<string, string>,
): string {
  if (!project.agents.length) return "未识别";
  const top = [...project.agents].sort(
    (a, b) =>
      b.totals.sessionCount - a.totals.sessionCount ||
      (b.totals.usage.totalTokens ?? 0) - (a.totals.usage.totalTokens ?? 0),
  )[0];
  return agentNames[top.agentId] ?? top.agentId;
}

export function ProjectRecords({
  items,
  open,
  onChanged,
}: {
  items: ProjectSummary[];
  open: (id: string) => void;
  onChanged: (items: HiddenProject[]) => Promise<void>;
}) {
  const { agentNames } = useAgentDirectory();

  const rows = useMemo<ProjectRecordRow[]>(
    () =>
      items.map((project) => ({
        ...project,
        statusGroup: deriveStatusGroup(project),
        primaryAgentGroup: derivePrimaryAgent(project, agentNames),
        kindGroup: project.projectKind,
      })),
    [items, agentNames],
  );

  const agentGroups = useMemo(() => {
    const names = [...new Set(rows.map((row) => row.primaryAgentGroup))];
    const palette = [
      "blue",
      "violet",
      "green",
      "amber",
      "cyan",
      "pink",
    ] as const;
    return names.map((name, index) => ({
      value: name,
      label: name,
      color: palette[index % palette.length],
    }));
  }, [rows]);

  const dimensions = useMemo<
    readonly [SectionedDataTableDimension, ...SectionedDataTableDimension[]]
  >(
    () => [
      {
        columnId: "statusGroup",
        label: "按服务状态",
        groups: [
          {
            value: "listening",
            label: "运行中（含监听端口）",
            description: "检测到活跃本地开发服务端口",
            color: "green",
          },
          {
            value: "ready",
            label: "可访问项目",
            description: "目录正常，已关联会话与写入记录",
            color: "blue",
          },
          {
            value: "unavailable",
            label: "目录暂不可访问",
            description: "仅保留历史会话与快照统计",
            color: "amber",
          },
        ],
      },
      {
        columnId: "primaryAgentGroup",
        label: "按主用 Agent",
        groups: agentGroups,
      },
      {
        columnId: "kindGroup",
        label: "按目录类型",
        groups: [
          {
            value: "workspace",
            label: "常规项目目录",
            color: "blue",
          },
          {
            value: "temporary",
            label: "临时工作目录",
            color: "gray",
          },
          {
            value: "verification",
            label: "本应用验证目录",
            color: "violet",
          },
        ],
      },
    ],
    [agentGroups],
  );

  const columns = useMemo<ColumnDef<ProjectRecordRow>[]>(
    () => [
      {
        id: "name",
        accessorFn: (row) => `${row.name} ${row.path}`,
        header: "项目名称与路径",
        cell: ({ row: { original: project } }) => {
          const ports = project.listenerCount ?? project.knownListenerCount;
          return (
            <div className="flex min-w-44 flex-wrap items-start justify-between gap-2">
              <div className="min-w-0 space-y-1">
                <div className="flex flex-wrap items-center gap-1.5">
                  <h3 className="font-medium text-fg-default">
                    {project.name}
                  </h3>
                  {ports > 0 && (
                    <Badge variant="dot" status="success" size="sm">
                      {ports} 端口
                    </Badge>
                  )}
                  {project.totals.writeCount > 0 && (
                    <Badge status="neutral" size="sm">
                      {project.totals.writeCount} 写入
                    </Badge>
                  )}
                </div>
                <p className="max-w-64 wrap-anywhere text-label text-fg-muted">
                  {project.path}
                </p>
              </div>
              <div className="flex flex-wrap gap-1">
                <Button
                  size="xs"
                  variant="tertiary"
                  onClick={() => open(project.id)}
                >
                  查看项目
                </Button>
                <HideProject project={project} onChanged={onChanged} />
              </div>
            </div>
          );
        },
      },
      {
        id: "agents",
        header: "活跃 Agents",
        cell: ({ row }) => (
          <div
            className="flex min-w-24 flex-wrap gap-1"
            title="当前观测范围内已关联的客户端"
          >
            {row.original.agents.map(({ agentId }) => (
              <Badge key={agentId} size="sm">
                {agentNames[agentId] ?? agentId}
              </Badge>
            ))}
            {!row.original.agents.length && "未识别"}
          </div>
        ),
      },
      {
        id: "sessions",
        accessorFn: (row) => row.totals.sessionCount,
        header: "会话数",
        cell: ({ row }) => (
          <span className="font-mono tabular-nums">
            {number(row.original.totals.sessionCount)}
          </span>
        ),
      },
      {
        id: "usage",
        accessorFn: (row) => row.totals.usage.totalTokens ?? -1,
        header: "逐响应 Token",
        cell: ({ row }) => (
          <span
            className="font-mono tabular-nums"
            title={
              row.original.totals.usageUnknownSessions
                ? "只统计已上报用量"
                : undefined
            }
          >
            {number(row.original.totals.usage.totalTokens)}
          </span>
        ),
      },
      {
        id: "storage",
        accessorFn: (row) => row.totals.diskAllocatedBytes ?? -1,
        header: "转录占用",
        cell: ({ row }) => (
          <span className="font-mono tabular-nums">
            {bytes(row.original.totals.diskAllocatedBytes)}
          </span>
        ),
      },
      {
        id: "statusGroup",
        accessorKey: "statusGroup",
        header: "服务状态",
        enableHiding: false,
      },
      {
        id: "primaryAgentGroup",
        accessorKey: "primaryAgentGroup",
        header: "主用 Agent",
        enableHiding: false,
      },
      {
        id: "kindGroup",
        accessorKey: "kindGroup",
        header: "目录类型",
        enableHiding: false,
      },
    ],
    [agentNames, onChanged, open],
  );

  return (
    <div role="region" aria-label="项目监控列表" className="min-w-0">
      <SectionedDataTable
        data={rows}
        columns={columns}
        getRowId={(project) => project.id}
        dimensions={dimensions}
        defaultGroupBy="statusGroup"
        title="多维项目分组视图"
        description="按运行状态、主用 Agent 或目录类型动态分组，折叠展开各组并快速进入项目详情。"
        previewRowCount={5}
        initialColumnVisibility={{
          statusGroup: false,
          primaryAgentGroup: false,
          kindGroup: false,
        }}
        onRowActivate={(project) => open(project.id)}
        renderStats={({ rows: matched }) => {
          const totalSessions = matched.reduce(
            (sum, row) => sum + row.original.totals.sessionCount,
            0,
          );
          const totalWrites = matched.reduce(
            (sum, row) => sum + row.original.totals.writeCount,
            0,
          );
          return (
            <span className="font-mono text-label text-fg-muted tabular-nums">
              {matched.length} 项目 · {totalSessions} 会话 · {totalWrites} 写入
            </span>
          );
        }}
        renderSummary={({ rows: matched }) => {
          const totalTokens = matched.reduce(
            (sum, row) => sum + (row.original.totals.usage.totalTokens ?? 0),
            0,
          );
          const totalPorts = matched.reduce(
            (sum, row) =>
              sum +
              (row.original.listenerCount ?? row.original.knownListenerCount),
            0,
          );
          return (
            <div className="flex flex-wrap items-center gap-x-4 gap-y-1 font-mono text-label text-fg-muted tabular-nums">
              <span>已知总 Token {compactNumber(totalTokens)}</span>
              <span>活跃监听端口 {totalPorts}</span>
            </div>
          );
        }}
      />
    </div>
  );
}
