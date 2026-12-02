import { Badge } from "@/components/ui/badge";
import type { BadgeStatus } from "@/components/ui/badge-colors";
import { Button } from "@/components/ui/button";
import { DataTable, useDataTable } from "@/components/ui/data-table";
import {
  DetailList,
  DetailListItem,
  DetailListLabel,
  DetailListSeparator,
  DetailListValue,
} from "@/components/ui/detail-list";
import {
  InputGroup,
  InputGroupAddon,
  InputGroupInput,
} from "@/components/ui/input-group";
import {
  PageActions,
  PageContentHeader,
  PageTitle,
} from "@/components/ui/page-layout";
import {
  Popover,
  PopoverContent,
  PopoverTrigger,
} from "@/components/ui/popover";
import { MobileDrawer } from "@/components/ui/mobile-drawer";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
} from "@/components/ui/select";
import { TabItem, Tabs, TabsList } from "@/components/ui/tabs";
import { modelServicesApi } from "@/features/model-services/api";
import { ProjectPicker } from "@/features/projects/project-picker";
import { sessionsApi } from "@/features/sessions/api";
import { date, number, sessionLink, status } from "@/features/sessions/display";
import { useNativePage } from "@/features/sessions/hooks/use-native-page";
import type { ConversationEvent, NativeCall } from "@/features/sessions/types";
import { useIcon } from "@/lib/icon-context";
import { useAgentDirectory } from "@/shared/hooks/use-agent-directory";
import { useBackendReadEpoch } from "@/shared/hooks/use-backend-read-epoch";
import { backendReadEpoch } from "@/shared/lib/backend-recovery";
import { DISPLAY_LOCALE, DISPLAY_TIME_ZONE } from "@/shared/lib/date-time";
import { parseReportedDate } from "@/shared/lib/reported-date";
import { EntityMark } from "@/shared/ui/entity-mark";
import { cn } from "@/lib/utils";
import type { ColumnDef } from "@tanstack/react-table";
import {
  useCallback,
  useDeferredValue,
  useEffect,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
} from "react";
import { observationApi } from "../api";
import {
  readInvocations,
  type Invocation,
  type InvocationKind,
  type InvocationSource,
} from "../invocation-log-data";
import { requestAgentName, requestStates } from "../request-display";
import type { RequestDetailResponse } from "../request-types";

const kindLabels: Record<InvocationKind, string> = {
  model: "MODEL",
  mcp: "MCP",
  skill: "SKILL",
  tool: "TOOL",
};
const inspectorWidth = 368;
const targetColumnLabel = "调用目标 (模型 · 供应商 / MCP / Skill / 工具)";
const clockOptions = {
  timeZone: DISPLAY_TIME_ZONE,
  hour: "2-digit",
  minute: "2-digit",
  second: "2-digit",
  hourCycle: "h23",
} satisfies Intl.DateTimeFormatOptions;
const callClock = new Intl.DateTimeFormat(DISPLAY_LOCALE, clockOptions);
const preciseCallClock = new Intl.DateTimeFormat(DISPLAY_LOCALE, {
  ...clockOptions,
  fractionalSecondDigits: 3,
});

function formatCallTime(value: string | null, precise: boolean) {
  const time = value && parseReportedDate(value);
  if (!time || value?.length === 10) return date(value);
  return (
    precise && value?.includes(".") ? preciseCallClock : callClock
  ).format(time);
}

function callTitle(call: NativeCall) {
  if (call.kind === "model") return call.model ?? call.name;
  if (call.kind === "mcp" && call.server)
    return `${call.server}.${call.toolName ?? call.name}`;
  return call.name;
}

function target(row: Invocation) {
  return "request" in row
    ? (row.request.model ?? "模型未知")
    : callTitle(row.call);
}

function targetProvider(row: Invocation) {
  if (row.kind !== "model") return null;
  return ("request" in row ? row.request.provider : row.call.provider) || null;
}

function timing(row: Invocation, firstOutputFirst = false) {
  const duration =
    "request" in row ? row.request.durationMs : row.call.durationMs;
  const firstOutput = "request" in row ? row.request.ttftMs : null;
  const values = firstOutputFirst
    ? [firstOutput, duration]
    : [duration, firstOutput];
  return values
    .map((value) => {
      if (value == null) return firstOutputFirst ? "未知" : "—";
      return value < 1000
        ? `${Math.round(value)}ms`
        : `${+(value / 1000).toFixed(2)}s`;
    })
    .join(" / ");
}

function invocationStatus(row: Invocation): {
  label: string;
  tone: BadgeStatus;
} {
  const record = "request" in row ? row.request : row.call;
  const value = record.status;
  const tone =
    "request" in row && ["waiting", "streaming"].includes(value)
      ? "info"
      : ["error", "failed", "missing_result", "timeout"].includes(value)
        ? "warning"
        : ["success", "recovered", "returned"].includes(value)
          ? "success"
          : "neutral";
  return {
    label: "request" in row ? (requestStates[value] ?? value) : status(value),
    tone,
  };
}

function LogColumnHeading({
  label,
  fullLabel,
  className,
}: {
  label: string;
  fullLabel?: string;
  className?: string;
}) {
  return (
    <span
      title={fullLabel}
      className={cn(
        "-mx-3 -my-2 block bg-surface-raised px-3 py-2 text-label font-medium text-fg-subtle",
        className,
      )}
    >
      {label}
    </span>
  );
}

function InvocationDetail({
  row,
  agent,
  project,
  canReadSessionCalls,
  returnHref,
  onFollowSession,
  onClose,
}: {
  row: Invocation;
  agent: string;
  project: string;
  canReadSessionCalls: boolean;
  returnHref?: string;
  onFollowSession: () => void;
  onClose?: () => void;
}) {
  const Close = useIcon("x");
  const epoch = useBackendReadEpoch();
  const [detail, setDetail] = useState<{
    epoch: symbol;
    request: PromiseSettledResult<RequestDetailResponse | undefined>;
    event: PromiseSettledResult<ConversationEvent | undefined>;
  }>();
  const source = "request" in row ? row.request : row.call;
  const request = "request" in row ? row.request : undefined;
  const link =
    request?.nativeLinks?.length === 1 ? request.nativeLinks[0] : null;
  const sessionId = source.sessionId ?? link?.sessionId;
  const requestId = request?.id;
  const anchor =
    "call" in row
      ? row.call.id
      : (request?.native?.eventId ??
        (link?.sessionId === sessionId ? link?.eventId : undefined));
  useEffect(() => {
    let alive = true;
    void Promise.allSettled([
      requestId ? observationApi.requestDetail(requestId) : undefined,
      canReadSessionCalls && sessionId && anchor
        ? sessionsApi
            .conversation(sessionId, undefined, anchor)
            .then((data) => data.items.find((event) => event.id === anchor))
        : undefined,
    ]).then(([request, event]) => {
      if (alive && epoch === backendReadEpoch())
        setDetail({ epoch, request, event });
    });
    return () => {
      alive = false;
    };
  }, [anchor, canReadSessionCalls, epoch, requestId, sessionId]);
  const current = detail?.epoch === epoch ? detail : undefined;
  const requestDetail =
    current?.request.status === "fulfilled" ? current.request.value : undefined;
  const event =
    canReadSessionCalls && current?.event.status === "fulfilled"
      ? current.event.value
      : undefined;
  const nativeSource = "call" in row ? row.call.toolSource : null;
  const usage = source.usage;
  const route = requestDetail?.routeTrace?.decisions.map((item) =>
    [
      item.path
        .map(({ service, model }) => `${service} / ${model}`)
        .join(" → "),
      item.reason,
    ]
      .filter(Boolean)
      .join(" · "),
  );
  const content =
    event &&
    [
      event.input && `输入\n${event.input}`,
      event.output && `输出\n${event.output}`,
      !event.output && event.text,
    ]
      .filter(Boolean)
      .join("\n\n");
  const routeError =
    current?.request.status === "rejected"
      ? String(current.request.reason)
      : requestDetail?.sourceError;
  const payloadState =
    anchor && !canReadSessionCalls
      ? "无权读取原生会话载荷"
      : !current
        ? "正在读取载荷…"
        : current.event.status === "rejected"
          ? `载荷暂不可用 · ${String(current.event.reason)}`
          : "来源未提供可读载荷";
  const failure = (
    "call" in row ? row.call.failure : row.request.native?.failure
  )?.message;
  const clientName = request?.client?.name ?? agent;
  const provider = targetProvider(row);
  const returnSearch = returnHref?.split("?")[1];

  return (
    <aside
      aria-label="调用详情"
      className="flex h-full min-h-0 flex-col space-y-3 overflow-y-auto p-3"
    >
      <div className="flex items-start justify-between gap-2">
        <div className="flex min-w-0 items-start gap-2">
          <Badge
            size="sm"
            className="shrink-0 font-mono"
            status={row.kind === "model" ? "info" : "neutral"}
          >
            {kindLabels[row.kind]}
          </Badge>
          <h2 className="min-w-0 text-body font-medium wrap-anywhere select-text">
            {target(row)}
          </h2>
        </div>
        <time
          className="shrink-0 font-mono text-label text-fg-subtle"
          dateTime={row.time ?? undefined}
          title={date(row.time, "full")}
        >
          {formatCallTime(row.time, true)}
        </time>
        {onClose && (
          <Button
            variant="ghost"
            size="xs"
            iconOnly
            aria-label="关闭调用详情"
            onClick={onClose}
          >
            <Close aria-hidden="true" />
          </Button>
        )}
      </div>
      <DetailList className="gap-0 bg-surface-raised">
        <DetailListItem>
          <DetailListLabel className="text-label text-fg-subtle">
            客户端
          </DetailListLabel>
          <DetailListValue className="inline-flex items-center justify-end gap-1.5 wrap-anywhere">
            <EntityMark kind="agent" name={clientName} size={14} />
            <span>{clientName}</span>
          </DetailListValue>
        </DetailListItem>
        <DetailListSeparator className="h-1" />
        <DetailListItem>
          <DetailListLabel className="text-label text-fg-subtle">
            所属项目
          </DetailListLabel>
          <DetailListValue className="wrap-anywhere font-mono">
            {project}
          </DetailListValue>
        </DetailListItem>
        <DetailListSeparator className="h-1" />
        <DetailListItem>
          <DetailListLabel className="text-label text-fg-subtle">
            首字 / 总耗时
          </DetailListLabel>
          <DetailListValue className="font-mono tabular-nums">
            {timing(row, true)}
          </DetailListValue>
        </DetailListItem>
      </DetailList>
      <div className="space-y-1">
        <h3 className="text-label text-fg-muted">路由决策与来源上下文</h3>
        <div className="space-y-1 rounded-lg border border-border bg-surface-base p-2.5 text-label">
          <span className="text-fg-subtle">
            {"request" in row
              ? row.request.source === "native"
                ? "原生会话记录"
                : "模型请求观测"
              : "原生会话调用"}
          </span>
          {route?.length && provider && (
            <p className="wrap-anywhere">{provider}</p>
          )}
          <p className="wrap-anywhere text-fg-default">
            {route?.length
              ? route.join("\n")
              : (nativeSource?.reason ??
                ("request" in row && row.request.provider
                  ? row.request.provider
                  : "路由决策来源未提供"))}
          </p>
          {routeError && (
            <p role="status" className="wrap-anywhere text-fg-muted">
              {routeError}
            </p>
          )}
        </div>
      </div>
      <div className="space-y-1">
        <h3 className="text-label text-fg-muted">载荷与计量指标</h3>
        <pre className="max-h-48 overflow-auto rounded-lg border border-border bg-surface-base p-2.5 font-mono text-label wrap-anywhere whitespace-pre-wrap text-fg-muted">
          {[
            content || payloadState,
            `入 ${number(usage?.inputTokens)} · 缓 ${number(usage?.cachedInputTokens)} · 出 ${number(usage?.outputTokens)} · 合计 ${number(usage?.totalTokens)} tok`,
            failure,
          ]
            .filter(Boolean)
            .join("\n")}
        </pre>
      </div>
      {requestId && request?.source !== "native" && (
        <Button size="sm" variant="tertiary" asChild>
          <a
            href={`#/requests/${encodeURIComponent(requestId)}${returnSearch ? `?${returnSearch}` : ""}`}
            data-workspace-resource
          >
            查看请求详情
          </a>
        </Button>
      )}
      {sessionId && canReadSessionCalls ? (
        <Button size="sm" variant="tertiary" asChild>
          <a
            href={`#${sessionLink(sessionId, { anchor, view: anchor ? "timeline" : undefined, returnTo: returnHref })}`}
            data-workspace-resource
            data-workspace-title={source.sessionTitle ?? undefined}
            onPointerDown={onFollowSession}
            onKeyDown={(event) => {
              if (event.key === "Enter") onFollowSession();
            }}
          >
            {anchor ? "在会话阅读器中定位轮次" : "在会话阅读器中打开会话"}
          </a>
        </Button>
      ) : (
        <p className="text-label text-fg-muted">
          {sessionId ? "无权读取关联会话" : "关联会话未知"}
        </p>
      )}
    </aside>
  );
}

export function UnifiedInvocationLog({
  agent,
  sessionId,
  sessionTitle,
  project,
  onClearScope,
  canReadSessionCalls,
  initialSource = "unified",
  returnHref,
  embedded = false,
}: {
  agent?: string;
  sessionId?: string;
  sessionTitle?: string;
  project?: string;
  onClearScope?: () => void;
  canReadSessionCalls: boolean;
  initialSource?: InvocationSource;
  returnHref?: string;
  embedded?: boolean;
}) {
  const { agentNames, agentProducts } = useAgentDirectory();
  const Search = useIcon("search");
  const More = useIcon("ellipsis");
  const Close = useIcon("x");
  const [agentFilter, setAgentFilter] = useState(agent ?? "all");
  const [projectFilter, setProjectFilter] = useState<string | null>(
    project ?? null,
  );
  const [kind, setKind] = useState<"all" | InvocationKind>("all");
  const [source, setSource] = useState<InvocationSource>(initialSource);
  const [search, setSearch] = useState("");
  const [inspectorOpen, setInspectorOpen] = useState(false);
  const [width, setWidth] = useState(0);
  const epoch = useBackendReadEpoch();
  const [selection, setSelection] = useState<{ id: string; epoch: symbol }>();
  const layoutRef = useRef<HTMLDivElement>(null);
  const tableRef = useRef<HTMLDivElement>(null);
  const triggerRef = useRef<HTMLElement | null>(null);
  const returnFocus = useRef(false);
  const [exporting, setExporting] = useState(false);
  const [notice, setNotice] = useState("");
  const deferredSearch = useDeferredValue(search.trim());

  useEffect(() => {
    const node = layoutRef.current;
    if (!node) return;
    const observer = new ResizeObserver(([entry]) => {
      if (entry.contentRect.width > 0) setWidth(entry.contentRect.width);
    });
    observer.observe(node);
    return () => observer.disconnect();
  }, []);
  const wide = width >= 960;

  const queryKey = JSON.stringify([
    agentFilter,
    sessionId,
    projectFilter,
    kind,
    source,
    deferredSearch,
    canReadSessionCalls,
  ]);
  const loader = useCallback(
    (cursor?: string) =>
      readInvocations(
        {
          agent: agentFilter === "all" ? undefined : agentFilter,
          session: sessionId,
          project: projectFilter ?? undefined,
          search: deferredSearch || undefined,
          kind,
          source,
          readNative: canReadSessionCalls,
        },
        cursor,
      ),
    [
      agentFilter,
      sessionId,
      projectFilter,
      deferredSearch,
      kind,
      source,
      canReadSessionCalls,
    ],
  );
  const page = useNativePage(queryKey, loader, "page");
  const items = page.data?.items ?? [];
  const selected =
    selection?.epoch === epoch
      ? items.find(({ id }) => id === selection.id)
      : undefined;
  const selectedId = selected?.id;
  const showInspector = Boolean(inspectorOpen && selected);
  const tableWidth =
    (width || 960) - (wide && showInspector ? inspectorWidth + 1 : 0);
  const showContext = tableWidth >= 560;
  const fullColumns = tableWidth >= 780;
  const rowNode = useCallback(
    (id: string) =>
      tableRef.current
        ?.querySelector(`[data-invocation-id="${CSS.escape(id)}"]`)
        ?.closest("tr") ?? null,
    [],
  );
  useLayoutEffect(() => {
    if (!returnFocus.current || !selectedId) return;
    returnFocus.current = false;
    if (!wide) setInspectorOpen(false);
    rowNode(selectedId)?.focus();
  }, [rowNode, selectedId, wide]);
  useLayoutEffect(() => {
    if (selection && !selectedId && page.data && !page.loading) {
      setSelection(undefined);
      setInspectorOpen(false);
    }
  }, [selection, selectedId, page.data, page.loading]);
  const closeInspector = () => {
    setInspectorOpen(false);
    if (wide && selectedId) rowNode(selectedId)?.focus({ preventScroll: true });
  };
  const model = kind === "model" && items.find((row) => "request" in row);
  const localAgents = agentProducts.filter((product) => !product.sourceId);

  async function exportCsv() {
    if (!model || !("request" in model) || exporting) return;
    setExporting(true);
    setNotice("");
    try {
      const result = await observationApi.exportRequests(model.snapshot);
      if (result.status === "saved")
        setNotice(`已导出 ${number(result.count)} 条记录`);
    } catch (reason) {
      setNotice(reason instanceof Error ? reason.message : String(reason));
    } finally {
      setExporting(false);
    }
  }

  const columns = useMemo<ColumnDef<Invocation>[]>(() => {
    const timeWidth = fullColumns ? 124 : 96;
    const kindWidth = fullColumns ? 72 : 68;
    const contextWidth = fullColumns ? 172 : 140;
    const timingWidth = 100;
    const statusWidth = 116;
    const targetWidth = Math.max(
      96,
      tableWidth +
        22 -
        timeWidth -
        kindWidth -
        statusWidth -
        (showContext ? contextWidth + timingWidth : 0),
    );
    return [
      {
        id: "time",
        header: () => <LogColumnHeading label="时间" className="ps-6" />,
        size: timeWidth,
        cell: ({ row }) => (
          <span
            className="block ps-3 font-mono text-label whitespace-nowrap text-fg-subtle tabular-nums"
            title={date(row.original.time, "full")}
          >
            {formatCallTime(row.original.time, fullColumns)}
          </span>
        ),
      },
      {
        id: "kind",
        header: () => <LogColumnHeading label="类型" />,
        size: kindWidth,
        cell: ({ row: { original } }) => (
          <Badge
            size="sm"
            className="font-mono"
            status={original.kind === "model" ? "info" : "neutral"}
          >
            {kindLabels[original.kind]}
          </Badge>
        ),
      },
      {
        id: "context",
        header: () => <LogColumnHeading label="Agent · 项目" />,
        size: contextWidth,
        cell: ({ row: { original } }) => {
          const item = "request" in original ? original.request : original.call;
          const agent = requestAgentName(item, agentNames);
          const agentLabel = agent.replace(/ · 客户端来源未知$/, "");
          const project = item.projectName ?? "项目未知";
          return (
            <span
              className="flex min-w-0 items-center gap-1.5 text-label"
              style={{ maxWidth: contextWidth - 24 }}
              title={`${agent} /${project}`}
            >
              <EntityMark kind="agent" name={agent} size={14} />
              <span className="max-w-2/3 shrink-0 truncate">{agentLabel}</span>
              <span className="min-w-0 truncate font-mono text-fg-subtle">
                /{project}
              </span>
            </span>
          );
        },
      },
      {
        id: "target",
        header: () => (
          <LogColumnHeading
            label={targetWidth >= 264 ? targetColumnLabel : "调用目标"}
            fullLabel={targetColumnLabel}
          />
        ),
        size: targetWidth,
        cell: ({ row: { original } }) => {
          const name = target(original);
          const provider = targetProvider(original);
          const label = provider ? `${name} · ${provider}` : name;
          return (
            <div
              className="flex min-w-0 items-center gap-1.5"
              data-invocation-id={original.id}
              style={{ maxWidth: targetWidth - 24 }}
            >
              <EntityMark kind={original.kind} name={name} size={14} />
              {provider && fullColumns && (
                <EntityMark kind="vendor" name={provider} size={13} />
              )}
              <span
                className="min-w-0 truncate font-mono text-label"
                title={label}
              >
                {label}
              </span>
            </div>
          );
        },
      },
      {
        id: "timing",
        header: () => (
          <LogColumnHeading label="耗时 / TTFT" className="text-right" />
        ),
        size: timingWidth,
        cell: ({ row }) => {
          const label = timing(row.original);
          return (
            <span
              className="block truncate text-right font-mono text-label tabular-nums"
              style={{ maxWidth: timingWidth - 24 }}
              title={label}
            >
              {label}
            </span>
          );
        },
      },
      {
        id: "status",
        header: () => (
          <LogColumnHeading label="状态" className="pe-6 text-right" />
        ),
        size: statusWidth,
        cell: ({ row }) => {
          const value = invocationStatus(row.original);
          return (
            <div
              className="flex justify-end pe-3"
              style={{ maxWidth: statusWidth - 24 }}
            >
              <Badge size="sm" status={value.tone} title={value.label}>
                <span className="min-w-0 truncate">{value.label}</span>
              </Badge>
            </div>
          );
        },
      },
    ];
  }, [agentNames, fullColumns, showContext, tableWidth]);
  const { table } = useDataTable({
    data: items,
    columns,
    getRowId: (row) => row.id,
    manualPagination: true,
    enableRowSelection: false,
    enableSorting: false,
    enableHiding: false,
    state: { columnVisibility: { context: showContext, timing: showContext } },
  });
  const selectedSource =
    selected && ("request" in selected ? selected.request : selected.call);

  const tableSection = (
    <div
      ref={tableRef}
      className="min-h-0 min-w-0 flex-1 overflow-y-auto overscroll-contain"
    >
      {/* Let the workspace own the visible frame while keeping DataTable's row and scroll behavior. */}
      <div className="overflow-hidden" data-invocation-table-viewport>
        <DataTable
          className="relative -mx-3 -my-px w-auto"
          table={table}
          role="region"
          aria-label="调用日志表"
          data-workspace-row-preview
          activeRowId={selectedId}
          onRowActivate={({ original }) => {
            triggerRef.current = rowNode(original.id);
            setSelection({ id: original.id, epoch });
            setInspectorOpen(true);
          }}
          showPagination={false}
          isLoading={page.loading && !page.data}
          loadingMessage="正在读取调用日志"
          emptyMessage={
            page.error
              ? "调用日志暂不可用"
              : source === "native" && !canReadSessionCalls
                ? "原生调用来源不可读取"
                : page.data?.coverage === "partial"
                  ? "尚未读取到匹配记录"
                  : "暂无匹配的调用记录"
          }
        />
      </div>
      {(page.previousCursors.length > 0 || page.data?.nextCursor) && (
        <div className="flex justify-end gap-2 px-3.5 py-2">
          <Button
            variant="tertiary"
            size="sm"
            disabled={!page.previousCursors.length || page.loading}
            onClick={() => void page.loadPrevious()}
          >
            上一页
          </Button>
          <Button
            variant="tertiary"
            size="sm"
            disabled={!page.data?.nextCursor || page.loading}
            onClick={() => void page.loadMore()}
          >
            下一页
          </Button>
        </div>
      )}
    </div>
  );

  const detailNode =
    showInspector && selected && selectedSource ? (
      <InvocationDetail
        key={selected.id}
        row={selected}
        agent={requestAgentName(selectedSource, agentNames)}
        project={selectedSource.projectName ?? "项目未知"}
        canReadSessionCalls={canReadSessionCalls}
        returnHref={returnHref}
        onFollowSession={() => {
          returnFocus.current = true;
        }}
        onClose={wide ? undefined : closeInspector}
      />
    ) : null;
  const scopeRow = items[0];
  const scopeTitle = sessionId
    ? (sessionTitle ??
      (scopeRow &&
        ("request" in scopeRow
          ? scopeRow.request.sessionTitle
          : scopeRow.call.sessionTitle)) ??
      sessionId)
    : undefined;

  return (
    <section
      className="flex min-h-0 min-w-0 flex-1 flex-col"
      aria-label={embedded ? "会话调用记录" : undefined}
    >
      <PageContentHeader className="gap-x-3 px-3.5 py-1.5">
        <div className="flex min-w-0 flex-wrap items-center gap-x-3 gap-y-1.5">
          <PageTitle>{embedded ? "调用记录" : "请求与调用日志"}</PageTitle>
          <Tabs
            value={kind}
            onValueChange={(value) => setKind(value as typeof kind)}
            variant="segment"
            color="default"
          >
            <TabsList
              aria-label="调用类型筛选"
              className="m-0 max-w-full rounded-lg bg-surface-raised p-0.5"
            >
              <TabItem value="all" label="全部记录" />
              <TabItem value="model" label="模型请求" />
              <TabItem
                value="mcp"
                label="MCP 调用"
                disabled={!canReadSessionCalls}
              />
              <TabItem
                value="skill"
                label="Skill"
                disabled={!canReadSessionCalls}
              />
              <TabItem
                value="tool"
                label="工具执行"
                disabled={!canReadSessionCalls}
              />
            </TabsList>
          </Tabs>
        </div>
        <PageActions>
          <Button
            size="sm"
            variant="secondary"
            disabled={!model || exporting}
            loading={exporting}
            title="模型请求支持按当前筛选导出"
            onClick={() => void exportCsv()}
          >
            导出 CSV
          </Button>
          {wide && selected && (
            <Button
              size="sm"
              variant="tertiary"
              aria-expanded={showInspector}
              onClick={
                showInspector ? closeInspector : () => setInspectorOpen(true)
              }
            >
              {showInspector ? "收起详情栏" : "展开详情栏"}
            </Button>
          )}
          {!embedded && (
            <Popover>
              <PopoverTrigger
                render={
                  <Button
                    size="sm"
                    variant="ghost"
                    iconOnly
                    aria-label="其他日志视图"
                  >
                    <More aria-hidden="true" />
                  </Button>
                }
              />
              <PopoverContent className="flex flex-col items-start gap-1">
                <Button variant="ghost" size="sm" asChild>
                  <a href="#/requests?range=all">模型请求对账</a>
                </Button>
                <Button variant="ghost" size="sm" asChild>
                  <a href="#/mcp">MCP 工具目录</a>
                </Button>
                <Button variant="ghost" size="sm" asChild>
                  <a href="#/requests?tab=trends">趋势与热力图</a>
                </Button>
              </PopoverContent>
            </Popover>
          )}
        </PageActions>
      </PageContentHeader>

      <div className="flex min-w-0 shrink-0 flex-wrap items-center justify-between gap-2 border-b border-border-subtle bg-surface-floating px-3.5 py-1.5">
        <div className="flex min-w-0 flex-wrap items-center gap-1.5">
          <InputGroup size="sm" className="w-52 max-w-full">
            <InputGroupAddon>
              <Search />
            </InputGroupAddon>
            <InputGroupInput
              value={search}
              onChange={(event) => setSearch(event.target.value)}
              placeholder="搜索模型、MCP 服务、Skill 或命令…"
              aria-label="搜索调用日志"
              maxLength={300}
            />
          </InputGroup>
          <Select
            size="sm"
            value={source}
            onValueChange={(value) => {
              if (
                value === "unified" ||
                value === "native" ||
                value === "gateway"
              )
                setSource(value);
            }}
          >
            <SelectTrigger aria-label="调用来源" className="min-w-24" />
            <SelectContent>
              <SelectItem value="unified">全部来源</SelectItem>
              <SelectItem value="native">原生</SelectItem>
              <SelectItem value="gateway">网关</SelectItem>
            </SelectContent>
          </Select>
          <Select size="sm" value={agentFilter} onValueChange={setAgentFilter}>
            <SelectTrigger
              aria-label="调用日志 Agent"
              className="min-w-28 max-w-40"
            />
            <SelectContent>
              <SelectItem value="all">全部 Agents</SelectItem>
              {localAgents.map((item) => (
                <SelectItem key={item.id} value={item.id}>
                  {item.name}
                </SelectItem>
              ))}
              {agentFilter !== "all" &&
                !localAgents.some((item) => item.id === agentFilter) && (
                  <SelectItem value={agentFilter}>
                    {agentNames[agentFilter] ?? agentFilter}
                  </SelectItem>
                )}
            </SelectContent>
          </Select>
          <ProjectPicker
            value={projectFilter}
            onChange={setProjectFilter}
            filterLabel="调用日志项目"
            loadRoutingProjects={modelServicesApi.routingProjects}
          />
          {scopeTitle && onClearScope && (
            <Button
              size="sm"
              variant="tertiary"
              trailingIcon={Close}
              className="min-w-0 max-w-full sm:max-w-64"
              aria-label={`移除会话筛选 · ${scopeTitle}`}
              title={scopeTitle}
              onClick={onClearScope}
            >
              <span className="truncate">会话 · {scopeTitle}</span>
            </Button>
          )}
        </div>
        <div
          role="status"
          className="ml-auto flex flex-wrap items-center justify-end gap-x-2 text-label text-fg-subtle"
        >
          <span className="font-mono whitespace-nowrap tabular-nums">
            {page.data
              ? `${page.data.coverage === "partial" ? "已读取" : "共"} ${number(page.data.total)} 条记录`
              : page.loading
                ? "正在读取记录…"
                : "记录数未知"}
          </span>
          {page.data?.coverage === "partial" && (
            <span>部分来源尚未完成核查</span>
          )}
        </div>
      </div>

      {(notice || page.error) && (
        <div className="shrink-0 space-y-1 border-b border-border-subtle px-3.5 py-1.5">
          {notice && (
            <p role="status" className="text-label text-fg-muted">
              {notice}
            </p>
          )}
          {page.error && (
            <p
              role="alert"
              className="flex flex-wrap items-center gap-2 text-label text-fg-muted"
            >
              调用日志读取失败 · {page.error}
              <Button
                size="xs"
                variant="tertiary"
                onClick={() => void page.reload()}
              >
                重新读取
              </Button>
            </p>
          )}
        </div>
      )}

      <div
        ref={layoutRef}
        className="flex min-h-0 min-w-0 flex-1 overflow-hidden"
      >
        {tableSection}
        {wide ? (
          detailNode && (
            <div
              data-invocation-inspector
              className="min-h-0 shrink-0 border-s border-border bg-surface-floating"
              style={{ width: inspectorWidth + 1 }}
            >
              {detailNode}
            </div>
          )
        ) : (
          <MobileDrawer
            open={Boolean(detailNode)}
            onClose={closeInspector}
            triggerRef={triggerRef}
            side="end"
            ariaLabel="调用详情"
            panelClassName="w-96 max-w-full overflow-hidden p-0"
          >
            {detailNode}
          </MobileDrawer>
        )}
      </div>
    </section>
  );
}
