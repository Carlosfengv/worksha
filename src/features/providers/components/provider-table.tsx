import { useTablePagination } from "@/shared/hooks/use-table-pagination";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import {
  DataTable,
  DataTableColumnHeader,
  useDataTable,
} from "@/shared/ui/data-table";
import {
  availableProviderModelIds,
  providerCatalog,
  providerVendor,
} from "@/features/providers/catalog";
import type {
  Provider,
  ProviderStatus,
  ProviderUsage,
  ProviderUsageTotals,
} from "@/features/providers/types";
import { providerCosts, providerTokens } from "../usage-display";
import {
  providerHistoryHref,
  type UsageFilters,
} from "./provider-usage-filters";
import { date } from "@/features/sessions/display";
import {
  dataTableControls,
  dataTablePagination,
} from "@/shared/ui/data-table-labels";
import type { ColumnDef } from "@tanstack/react-table";
import { useMemo } from "react";
import { verificationName } from "../display";
import { providerModelsHref } from "../navigation";
import {
  InfoItem,
  InfoItemContent,
  InfoItemDescription,
  InfoItemLeading,
  InfoItemTitle,
} from "@/components/ui/info-item";
import { EntityMark } from "@/shared/ui/entity-mark";

type ProviderRow = {
  onEdit: (provider: Provider) => void;
  onVerify: (provider: Provider) => void;
  p: Provider;
  defaultEnabled: boolean;
  v: ProviderStatus["verifications"][number] | undefined;
  usage: ProviderUsageTotals | undefined;
  href: string;
  connectionsOnly: boolean;
  statusKnown: boolean;
};
const providerColumns: ColumnDef<ProviderRow>[] = [
  {
    id: "provider",
    accessorFn: (row) => row.p.name,
    header: ({ column }) => (
      <DataTableColumnHeader
        column={column}
        label="供应商"
        labels={dataTableControls}
      />
    ),
    cell: ({ row }) => {
      const { p } = row.original;
      const catalogName =
        providerVendor(p) !== "custom" &&
        p.name !== providerCatalog[providerVendor(p)]?.name
          ? providerCatalog[providerVendor(p)]?.name
          : null;
      return (
        <InfoItem className="px-0 py-0.5">
          <InfoItemLeading className="size-8 rounded-lg border border-border-subtle bg-surface-raised">
            <EntityMark
              kind="vendor"
              name={p.vendor === "custom" ? p.name : p.vendor || p.name}
              size={16}
            />
          </InfoItemLeading>
          <InfoItemContent>
            <InfoItemTitle>
              <Button variant="link" size="sm" asChild className="h-auto px-0">
                <a
                  href={row.original.href}
                  data-workspace-resource
                  data-workspace-title={p.name}
                >
                  {p.name}
                </a>
              </Button>
            </InfoItemTitle>
            <InfoItemDescription
              className="max-w-64 truncate font-mono"
              title={p.endpoint}
            >
              {p.endpoint}
              {catalogName ? ` · ${catalogName}` : ""}
            </InfoItemDescription>
            {row.original.connectionsOnly && (
              <InfoItemDescription>
                {availableProviderModelIds(p).length} 个已启用模型
              </InfoItemDescription>
            )}
          </InfoItemContent>
        </InfoItem>
      );
    },
  },
  {
    id: "verification",
    header: () => <>状态</>,
    enableSorting: false,
    cell: ({ row }) => {
      const { p, v } = row.original;
      return (
        <>
          <Badge
            status={
              v?.state === "verified"
                ? "success"
                : v?.state === "failed"
                  ? "warning"
                  : "neutral"
            }
          >
            {p.configured
              ? row.original.statusKnown
                ? verificationName(v)
                : "验证状态未读取"
              : "未配置"}
          </Badge>
          {v && (
            <p className="mt-1 text-label text-fg-subtle">
              {date(v.checkedAt)}
            </p>
          )}
        </>
      );
    },
  },
  {
    id: "calls",
    accessorFn: (row) => row.usage?.calls,
    header: ({ column }) => (
      <DataTableColumnHeader
        column={column}
        label="调用次数"
        labels={dataTableControls}
      />
    ),
    cell: ({ row }) => row.original.usage?.calls.toLocaleString("zh-CN") ?? "—",
  },
  {
    id: "tokens",
    accessorFn: (row) => row.usage?.usage.totalTokens,
    header: ({ column }) => (
      <DataTableColumnHeader
        column={column}
        label="Token 用量"
        labels={dataTableControls}
      />
    ),
    cell: ({ row }) => (
      <>
        <p>{providerTokens(row.original.usage)}</p>
        <p className="text-label text-fg-subtle">
          输入 {providerTokens(row.original.usage, "inputTokens")} · 输出{" "}
          {providerTokens(row.original.usage, "outputTokens")}
        </p>
      </>
    ),
  },
  {
    id: "cost",
    header: "累计费用",
    cell: ({ row }) => (
      <span className="block max-w-64 text-label">
        {providerCosts(row.original.usage?.cost)}
      </span>
    ),
  },
  {
    id: "last-call",
    accessorFn: (row) => row.usage?.lastSeen,
    header: () => <>最近调用</>,
    cell: ({ row }) =>
      row.original.usage ? date(row.original.usage.lastSeen) : "—",
  },
  {
    id: "actions",
    header: () => (
      <>
        <span className="sr-only">操作</span>
      </>
    ),
    enableSorting: false,
    cell: ({ row }) => {
      const { p, defaultEnabled } = row.original;
      return (
        <>
          <div className="flex flex-wrap gap-2">
            <Button
              variant="tertiary"
              size="sm"
              onClick={() => row.original.onEdit(p)}
            >
              配置<span className="sr-only"> {p.name}</span>
            </Button>
            <Button
              variant="tertiary"
              size="sm"
              disabled={!p.configured || !defaultEnabled}
              onClick={() => row.original.onVerify(p)}
            >
              验证<span className="sr-only"> {p.name}</span>
            </Button>
          </div>
        </>
      );
    },
  },
];
const connectionColumns = providerColumns.filter(
  (column) =>
    column.id === "provider" ||
    column.id === "verification" ||
    column.id === "actions",
);

export function ProviderTable({
  providers,
  status,
  onEdit,
  onVerify,
  usage,
  usageFilters,
  connectionsOnly = false,
}: {
  providers: Provider[];
  status: ProviderStatus | null;
  onEdit: (p: Provider) => void;
  onVerify: (p: Provider) => void;
  usage?: ProviderUsage | null;
  usageFilters?: UsageFilters;
  connectionsOnly?: boolean;
}) {
  const rows = useMemo(
    () =>
      providers.map((p) => {
        const defaultEnabled = availableProviderModelIds(p).includes(p.model);
        const v = status?.verifications.find(
          (v) =>
            v.accountRevision == null &&
            v.providerId === p.id &&
            (v.model ?? p.model) === p.model,
        );
        return {
          p,
          href: connectionsOnly
            ? providerModelsHref(p.id)
            : providerHistoryHref(p.id, usageFilters ?? { source: "gateway" }),
          connectionsOnly,
          statusKnown: !!status,
          defaultEnabled,
          v,
          onEdit,
          onVerify,
          usage: usage?.providers.find((row) => row.providerId === p.id)
            ?.totals,
        };
      }),
    [providers, status, onEdit, onVerify, usage, usageFilters, connectionsOnly],
  );

  const pagination = useTablePagination(rows.length, 20);
  const { table } = useDataTable({
    data: rows,
    columns: connectionsOnly ? connectionColumns : providerColumns,
    getRowId: (row) => row.p.id,
    enableRowSelection: false,
    enableHiding: false,
    autoResetPageIndex: false,
    state: { pagination: pagination.value },
    onPaginationChange: pagination.onChange,
  });
  return (
    <DataTable
      table={table}
      role="region"
      aria-label={connectionsOnly ? "供应商连接" : "供应商调用记录"}
      emptyMessage="尚无已配置的供应商连接"
      paginationProps={{ labels: dataTablePagination }}
      showPagination={!connectionsOnly || rows.length > 20}
    />
  );
}
