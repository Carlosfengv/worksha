import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { DataTable, useDataTable } from "@/components/ui/data-table";
import { bytes, number } from "@/features/sessions/display";
import { useAgentDirectory } from "@/shared/hooks/use-agent-directory";
import type { ColumnDef } from "@tanstack/react-table";
import { useMemo } from "react";
import type { HiddenProject, ProjectSummary } from "../types";
import { HideProject } from "./project-visibility";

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
  const columns = useMemo<ColumnDef<ProjectSummary>[]>(
    () => [
      {
        id: "name",
        header: "项目名称与路径",
        cell: ({ row: { original: project } }) => (
          <div className="flex min-w-44 flex-wrap items-start justify-between gap-2">
            <div className="min-w-0">
              <h3 className="font-medium">{project.name}</h3>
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
        ),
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
        header: "会话数",
        cell: ({ row }) => number(row.original.totals.sessionCount),
      },
      {
        id: "usage",
        header: "累计 Token",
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
        header: "转录占用",
        cell: ({ row }) => (
          <span className="font-mono tabular-nums">
            {bytes(row.original.totals.diskAllocatedBytes)}
          </span>
        ),
      },
    ],
    [agentNames, onChanged, open],
  );
  const { table } = useDataTable({
    data: items,
    columns,
    getRowId: (project) => project.id,
    manualPagination: true,
    enableSorting: false,
    enableRowSelection: false,
  });
  return (
    <DataTable
      table={table}
      aria-label="项目监控列表"
      role="region"
      onRowActivate={({ original }) => open(original.id)}
      showPagination={false}
    />
  );
}
