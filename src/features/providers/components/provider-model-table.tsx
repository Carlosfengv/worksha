import type { ColumnDef } from "@tanstack/react-table";
import { useMemo } from "react";
import { Button } from "@/components/ui/button";
import {
  DataTable,
  DataTableColumnHeader,
  useDataTable,
} from "@/shared/ui/data-table";
import { EntityMark } from "@/shared/ui/entity-mark";
import { useTablePagination } from "@/shared/hooks/use-table-pagination";
import {
  dataTableControls,
  dataTablePagination,
} from "@/shared/ui/data-table-labels";
import {
  type groupModelInventory,
  modelVerification,
} from "../model-inventory";
import { modelDirectoryHref } from "../navigation";
import type { ProviderStatus } from "../types";

type ModelGroup = ReturnType<typeof groupModelInventory>[number];
type ModelRow = {
  id: string;
  href: string;
  channelCount: number;
  enabled: number;
  disabled: number;
  selectable: number;
  verified: number | null;
};

const countColumns = [
  ["channelCount", "通道数"],
  ["enabled", "已启用"],
  ["disabled", "已停用"],
  ["selectable", "目录可选"],
  ["verified", "验证通过"],
] as const;

const columns: ColumnDef<ModelRow>[] = [
  {
    accessorKey: "id",
    size: 192,
    header: ({ column }) => (
      <DataTableColumnHeader
        column={column}
        label="模型"
        labels={dataTableControls}
      />
    ),
    cell: ({ row }) => (
      <span className="flex min-w-32 items-center gap-2">
        <EntityMark kind="model" name={row.original.id} size={20} />
        <span className="wrap-anywhere font-medium whitespace-normal text-fg-default">
          {row.original.id}
        </span>
      </span>
    ),
  },
  ...countColumns.map<ColumnDef<ModelRow>>(([accessorKey, label]) => ({
    accessorKey,
    header: () => <span className="block text-right">{label}</span>,
    cell: ({ getValue }) => (
      <span className="block text-right tabular-nums">
        {getValue<number | null>() ?? "未知"}
      </span>
    ),
  })),
  {
    id: "actions",
    size: 64,
    header: "操作",
    cell: ({ row }) => {
      const { id, href } = row.original;
      return (
        <Button variant="link" size="sm" asChild className="h-auto px-0">
          <a
            href={href}
            aria-label={`查看 ${id} 详情`}
            data-workspace-resource
            data-workspace-title={id}
          >
            详情
          </a>
        </Button>
      );
    },
  },
];

export function ProviderModelTable({
  groups,
  status,
  storeId,
}: {
  groups: ModelGroup[];
  status?: ProviderStatus | null;
  storeId?: string;
}) {
  const rows = useMemo<ModelRow[]>(
    () =>
      groups.map(({ id, channels }) => {
        const counts = { 已启用: 0, 已停用: 0, 目录可选: 0 };
        let verified = 0;
        for (const channel of channels) {
          counts[channel.state]++;
          if (
            channel.state === "已启用" &&
            modelVerification(channel, status)?.state === "verified"
          )
            verified++;
        }
        return {
          id,
          href: modelDirectoryHref(
            id,
            channels
              .filter((channel) => channel.catalog?.data)
              .map((channel) => channel.provider),
            storeId,
          ),
          channelCount: channels.length,
          enabled: counts.已启用,
          disabled: counts.已停用,
          selectable: counts.目录可选,
          verified: status ? verified : null,
        };
      }),
    [groups, status, storeId],
  );
  const pagination = useTablePagination(rows.length, 50);
  const { table } = useDataTable({
    data: rows,
    columns,
    defaultColumn: { size: 80 },
    initialState: { columnPinning: { right: ["actions"] } },
    getRowId: (row) => row.id,
    enableRowSelection: false,
    enableHiding: false,
    autoResetPageIndex: false,
    state: { pagination: pagination.value },
    onPaginationChange: pagination.onChange,
  });
  return (
    <DataTable
      table={table}
      aria-label="模型目录"
      role="region"
      showPagination={rows.length > 20}
      paginationProps={{
        labels: dataTablePagination,
        pageSizeOptions: [20, 50, 100],
      }}
    />
  );
}
