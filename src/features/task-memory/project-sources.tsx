import { useMemo } from "react";
import { useAgentDirectory } from "@/shared/hooks/use-agent-directory";
import { formatDateTime } from "@/shared/lib/date-time";
import { DataTable, useDataTable } from "@/shared/ui/data-table";
import { dataTablePagination } from "@/shared/ui/data-table-labels";
import { explanations } from "./session-activity";
import type { Guide, ProjectReceipt } from "./types";

export function Guides({
  docs,
  query,
  compact,
  partial,
}: {
  docs: Guide[];
  query: string;
  compact: boolean;
  partial: boolean;
}) {
  const matches = useMemo(() => {
    const term = query.trim().toLowerCase();
    const result = docs.filter((g) =>
      [g.title, g.path, ...g.lines.map((l) => l.text)].some((t) =>
        t.toLowerCase().includes(term),
      ),
    );
    // Put whole-project rules ahead of narrow component examples.
    const scope = (g: Guide) =>
      g.path.startsWith("docs/agent-guides/") ? 1 : 0;
    result.sort((a, b) => scope(a) - scope(b));
    return compact ? result.slice(0, 3) : result;
  }, [docs, query, compact]);
  const { table } = useDataTable<Guide>({
    data: matches,
    getRowId: (g) => g.path,
    enableRowSelection: false,
    columns: [
      {
        id: "guide",
        header: "仓库指南 · 本地摘录",
        cell: ({ row: { original: g } }) => (
          <details className="max-w-3xl whitespace-normal break-words py-1">
            <summary className="cursor-pointer font-medium">
              {g.title}
              <span className="ml-2 text-label font-normal text-fg-muted">
                {g.path}
              </span>
              <span className="mt-1 line-clamp-2 text-body font-normal text-fg-muted">
                {(query.trim() &&
                  g.lines.find((l) =>
                    l.text.toLowerCase().includes(query.trim().toLowerCase()),
                  )?.text) ||
                  g.lines[0]?.text}
              </span>
            </summary>
            <div className="mt-2 space-y-2">
              {g.lines.map((line) => (
                <p key={line.line}>
                  <span className="mr-2 text-label text-fg-muted">
                    L{line.line}
                  </span>
                  {line.text}
                </p>
              ))}
            </div>
          </details>
        ),
      },
    ],
  });
  return (
    <>
      <DataTable
        table={table}
        role="region"
        aria-label="仓库指南"
        emptyMessage={query ? "没有匹配的指南摘录" : "未找到可读取的项目指南"}
        showPagination={matches.length > 10}
        paginationProps={{ labels: dataTablePagination }}
      />
      <p className="text-label text-fg-muted">
        {partial && "仅列出部分文档。"}每份最多摘录 8
        行，展开查看出处。不会自动发送给模型。
      </p>
    </>
  );
}
export function Receipts({
  items,
  query,
  compact,
}: {
  items: ProjectReceipt[];
  query: string;
  compact: boolean;
}) {
  const { sourceName } = useAgentDirectory();
  const rows = useMemo(() => {
    const term = query.trim().toLowerCase();
    const filtered = items.filter((r) =>
      [r.title, r.source.title, sourceName(r.source.agent)].some((t) =>
        t.toLowerCase().includes(term),
      ),
    );
    return compact ? filtered.slice(0, 3) : filtered;
  }, [items, compact, query, sourceName]);
  const { table } = useDataTable<ProjectReceipt>({
    data: rows,
    enableRowSelection: false,
    columns: [
      {
        id: "title",
        header: "实际带入的记忆",
        cell: ({ row: { original: r } }) => (
          <a
            className="block max-w-md whitespace-normal break-words text-fg-brand hover:underline"
            href={"#/task-memory?from=" + encodeURIComponent(r.source.id)}
          >
            {r.title}
          </a>
        ),
      },
      {
        id: "reason",
        header: "引用依据",
        cell: ({ row: { original: r } }) => (
          <div className="max-w-md whitespace-normal">
            {r.reason ? explanations[r.reason] : "旧记录未提供原因"}
            {r.unrelated && (
              <p className="text-label text-fg-muted">已标记这次不相关</p>
            )}
          </div>
        ),
      },
      {
        id: "agent",
        header: "接收会话",
        cell: ({ row: { original: r } }) => (
          <div className="max-w-52 whitespace-normal break-words">
            {sourceName(r.source.agent)} · {r.source.title}
            <p className="text-label text-fg-muted">{formatDateTime(r.at)}</p>
          </div>
        ),
      },
    ],
  });
  return (
    <DataTable
      table={table}
      role="region"
      aria-label="实际引用"
      showPagination={rows.length > 10}
      paginationProps={{ labels: dataTablePagination }}
      emptyMessage={
        query
          ? "没有匹配的引用"
          : "暂无可追溯的引用。通过网关带入记忆后，可在这里查看原文和原因。"
      }
    />
  );
}
