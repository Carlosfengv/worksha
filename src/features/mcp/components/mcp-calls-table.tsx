import { useAgentDirectory } from "@/shared/hooks/use-agent-directory";
import { EntityMark } from "@/shared/ui/entity-mark";
import { recordAgentKey } from "@/shared/types/agent";
import { Button } from "@/components/ui/button";
import { DataTable, useDataTable } from "@/shared/ui/data-table";
import { DialogClose } from "@/components/ui/dialog";
import { MobileDrawer } from "@/components/ui/mobile-drawer";
import {
  McpCallDetail,
  mcpElapsed,
} from "@/features/mcp/components/mcp-call-detail";
import type { McpGroup, McpSnapshot } from "@/features/mcp/types";
import type { NativeCall } from "@/features/sessions/types";
import { useMcpTableWidth } from "../hooks/use-mcp-table-width";
import { date, sessionLink, status } from "@/features/sessions/display";
import type { ColumnDef } from "@tanstack/react-table";
import { useCallback, useMemo, useRef, useState } from "react";

// A refreshed Agent directory must not remount the tool button beneath an open drawer.
function CallAgent({
  call,
  compact = false,
}: {
  call: NativeCall;
  compact?: boolean;
}) {
  const { agentNames } = useAgentDirectory();
  const name = agentNames[recordAgentKey(call)] ?? call.agentId;
  return (
    <p
      className={
        compact
          ? "max-w-36 truncate text-label text-fg-muted"
          : "max-w-44 truncate"
      }
      title={name}
    >
      {name}
    </p>
  );
}

export function McpCallsTable({
  items,
  selected,
  scope,
  asOf,
}: {
  items: McpSnapshot["calls"];
  selected: McpGroup;
  scope: string;
  asOf: string;
}) {
  const [selectedCallId, setSelectedCallId] = useState<string | null>(null);
  const { ref: tableRef, compact } = useMcpTableWidth();
  const triggerRef = useRef<HTMLElement>(null);
  const openCall = useCallback(
    (id: string, trigger?: HTMLElement) => {
      const button = tableRef.current?.querySelector<HTMLButtonElement>(
        `[data-mcp-call="${CSS.escape(id)}"]`,
      );
      const active = document.activeElement;
      triggerRef.current =
        trigger ??
        (active instanceof HTMLElement && active === button?.closest("tr")
          ? active
          : (button ?? null));
      triggerRef.current?.focus({ preventScroll: true });
      setSelectedCallId(id);
    },
    [tableRef],
  );
  const columns = useMemo<ColumnDef<McpSnapshot["calls"][number]>[]>(
    () => [
      {
        id: "tool",
        header: () => <>工具</>,
        enableSorting: false,
        cell: ({ row }) => {
          const record = row.original;
          const { call } = record;
          const tool = call.toolName ?? call.name;
          return (
            <>
              <Button
                size="sm"
                variant="link"
                className="max-w-36 justify-start px-0 @3xl:max-w-48"
                aria-label={`调用详情 · ${tool}`}
                aria-haspopup="dialog"
                title={tool}
                tabIndex={0}
                data-mcp-call={call.id}
                onClick={(event) => openCall(call.id, event.currentTarget)}
              >
                <span className="inline-flex items-center gap-1.5 truncate">
                  <EntityMark kind="mcp" name={tool} size={13} />
                  <span className="truncate">{tool}</span>
                </span>
              </Button>
              {compact && <CallAgent call={call} compact />}
            </>
          );
        },
      },
      {
        id: "agent-model",
        header: () => <>Agent / 模型</>,
        enableSorting: false,
        cell: ({ row }) => {
          const record = row.original;
          const { call } = record;
          return (
            <>
              <CallAgent call={call} />
              <p
                className="max-w-44 truncate text-label text-fg-muted"
                title={call.model ?? undefined}
              >
                {call.model ?? "模型未知"}
              </p>
            </>
          );
        },
      },
      {
        id: "project-session",
        header: () => <>项目 / 会话</>,
        enableSorting: false,
        cell: ({ row }) => {
          const record = row.original;
          const { call } = record;
          return (
            <>
              <p
                className="max-w-36 truncate @5xl:max-w-56"
                title={record.projectPath ?? undefined}
              >
                {record.projectPath?.split("/").filter(Boolean).at(-1) ??
                  "项目未知"}
              </p>
              <p
                className="max-w-36 truncate text-label text-fg-muted @5xl:max-w-56"
                title={call.sessionTitle}
              >
                {call.sessionTitle}
              </p>
            </>
          );
        },
      },
      {
        id: "time",
        header: () => <>调用时间</>,
        enableSorting: false,
        cell: ({ row }) => {
          const record = row.original;
          const { call } = record;
          return <>{date(call.timestamp)}</>;
        },
      },
      {
        id: "outcome",
        header: () => <>结果 / 耗时</>,
        enableSorting: false,
        cell: ({ row }) => {
          const record = row.original;
          const { call } = record;
          return (
            <>
              <p
                className={
                  call.status === "error" ? "text-fg-warning" : undefined
                }
              >
                {call.status === "error" ? "报错" : status(call.status)}
              </p>
              <p className="text-label text-fg-muted">
                {mcpElapsed(call.durationMs)}
              </p>
            </>
          );
        },
      },
      {
        id: "actions",
        header: () => <>会话</>,
        enableSorting: false,
        cell: ({ row }) => {
          const record = row.original;
          const { call } = record;
          return (
            <Button
              size="sm"
              variant="ghost"
              onClick={() => {
                window.location.hash = sessionLink(call.sessionId, {
                  agent: recordAgentKey(call),
                  anchor: call.id,
                  returnTo: window.location.hash.replace(/^#/, ""),
                });
              }}
            >
              查看会话
            </Button>
          );
        },
      },
    ],
    [openCall, compact],
  );

  const { table } = useDataTable({
    data: items,
    columns,
    getRowId: (row) => row.call.id,
    enableRowSelection: false,
    enableHiding: false,
    autoResetPageIndex: false,
    manualPagination: true,
    manualSorting: true,
    state: {
      columnVisibility: {
        "agent-model": !compact,
        "project-session": !compact,
      },
    },
  });
  const expanded = items.find((row) => row.call.id === selectedCallId);
  return (
    <div ref={tableRef}>
      <DataTable
        table={table}
        role="region"
        aria-label="MCP 调用列表"
        showPagination={false}
        activeRowId={expanded?.call.id}
        onRowActivate={(row) => openCall(row.id)}
      />
      <MobileDrawer
        open={!!expanded}
        onClose={() => setSelectedCallId(null)}
        side="end"
        triggerRef={triggerRef}
        ariaLabel="MCP 调用详情"
        panelClassName="flex w-full max-w-xl flex-col overflow-hidden p-0"
      >
        {expanded && (
          <>
            <header className="flex shrink-0 items-start justify-between gap-3 border-b border-border p-4">
              <h3 className="min-w-0 break-words text-title font-medium">
                调用详情 · {expanded.call.toolName ?? expanded.call.name}
              </h3>
              <DialogClose render={<Button variant="tertiary" size="sm" />}>
                关闭详情
              </DialogClose>
            </header>
            <div className="min-h-0 flex-1 overflow-y-auto">
              <McpCallDetail
                key={`${expanded.call.id}:${asOf}`}
                row={expanded}
                service={selected}
                scope={scope}
                asOf={asOf}
              />
            </div>
          </>
        )}
      </MobileDrawer>
    </div>
  );
}
