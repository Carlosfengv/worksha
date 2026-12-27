import { useMemo } from "react";
import type {
  ColumnDef,
  OnChangeFn,
  SortingState,
} from "@tanstack/react-table";
import type { useTablePagination } from "@/shared/hooks/use-table-pagination";
import { Button } from "@/components/ui/button";
import { Skeleton } from "@/components/ui/skeleton";
import {
  DataTable,
  DataTableColumnHeader,
  useDataTable,
} from "@/shared/ui/data-table";
import {
  dataTableControls,
  dataTablePagination,
} from "@/shared/ui/data-table-labels";
import { useAgentDirectory } from "@/shared/hooks/use-agent-directory";
import { date, number } from "@/features/sessions/display";
import { configurationLabel, mcpHref, type DirectoryRow } from "../directory";
import { useMcpTableWidth } from "../hooks/use-mcp-table-width";
import type { McpFilters } from "../types";

type Props = {
  rows: DirectoryRow[];
  initializing: boolean;
  filters: McpFilters;
  pagination: ReturnType<typeof useTablePagination>;
  sorting: SortingState;
  onSort: OnChangeFn<SortingState>;
  onOpen: (id: string) => void;
};

function Agents({
  row,
  compact = false,
}: {
  row: DirectoryRow;
  compact?: boolean;
}) {
  const { agentNames, agentFamily, sourceName } = useAgentDirectory();
  const names = (ids: string[]) =>
    ids.map((id) => agentNames[id] ?? id).join(" / ");
  const used = row.agentIds.length > 0;
  const ids = used ? row.agentIds : row.configuredAgentIds;
  if (!ids.length) return compact ? null : "来源未知";
  const families = new Set(ids.map((id) => agentFamily(id) ?? id));
  const first = ids[0];
  const family = agentFamily(first);
  const name =
    family && (ids.length > 1 || first === family || first.endsWith("-unknown"))
      ? sourceName(family)
      : (agentNames[first] ?? first);
  const details = [
    used && names(row.agentIds),
    row.configuredAgentIds.length > 0 &&
      `配置适用于 ${names(row.configuredAgentIds)}`,
  ]
    .filter(Boolean)
    .join(" · ");
  return (
    <p
      className={
        compact || !used
          ? "max-w-36 truncate text-label text-fg-muted"
          : "max-w-36 truncate"
      }
      title={details}
    >
      {!used && "适用 "}
      {name}
      {families.size > 1 && ` 等 ${families.size} 个`}
    </p>
  );
}

function ToolPreview({
  row,
  filters,
}: {
  row: DirectoryRow;
  filters: McpFilters;
}) {
  const tool = row.matchedTool ?? row.tools[0];
  if (!tool) return null;
  return (
    <div className="flex min-w-0 items-center gap-1 text-label text-fg-muted">
      <a
        href={mcpHref(row.id, { ...filters, tool: tool.id })}
        data-workspace-resource
        data-workspace-title={row.name}
        className="truncate rounded-sm text-fg-brand hover:underline focus-visible:ring-1 focus-visible:ring-focus-ring"
        title={`${tool.label} · ${number(tool.callCount)} 次调用`}
        aria-label={`查看 ${row.name} 的 ${tool.label} 调用`}
      >
        {tool.label}
      </a>
      {row.tools.length > 1 && (
        <span className="shrink-0">等 {number(row.tools.length)} 个工具</span>
      )}
    </div>
  );
}

export function McpGroupsTable({
  rows,
  initializing,
  filters,
  pagination,
  sorting,
  onSort,
  onOpen,
}: Props) {
  const { ref, compact } = useMcpTableWidth();
  const columns = useMemo<ColumnDef<DirectoryRow>[]>(
    () => [
      {
        id: "service",
        size: 320,
        accessorKey: "name",
        header: ({ column }) => (
          <DataTableColumnHeader
            column={column}
            label="服务 / 用过的工具"
            labels={dataTableControls}
          />
        ),
        cell: ({ row: { original: g } }) => (
          <div className="w-48 space-y-1 py-0.5 @3xl:w-52 @4xl:w-72 @5xl:w-80">
            <a
              href={mcpHref(g.id, filters)}
              data-workspace-resource
              data-workspace-title={g.name}
              data-mcp-group={g.id}
              className="block w-fit max-w-full truncate rounded-sm font-medium hover:underline focus-visible:ring-1 focus-visible:ring-focus-ring"
              title={g.name}
            >
              {g.name}
            </a>
            {!initializing && <ToolPreview row={g} filters={filters} />}
            {compact && (
              <>
                <Agents row={g} compact />
                <p
                  className={
                    g.disabled
                      ? "text-label text-fg-warning"
                      : "text-label text-fg-muted"
                  }
                >
                  {configurationLabel(g)}
                </p>
              </>
            )}
          </div>
        ),
      },
      {
        id: "agents",
        header: "Agent",
        size: 148,
        enableSorting: false,
        cell: ({ row }) => <Agents row={row.original} />,
      },
      {
        id: "configured",
        size: 144,
        accessorKey: "configurationCount",
        header: ({ column }) => (
          <DataTableColumnHeader
            column={column}
            label="本机配置"
            labels={dataTableControls}
          />
        ),
        cell: ({ row: { original: g } }) => (
          <span
            className={
              g.disabled
                ? "text-fg-warning"
                : g.configurationCount
                  ? undefined
                  : "text-fg-muted"
            }
          >
            {configurationLabel(g)}
          </span>
        ),
      },
      {
        id: "calls",
        size: 116,
        enableSorting: !initializing,
        accessorFn: (row) => row.callCount ?? undefined,
        sortUndefined: "last",
        header: ({ column }) => (
          <DataTableColumnHeader
            column={column}
            label="调用次数"
            labels={dataTableControls}
          />
        ),
        cell: ({ row: { original: g } }) =>
          initializing ? (
            <Skeleton className="h-3 w-12" />
          ) : (
            <div className="tabular-nums">
              {g.callCount === null ? (
                <span className="text-fg-muted">未知</span>
              ) : g.callCount === 0 ? (
                <span className="text-fg-muted">未见调用</span>
              ) : (
                number(g.callCount)
              )}
              {g.errorCount > 0 && (
                <div>
                  <a
                    href={mcpHref(g.id, { ...filters, outcome: "error" })}
                    data-workspace-resource
                    data-workspace-title={g.name}
                    className="rounded-sm text-label text-fg-warning hover:underline focus-visible:ring-1 focus-visible:ring-focus-ring"
                    aria-label={`查看 ${g.name} 的 ${g.errorCount} 次报错`}
                  >
                    {number(g.errorCount)} 次报错
                  </a>
                </div>
              )}
            </div>
          ),
      },
      {
        id: "latest",
        size: 128,
        enableSorting: !initializing,
        accessorFn: (row) =>
          row.lastCallAt ? Date.parse(row.lastCallAt) : undefined,
        sortUndefined: "last",
        sortingFn: "basic",
        header: ({ column }) => (
          <DataTableColumnHeader
            column={column}
            label="最近调用"
            labels={dataTableControls}
          />
        ),
        cell: ({ row: { original: g } }) =>
          initializing ? (
            <Skeleton className="h-3 w-20" />
          ) : (
            <span
              className="tabular-nums text-fg-muted"
              title={g.lastCallAt ? date(g.lastCallAt, "full") : undefined}
            >
              {g.callCount === 0 ? "—" : date(g.lastCallAt)}
            </span>
          ),
      },
      {
        id: "detail",
        size: 72,
        header: "",
        enableSorting: false,
        cell: ({ row }) => (
          <Button asChild size="sm" variant="ghost">
            <a
              href={mcpHref(row.id, filters)}
              data-workspace-resource
              data-workspace-title={row.original.name}
              aria-label={`查看 ${row.original.name} 详情`}
            >
              详情
            </a>
          </Button>
        ),
      },
    ],
    [filters, compact, initializing],
  );
  const { table } = useDataTable({
    data: rows,
    columns,
    getRowId: (row) => row.id,
    enableRowSelection: false,
    enableHiding: false,
    autoResetPageIndex: false,
    state: {
      pagination: pagination.value,
      sorting,
      columnVisibility: {
        agents: !compact,
        configured: !compact,
        detail: !compact,
      },
    },
    onPaginationChange: pagination.onChange,
    onSortingChange: onSort,
  });
  return (
    <DataTable
      ref={ref}
      table={table}
      role="region"
      aria-label="MCP 聚合列表"
      onRowActivate={(row) => onOpen(row.id)}
      showPagination={rows.length > Math.min(pagination.value.pageSize, 20)}
      paginationProps={{ labels: dataTablePagination }}
    />
  );
}
