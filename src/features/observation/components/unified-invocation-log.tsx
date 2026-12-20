import { Badge } from "@/components/ui/badge";
import type { BadgeStatus } from "@/components/ui/badge-colors";
import { Button } from "@/components/ui/button";
import {
  Combobox,
  ComboboxContent,
  ComboboxEmpty,
  ComboboxInput,
  ComboboxItem,
  ComboboxList,
} from "@/components/ui/combobox";
import { DataTable, useDataTable } from "@/shared/ui/data-table";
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
import { MobileDrawer } from "@/components/ui/mobile-drawer";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
} from "@/components/ui/select";
import { TabItem, Tabs, TabsList } from "@/components/ui/tabs";
import { isListedAgent } from "@/features/agents/bundled-source";
import { sourceProvides } from "@/features/domain/published-sources";
import { ExtensionSlot } from "@/features/plugins/extension-slot";
import { providerCosts } from "@/features/providers/usage-display";
import { sessionsApi } from "@/features/sessions/api";
import { SessionProjectFilter } from "@/features/sessions/components/session-project-filter";
import { date, number, sessionLink, status } from "@/features/sessions/display";
import { useNativePage } from "@/features/sessions/hooks/use-native-page";
import type { ConversationEvent, NativeCall } from "@/features/sessions/types";
import { useIcon } from "@/lib/icon-context";
import { useAgentDirectory } from "@/shared/hooks/use-agent-directory";
import { useBackendReadEpoch } from "@/shared/hooks/use-backend-read-epoch";
import { backendReadEpoch } from "@/shared/lib/backend-recovery";
import { DISPLAY_LOCALE, DISPLAY_TIME_ZONE } from "@/shared/lib/date-time";
import { compactNumber } from "@/shared/lib/format";
import { parseReportedDate } from "@/shared/lib/reported-date";
import { formatCacheRatio, usageCacheRatio } from "@/shared/lib/usage-metrics";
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
  type ReactNode,
} from "react";
import { observationApi } from "../api";
import {
  readInvocations,
  type Invocation,
  type InvocationKind,
  type InvocationPage,
  type InvocationRange,
  type InvocationSource,
} from "../invocation-log-data";
import {
  requestAgentName,
  requestIssues,
  requestStates,
} from "../request-display";
import { RequestDetail } from "./request-detail";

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
  canReadMcp,
  returnHref,
  onFollowSession,
  onClose,
}: {
  row: Extract<Invocation, { call: NativeCall }>;
  agent: string;
  project: string;
  canReadSessionCalls: boolean;
  canReadMcp: boolean;
  returnHref?: string;
  onFollowSession: () => void;
  onClose?: () => void;
}) {
  const Close = useIcon("x");
  const epoch = useBackendReadEpoch();
  const [detail, setDetail] = useState<{
    epoch: symbol;
    event: PromiseSettledResult<ConversationEvent | undefined>;
  }>();
  const source = row.call;
  const sessionId = source.sessionId;
  const anchor = source.id;
  useEffect(() => {
    let alive = true;
    void Promise.allSettled([
      canReadSessionCalls && sessionId && anchor
        ? sessionsApi
            .conversation(sessionId, undefined, anchor)
            .then((data) => data.items.find((event) => event.id === anchor))
        : undefined,
    ]).then(([event]) => {
      if (alive && epoch === backendReadEpoch()) setDetail({ epoch, event });
    });
    return () => {
      alive = false;
    };
  }, [anchor, canReadSessionCalls, epoch, sessionId]);
  const current = detail?.epoch === epoch ? detail : undefined;
  const event =
    canReadSessionCalls && current?.event.status === "fulfilled"
      ? current.event.value
      : undefined;
  const nativeSource = row.call.toolSource;
  const usage = source.usage;
  const content =
    event &&
    [
      event.input && `输入\n${event.input}`,
      event.output && `输出\n${event.output}`,
      !event.output && event.text,
    ]
      .filter(Boolean)
      .join("\n\n");
  const payloadState =
    anchor && !canReadSessionCalls
      ? "无权读取原生会话载荷"
      : !current
        ? "正在读取载荷…"
        : current.event.status === "rejected"
          ? `载荷暂不可用 · ${String(current.event.reason)}`
          : "来源未提供可读载荷";
  const failure = row.call.failure?.message;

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
            <EntityMark kind="agent" name={agent} size={14} />
            <span>{agent}</span>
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
        <h3 className="text-label text-fg-muted">调用来源</h3>
        <div className="space-y-1 rounded-lg border border-border bg-surface-base p-2.5 text-label">
          <span className="text-fg-subtle">原生会话调用</span>
          {nativeSource?.reason && (
            <p className="wrap-anywhere text-fg-default">
              {nativeSource.reason}
            </p>
          )}
        </div>
      </div>
      <div className="space-y-1">
        <h3 className="text-label text-fg-muted">载荷与计量指标</h3>
        <pre className="max-h-48 overflow-auto rounded-lg border border-border bg-surface-base p-2.5 font-mono text-label wrap-anywhere whitespace-pre-wrap text-fg-muted">
          {[
            content || payloadState,
            `入 ${number(usage?.inputTokens)} · 缓读 ${number(usage?.cachedInputTokens)}（${formatCacheRatio(usageCacheRatio(usage))}）· 缓写 ${number(usage?.cacheWriteInputTokens)} · 出 ${number(usage?.outputTokens)} · 合计 ${number(usage?.totalTokens)} tok`,
            failure,
          ]
            .filter(Boolean)
            .join("\n")}
        </pre>
      </div>
      <div className="flex flex-wrap gap-2">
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
        {row.kind === "mcp" && canReadMcp && (
          <Button size="sm" variant="ghost" asChild>
            <a href="#/mcp">查看 MCP 工具目录</a>
          </Button>
        )}
      </div>
    </aside>
  );
}

export function UnifiedInvocationLog({
  kind: controlledKind,
  agent,
  sessionId,
  sessionTitle,
  project,
  range: controlledRange,
  start,
  end,
  result,
  provider,
  model,
  issue,
  client,
  clientScope,
  search: controlledSearch,
  onFilterChange,
  onClearScope,
  canReadSessionCalls,
  canReadMcp = false,
  initialSource = "unified",
  returnHref,
  embedded = false,
  renderHeader,
}: {
  kind?: "all" | InvocationKind;
  agent?: string;
  sessionId?: string;
  sessionTitle?: string;
  project?: string;
  range?: InvocationRange;
  start?: string;
  end?: string;
  result?: string;
  provider?: string;
  model?: string;
  issue?: string;
  client?: string;
  clientScope?: "local" | "lan";
  search?: string;
  onFilterChange?: (patch: Record<string, string | undefined>) => void;
  onClearScope?: () => void;
  canReadSessionCalls: boolean;
  canReadMcp?: boolean;
  initialSource?: InvocationSource;
  returnHref?: string;
  embedded?: boolean;
  renderHeader?: (actions: ReactNode) => ReactNode;
}) {
  const { agentNames, agentProducts } = useAgentDirectory();
  const Search = useIcon("search");
  const Close = useIcon("x");
  const [localAgent, setLocalAgent] = useState(agent ?? "all");
  const [localProject, setLocalProject] = useState<string | null>(
    project ?? null,
  );
  const [localKind, setLocalKind] = useState<"all" | InvocationKind>(
    controlledKind ?? "all",
  );
  const [localSource, setLocalSource] =
    useState<InvocationSource>(initialSource);
  const [localRange, setLocalRange] = useState<InvocationRange>(
    controlledRange ?? "all",
  );
  const [localResult, setLocalResult] = useState(result ?? "all");
  const [localProvider, setLocalProvider] = useState(provider);
  const [searchInput, setSearchInput] = useState<{
    source: string;
    value: string;
  }>({ source: controlledSearch ?? "", value: controlledSearch ?? "" });
  const [inspectorOpen, setInspectorOpen] = useState(false);
  const [width, setWidth] = useState(0);
  const epoch = useBackendReadEpoch();
  const [selection, setSelection] = useState<{ id: string; epoch: symbol }>();
  const layoutRef = useRef<HTMLDivElement>(null);
  const tableRef = useRef<HTMLDivElement>(null);
  const triggerRef = useRef<HTMLElement | null>(null);
  const returnFocus = useRef(false);
  const [exportState, setExportState] = useState<{
    running: boolean;
    message: string;
    error: boolean;
  }>({ running: false, message: "", error: false });

  const synced = Boolean(onFilterChange);
  const kind = synced ? (controlledKind ?? "all") : localKind;
  const source = synced ? initialSource : localSource;
  const range = synced ? (controlledRange ?? "all") : localRange;
  const resultFilter = synced ? (result ?? "all") : localResult;
  const providerFilter = synced ? provider : localProvider;
  const agentFilter = synced ? (agent ?? "all") : localAgent;
  const externalAgent = agentProducts.some(
    (item) => item.id === agentFilter && item.sourceId,
  );
  // External response facts are queried through the model dashboard.
  // The separate native tool log only accepts built-in client IDs.
  const queryKind = externalAgent && kind === "all" ? "model" : kind;
  const projectFilter = synced ? (project ?? null) : localProject;
  const search =
    searchInput.source === (controlledSearch ?? "")
      ? searchInput.value
      : (controlledSearch ?? "");
  const deferredSearch = useDeferredValue(search.trim());

  const setKind = (next: "all" | InvocationKind) => {
    const clearProvider = next !== "all" && next !== "model";
    if (onFilterChange)
      onFilterChange({
        kind: next === "all" ? undefined : next,
        ...(clearProvider ? { provider: undefined } : {}),
        ...(clearProvider && externalAgent ? { agent: undefined } : {}),
      });
    else {
      setLocalKind(next);
      if (clearProvider) setLocalProvider(undefined);
      if (clearProvider && externalAgent) setLocalAgent("all");
    }
  };
  const setSource = (next: InvocationSource) => {
    const clearAgent =
      externalAgent && (next === "gateway" || next === "linked");
    if (onFilterChange)
      onFilterChange({
        source: next === "unified" ? undefined : next,
        ...(clearAgent ? { agent: undefined } : {}),
      });
    else {
      setLocalSource(next);
      if (clearAgent) setLocalAgent("all");
    }
  };
  const setRange = (next: InvocationRange) => {
    if (onFilterChange)
      onFilterChange({
        range: next === "all" ? undefined : next,
        start: next === "custom" ? start : undefined,
        end: next === "custom" ? end : undefined,
      });
    else setLocalRange(next);
  };
  const setResultFilter = (next: string) => {
    if (onFilterChange)
      onFilterChange({ result: next === "all" ? undefined : next });
    else setLocalResult(next);
  };
  const setAgentFilter = (next: string) => {
    if (onFilterChange)
      onFilterChange({ agent: next === "all" ? undefined : next });
    else setLocalAgent(next);
  };
  const setProjectFilter = useCallback(
    (next: string | null) => {
      if (onFilterChange) onFilterChange({ project: next ?? undefined });
      else setLocalProject(next);
    },
    [onFilterChange],
  );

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
    queryKind,
    source,
    range,
    start,
    end,
    resultFilter,
    providerFilter,
    model,
    issue,
    client,
    clientScope,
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
          kind: queryKind,
          source,
          range,
          start,
          end,
          result: resultFilter === "all" ? undefined : resultFilter,
          provider: providerFilter,
          model,
          issue,
          client,
          clientScope,
          readNative: canReadSessionCalls,
        },
        cursor,
      ),
    [
      agentFilter,
      sessionId,
      projectFilter,
      deferredSearch,
      queryKind,
      source,
      range,
      start,
      end,
      resultFilter,
      providerFilter,
      model,
      issue,
      client,
      clientScope,
      canReadSessionCalls,
    ],
  );
  const page = useNativePage(queryKey, loader, "page");
  const pageData = page.data as InvocationPage | null;
  const providerOptions = [
    { id: "", label: "全部供应商" },
    ...(pageData?.providers ?? []),
  ];
  if (
    providerFilter &&
    !providerOptions.some(({ id }) => id === providerFilter)
  )
    providerOptions.push({ id: providerFilter, label: providerFilter });
  const providerLabel = providerOptions.find(
    ({ id }) => id === providerFilter,
  )?.label;
  const modelSummary = pageData?.summary;
  const items = pageData?.items ?? [];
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
    if (selection && !selectedId && pageData && !page.loading) {
      setSelection(undefined);
      setInspectorOpen(false);
    }
  }, [selection, selectedId, pageData, page.loading]);
  const closeInspector = () => {
    setInspectorOpen(false);
    if (wide && selectedId) rowNode(selectedId)?.focus({ preventScroll: true });
  };
  const firstModelRow = items.find(
    (row): row is Extract<Invocation, { request: unknown }> => "request" in row,
  );
  const exportSnapshot = pageData?.modelSnapshot ?? firstModelRow?.snapshot;
  const exportUnit =
    source === "unified"
      ? "观测记录"
      : source === "native"
        ? "模型响应记录"
        : "请求";
  const localAgents = agentProducts.filter(
    (product) =>
      !product.sourceId ||
      (canReadSessionCalls &&
        (kind === "all" || kind === "model") &&
        (source === "unified" || source === "native") &&
        "connected" in product &&
        product.connected === true &&
        isListedAgent(product) &&
        sourceProvides(product, "requests")),
  );

  async function exportCsv() {
    if (!exportSnapshot || exportState.running) return;
    setExportState({ running: true, message: "", error: false });
    try {
      const result = await observationApi.exportRequests(exportSnapshot);
      setExportState({
        running: false,
        error: false,
        message:
          result.status === "saved"
            ? result.fileName
              ? `已导出 ${number(result.count)} 条${exportUnit}至 ${result.fileName}`
              : `已导出 ${number(result.count)} 条${exportUnit}`
            : "已取消导出",
      });
    } catch (reason) {
      setExportState({
        running: false,
        error: true,
        message: reason instanceof Error ? reason.message : String(reason),
      });
    }
  }

  const columns = useMemo<ColumnDef<Invocation>[]>(() => {
    const timeWidth = fullColumns ? 124 : 96;
    const kindWidth = fullColumns ? 72 : 68;
    const contextWidth = fullColumns ? 172 : 140;
    const usageWidth = 124;
    const timingWidth = 100;
    const statusWidth = 116;
    const targetWidth = Math.max(
      96,
      tableWidth +
        22 -
        timeWidth -
        kindWidth -
        statusWidth -
        (showContext ? contextWidth + timingWidth : 0) -
        (fullColumns ? usageWidth : 0),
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
          const agentName = requestAgentName(item, agentNames);
          const agentLabel = agentName.replace(/ · 客户端来源未知$/, "");
          const projectName = item.projectName ?? "项目未知";
          const projectId = item.projectId;
          return (
            <span
              className="flex min-w-0 items-center gap-1.5 text-label"
              style={{ maxWidth: contextWidth - 24 }}
              title={`${agentName} /${projectName}`}
            >
              <EntityMark kind="agent" name={agentName} size={14} />
              <span className="max-w-2/3 shrink-0 truncate">{agentLabel}</span>
              {!embedded &&
              canReadSessionCalls &&
              projectId &&
              item.projectName ? (
                <button
                  type="button"
                  className="min-w-0 cursor-pointer truncate rounded-sm font-mono text-fg-muted underline-offset-2 hover:text-fg-brand hover:underline focus-visible:outline-none focus-visible:ring-1 focus-visible:ring-focus-ring"
                  aria-label={`按项目筛选 ${projectName}`}
                  title={`仅查看项目 ${projectName} 的调用`}
                  onClick={() => setProjectFilter(projectId)}
                >
                  /{projectName}
                </button>
              ) : (
                <span className="min-w-0 truncate font-mono text-fg-subtle">
                  /{projectName}
                </span>
              )}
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
          const providerName = targetProvider(original);
          const label = providerName ? `${name} · ${providerName}` : name;
          return (
            <div
              className="flex min-w-0 items-center gap-1.5"
              data-invocation-id={original.id}
              data-request-id={
                "request" in original ? original.request.id : undefined
              }
              style={{ maxWidth: targetWidth - 24 }}
            >
              <EntityMark kind={original.kind} name={name} size={14} />
              {providerName && fullColumns && (
                <EntityMark kind="vendor" name={providerName} size={13} />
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
        id: "usage",
        header: () => (
          <LogColumnHeading label="Token / 缓存" className="text-right" />
        ),
        size: usageWidth,
        cell: ({ row: { original } }) => {
          const item = "request" in original ? original.request : original.call;
          const usage = item.usage;
          if (
            !usage ||
            (usage.totalTokens == null && usage.inputTokens == null)
          )
            return (
              <span className="block text-right font-mono text-label text-fg-subtle">
                —
              </span>
            );
          const ratio = usageCacheRatio(usage);
          const summary =
            ratio != null
              ? `${compactNumber(usage.totalTokens)} · ${formatCacheRatio(ratio)}`
              : compactNumber(usage.totalTokens);
          const costTip =
            "request" in original
              ? ` · 费用 ${providerCosts(original.request.cost, true)}`
              : "";
          const tip = `总计 ${number(usage.totalTokens)} tok · 缓存命中率 ${formatCacheRatio(ratio)} · 缓读 ${number(usage.cachedInputTokens)} · 缓写 ${number(usage.cacheWriteInputTokens)}${costTip}`;
          return (
            <span
              className="block truncate text-right font-mono text-label tabular-nums text-fg-muted"
              style={{ maxWidth: usageWidth - 24 }}
              title={tip}
            >
              {summary}
            </span>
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
  }, [
    agentNames,
    canReadSessionCalls,
    embedded,
    fullColumns,
    setProjectFilter,
    showContext,
    tableWidth,
  ]);
  const { table } = useDataTable({
    data: items,
    columns,
    getRowId: (row) => row.id,
    manualPagination: true,
    enableRowSelection: false,
    enableSorting: false,
    enableHiding: false,
    state: {
      columnVisibility: {
        context: showContext,
        usage: fullColumns,
        timing: showContext,
      },
    },
  });
  const selectedSource =
    selected && ("request" in selected ? selected.request : selected.call);

  const nonModelBlockedBySource =
    kind !== "all" &&
    kind !== "model" &&
    (source === "gateway" || source === "linked");

  const emptyMessage = page.error
    ? "调用日志暂不可用"
    : nonModelBlockedBySource
      ? "网关与精确关联来源不包含 MCP / Skill / 工具记录，可切换至全部来源或原生"
      : source === "linked"
        ? "当前范围没有按响应 ID 精确匹配的记录"
        : source === "native" && !canReadSessionCalls
          ? "原生调用来源不可读取"
          : pageData?.coverage === "partial"
            ? "尚未读取到匹配记录"
            : "暂无匹配的调用记录";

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
          isLoading={page.loading && !pageData}
          loadingMessage="正在读取调用日志"
          emptyMessage={emptyMessage}
        />
      </div>
      {nonModelBlockedBySource && !page.loading && (
        <div className="flex justify-center px-3.5 py-2">
          <Button
            size="sm"
            variant="tertiary"
            onClick={() => setSource("unified")}
          >
            切换至全部来源
          </Button>
        </div>
      )}
      {source === "linked" && items.length === 0 && !page.loading && (
        <div className="flex justify-center gap-2 px-3.5 py-2">
          <Button
            size="sm"
            variant="ghost"
            onClick={() => setSource("gateway")}
          >
            查看网关请求
          </Button>
          {canReadSessionCalls && (
            <Button
              size="sm"
              variant="ghost"
              onClick={() => setSource("native")}
            >
              查看原生响应
            </Button>
          )}
        </div>
      )}
      {(page.previousCursors.length > 0 || pageData?.nextCursor) && (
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
            disabled={!pageData?.nextCursor || page.loading}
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
      "request" in selected ? (
        <aside
          aria-label="调用详情"
          key={selected.id}
          className="h-full min-h-0 min-w-0 overflow-hidden"
        >
          <RequestDetail
            id={selected.request.id}
            initial={selected.request}
            compact
            returnSearch={returnHref?.split("?")[1] ?? ""}
            canReadSessionCalls={canReadSessionCalls}
            onFollow={() => {
              returnFocus.current = true;
            }}
            onClose={closeInspector}
          />
        </aside>
      ) : (
        <InvocationDetail
          key={selected.id}
          row={selected}
          agent={requestAgentName(selectedSource, agentNames)}
          project={selectedSource.projectName ?? "项目未知"}
          canReadSessionCalls={canReadSessionCalls}
          canReadMcp={canReadMcp}
          returnHref={returnHref}
          onFollowSession={() => {
            returnFocus.current = true;
          }}
          onClose={wide ? undefined : closeInspector}
        />
      )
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

  const headerActions = (
    <>
      <div
        role="status"
        className="flex items-center gap-x-2 text-label text-fg-subtle"
        title={
          pageData?.coverage === "partial" ? "部分来源尚未完成核查" : undefined
        }
      >
        <span className="font-mono whitespace-nowrap tabular-nums">
          {pageData
            ? `${pageData.coverage === "partial" ? "已读取" : "共"} ${number(pageData.total)} 条记录`
            : page.loading
              ? "正在读取记录…"
              : "记录数未知"}
        </span>
      </div>
      {!embedded && <ExtensionSlot points={["requests.toolbar.actions"]} />}
      {!embedded && (
        <Button
          size="sm"
          variant="tertiary"
          loading={page.loading}
          onClick={() => void page.reload()}
        >
          刷新
        </Button>
      )}
      <Button
        size="sm"
        variant="secondary"
        disabled={!exportSnapshot || exportState.running}
        loading={exportState.running}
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
    </>
  );

  const activeChips: { key: string; label: string; onClear: () => void }[] = [];
  if (scopeTitle && onClearScope) {
    activeChips.push({
      key: "session",
      label: `会话 · ${scopeTitle}`,
      onClear: onClearScope,
    });
  }
  if (range === "custom" && (start || end) && onFilterChange) {
    activeChips.push({
      key: "customRange",
      label: `时段 · ${start ? date(start) : "起"} – ${end ? date(end) : "止"}`,
      onClear: () =>
        onFilterChange({ range: undefined, start: undefined, end: undefined }),
    });
  }
  if (providerFilter && kind !== "all" && kind !== "model") {
    activeChips.push({
      key: "provider",
      label: `供应商 · ${providerLabel ?? providerFilter}`,
      onClear: () =>
        onFilterChange
          ? onFilterChange({ provider: undefined })
          : setLocalProvider(undefined),
    });
  }
  if (model && onFilterChange) {
    activeChips.push({
      key: "model",
      label: `模型 · ${model}`,
      onClear: () => onFilterChange({ model: undefined }),
    });
  }
  if (issue && onFilterChange) {
    activeChips.push({
      key: "issue",
      label: `故障 · ${requestIssues[issue] ?? issue}`,
      onClear: () => onFilterChange({ issue: undefined }),
    });
  }
  if (clientScope && onFilterChange) {
    activeChips.push({
      key: "clientScope",
      label: `范围 · ${clientScope === "lan" ? "局域网" : "本机"}`,
      onClear: () =>
        onFilterChange({ clientScope: undefined, scope: undefined }),
    });
  }
  if (client && onFilterChange) {
    activeChips.push({
      key: "client",
      label: `客户端 · ${client}`,
      onClear: () => onFilterChange({ client: undefined }),
    });
  }

  return (
    <section
      className="flex min-h-0 min-w-0 flex-1 flex-col"
      aria-label={embedded ? "会话调用记录" : undefined}
    >
      {embedded ? (
        <PageContentHeader className="gap-x-3 px-3.5 py-1.5">
          <PageTitle>调用记录</PageTitle>
          <PageActions>{headerActions}</PageActions>
        </PageContentHeader>
      ) : (
        renderHeader?.(headerActions)
      )}

      <div
        data-request-toolbar={!embedded ? "" : undefined}
        className="flex min-w-0 shrink-0 flex-wrap items-center gap-1.5 border-b border-border-subtle bg-surface-floating px-3.5 py-1.5"
      >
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
            <TabItem value="all" label="全部" className="h-control-sm px-2.5" />
            <TabItem
              value="model"
              label="模型"
              className="h-control-sm px-2.5"
            />
            <TabItem
              value="mcp"
              label="MCP"
              className="h-control-sm px-2.5"
              disabled={!canReadSessionCalls}
            />
            <TabItem
              value="skill"
              label="Skill"
              className="h-control-sm px-2.5"
              disabled={!canReadSessionCalls}
            />
            <TabItem
              value="tool"
              label="工具"
              className="h-control-sm px-2.5"
              disabled={!canReadSessionCalls}
            />
          </TabsList>
        </Tabs>
        <InputGroup
          size="sm"
          className="w-40 min-w-32 max-w-52 flex-[1_1_9rem]"
        >
          <InputGroupAddon>
            <Search />
          </InputGroupAddon>
          <InputGroupInput
            value={search}
            onChange={(event) => {
              const value = event.target.value;
              setSearchInput({ source: controlledSearch ?? "", value });
              if (!value && controlledSearch && onFilterChange)
                onFilterChange({ search: undefined });
            }}
            onKeyDown={(event) => {
              if (event.key === "Enter" && onFilterChange) {
                const trimmed = search.trim();
                onFilterChange({ search: trimmed || undefined });
              }
            }}
            placeholder="搜索模型、MCP、Skill 或命令…"
            aria-label="搜索调用日志"
            maxLength={300}
          />
        </InputGroup>
        {!embedded && (
          <Select
            size="sm"
            value={range}
            onValueChange={(value) => {
              if (
                value === "all" ||
                value === "today" ||
                value === "7" ||
                value === "30" ||
                value === "custom"
              )
                setRange(value);
            }}
          >
            <SelectTrigger
              aria-label="时间范围"
              className="min-w-0"
              contentSized
            />
            <SelectContent>
              <SelectItem value="all">全部时间</SelectItem>
              <SelectItem value="today">今天</SelectItem>
              <SelectItem value="7">最近 7 天</SelectItem>
              <SelectItem value="30">最近 30 天</SelectItem>
              {range === "custom" && (
                <SelectItem value="custom">自定义时间</SelectItem>
              )}
            </SelectContent>
          </Select>
        )}
        <Select
          size="sm"
          value={source}
          onValueChange={(value) => {
            if (
              value === "unified" ||
              value === "native" ||
              value === "gateway" ||
              value === "linked"
            )
              setSource(value);
          }}
        >
          <SelectTrigger
            aria-label="调用来源"
            className="min-w-0"
            contentSized
          />
          <SelectContent>
            <SelectItem value="unified">全部来源</SelectItem>
            <SelectItem value="gateway">网关</SelectItem>
            <SelectItem value="native">原生</SelectItem>
            {!embedded && <SelectItem value="linked">已关联</SelectItem>}
          </SelectContent>
        </Select>
        {(kind === "all" || kind === "model") && (
          <div className="w-40 min-w-0">
            <Combobox<string>
              items={providerOptions.map(({ id }) => id)}
              value={providerFilter ?? ""}
              itemToStringLabel={(id) =>
                providerOptions.find((item) => item.id === id)?.label ?? id
              }
              onValueChange={(id) =>
                onFilterChange
                  ? onFilterChange({ provider: id || undefined })
                  : setLocalProvider(id || undefined)
              }
              limit={200}
            >
              <ComboboxInput
                aria-label="调用供应商"
                placeholder="全部供应商"
                triggerAriaLabel="搜索供应商"
              />
              <ComboboxContent>
                <ComboboxEmpty>无匹配供应商</ComboboxEmpty>
                <ComboboxList>
                  {(id: string) => (
                    <ComboboxItem key={id} value={id}>
                      {providerOptions.find((item) => item.id === id)?.label}
                    </ComboboxItem>
                  )}
                </ComboboxList>
              </ComboboxContent>
            </Combobox>
          </div>
        )}
        <Select size="sm" value={resultFilter} onValueChange={setResultFilter}>
          <SelectTrigger
            aria-label="调用状态"
            className="min-w-0"
            contentSized
          />
          <SelectContent>
            <SelectItem value="all">全部状态</SelectItem>
            {Object.entries(requestStates).map(([value, label]) => (
              <SelectItem key={value} value={value}>
                {label}
              </SelectItem>
            ))}
          </SelectContent>
        </Select>
        {!embedded && (
          <Select size="sm" value={agentFilter} onValueChange={setAgentFilter}>
            <SelectTrigger
              aria-label="调用日志 Agent"
              className="min-w-0 max-w-36"
              contentSized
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
        )}
        {!embedded && (canReadSessionCalls || projectFilter) && (
          <div className="w-32 shrink-0">
            <SessionProjectFilter
              value={projectFilter}
              onChange={setProjectFilter}
              label="调用日志项目"
            />
          </div>
        )}
        {activeChips.map((chip) => (
          <Button
            key={chip.key}
            size="sm"
            variant="tertiary"
            trailingIcon={Close}
            className="min-w-0 max-w-full sm:max-w-56"
            aria-label={`移除筛选 · ${chip.label}`}
            title={chip.label}
            onClick={chip.onClear}
          >
            <span className="truncate">{chip.label}</span>
          </Button>
        ))}
      </div>

      {modelSummary && (
        <div
          role="group"
          aria-label="模型调用 Token 汇总"
          className="flex shrink-0 flex-wrap gap-x-4 gap-y-1 border-b border-border-subtle px-3.5 py-2 text-label text-fg-muted tabular-nums"
        >
          <span className="font-medium text-fg-default">
            {providerLabel
              ? `${providerLabel} 实际用量`
              : kind === "all"
                ? "仅汇总模型调用"
                : "模型调用用量"}
          </span>
          <span>总 Token {number(modelSummary.usage.totalTokens)}</span>
          <span>输入 {number(modelSummary.usage.inputTokens)}</span>
          <span>输出 {number(modelSummary.usage.outputTokens)}</span>
          <span>缓存命中率 {formatCacheRatio(modelSummary.cacheRatio)}</span>
          {providerFilter && source !== "native" && (
            <span>关联逻辑请求（含跨供应商重试）</span>
          )}
        </div>
      )}

      {(exportState.message || page.error) && (
        <div className="shrink-0 space-y-1 border-b border-border-subtle px-3.5 py-1.5">
          {exportState.message && (
            <p
              role={exportState.error ? "alert" : "status"}
              className="text-label text-fg-muted"
            >
              {exportState.message}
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
