import {
  ResizableHandle,
  ResizablePanel,
  ResizablePanelGroup,
} from "@/components/ui/resizable";
import { MessageNavigation } from "@/components/ui/message-navigation";
import { ContextMap } from "@/components/ui/context-map";
import { SurfaceProvider } from "@/lib/surface-context";
import { useWorkspaceNavigation } from "@/shared/hooks/use-workspace-navigation";
import { ExtensionSlot } from "@/features/plugins/extension-slot";
import { ConversationMemory } from "@/features/task-memory/conversation-memory";
import { useAgentDirectory } from "@/shared/hooks/use-agent-directory";
import { useBackendReadEpoch } from "@/shared/hooks/use-backend-read-epoch";
import { backendReadEpoch } from "@/shared/lib/backend-recovery";
import { CostDetails } from "@/features/costs/details";
import {
  Accordion,
  AccordionContent,
  AccordionItem,
  AccordionTrigger,
} from "@/components/ui/accordion";
import { Alert, AlertDescription, AlertTitle } from "@/components/ui/alert";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { SegmentedBar } from "@/components/ui/chart-primitives";
import { PageActions, PageHeader } from "@/components/ui/page-layout";
import { AgentConversation } from "@/features/workbench/conversation-dialog";
import {
  DetailList,
  DetailListItem,
  DetailListLabel,
  DetailListValue,
} from "@/components/ui/detail-list";
import { TabItem, TabPanel, Tabs, TabsList } from "@/components/ui/tabs";
import { sessionsApi } from "@/features/sessions/api";
import {
  sessionAgentLabel,
  sessionActivityLabel,
  sessionRouteLabel,
  bytes,
  mcpReturnPath,
  requestReturnPath,
  number,
  sessionLink,
} from "@/features/sessions/display";
import type { Conversation, NativeSession } from "@/features/sessions/types";
import { DesktopError } from "@/shared/lib/desktop-command";
import { compactNumber } from "@/shared/lib/format";
import { formatCacheRatio, usageBreakdown } from "@/shared/lib/usage-metrics";
import { ConnectionEmpty } from "@/shared/ui/connection-empty";
import { useEffect, useMemo, useRef, useState } from "react";
import { ConversationEntry, isConversationCall } from "./conversation-entry";
import { NativeTelemetrySamples } from "./native-telemetry-samples";
import { SessionContextPanel } from "./session-context";
import { SessionRequests } from "./session-requests";
import { TurnReplayPanel, TurnSwitcherStrip } from "./turn-replay-panel";
import { buildSessionTurns, handoffExcerpt } from "../turn-model";
import {
  invocationLogReturnPath,
  sessionInvocationHref,
} from "@/features/observation/request-display";
import { appendUniqueById } from "../session-collections";
import {
  READING_TRAIL_PAGES,
  type ReadingCache,
  type ReadingPage,
  type ReadingState,
} from "../reading-cache";
export type { ReadingCache } from "../reading-cache";

function keepReading(cache: ReadingCache, id: string, view: ReadingState) {
  cache.set(id, view.epoch ? view : { ...view, epoch: backendReadEpoch() });
}

function SessionCacheSummary({
  session,
  elevated = false,
}: {
  session: NativeSession;
  elevated?: boolean;
}) {
  const breakdown = usageBreakdown(session.usage);
  const ratio = session.cacheRatio ?? null;
  const scopeNote =
    session.cacheSamples && session.cacheSamples > 0
      ? `按 ${session.cacheSamples} 条缓存字段完整的模型响应加权`
      : session.usageQuality === "native_cumulative" && ratio != null
        ? "按原生会话累计用量计算"
        : "原生记录未提供完整缓存字段，未知不补零";
  const segments = breakdown
    ? [
        {
          id: "input",
          label: "未缓存输入",
          value: breakdown.uncachedInput,
          color: "var(--chart-1)",
        },
        {
          id: "cache",
          label: "缓存命中",
          value: breakdown.cachedInput,
          color: "var(--chart-4)",
        },
        ...(breakdown.cacheWriteInput > 0
          ? [
              {
                id: "cache-write",
                label: "缓存写入",
                value: breakdown.cacheWriteInput,
                color: "var(--chart-2)",
              },
            ]
          : []),
        {
          id: "output",
          label: "输出",
          value: breakdown.output,
          color: "var(--chart-5)",
        },
      ]
    : [];
  return (
    <section
      aria-label="会话用量与缓存"
      className={
        elevated
          ? "space-y-3 rounded-xl border border-border bg-surface-floating p-4"
          : "space-y-2.5 rounded-xl border border-border bg-surface-base p-3"
      }
    >
      <div className="flex items-baseline justify-between gap-2">
        <h3
          className={
            elevated
              ? "text-body font-medium text-fg-default"
              : "text-label font-medium text-fg-default"
          }
        >
          会话 Token 与缓存
        </h3>
        <span className="font-mono text-label font-medium text-fg-default tabular-nums">
          命中率 {formatCacheRatio(ratio)}
        </span>
      </div>
      {breakdown && (
        <div className="space-y-1.5">
          <SegmentedBar
            mode="distribution"
            className="h-2"
            total={breakdown.total}
            segments={segments}
            valueText={`未缓存输入 ${number(breakdown.uncachedInput)}，缓存命中 ${number(breakdown.cachedInput)}，缓存写入 ${number(breakdown.cacheWriteInput)}，输出 ${number(breakdown.output)}`}
          />
          <p className="font-mono text-label text-fg-muted tabular-nums">
            入 {compactNumber(breakdown.uncachedInput)} · 缓读{" "}
            {compactNumber(session.usage.cachedInputTokens)} · 缓写{" "}
            {compactNumber(session.usage.cacheWriteInputTokens)} · 出{" "}
            {compactNumber(session.usage.outputTokens)}
          </p>
        </div>
      )}
      <DetailList>
        {[
          ["总 Token", number(session.usage.totalTokens)],
          ["输入总量", number(session.usage.inputTokens)],
          ["缓存命中（输入子集）", number(session.usage.cachedInputTokens)],
          ["缓存写入（输入子集）", number(session.usage.cacheWriteInputTokens)],
          ["输出总量", number(session.usage.outputTokens)],
        ].map(([label, value]) => (
          <DetailListItem key={label}>
            <DetailListLabel>{label}</DetailListLabel>
            <DetailListValue className="font-mono tabular-nums">
              {value}
            </DetailListValue>
          </DetailListItem>
        ))}
      </DetailList>
      <p className="text-label text-fg-subtle">{scopeNote}</p>
    </section>
  );
}

function CopyPathButton({ value, label }: { value: string; label: string }) {
  const [copied, setCopied] = useState(false);
  return (
    <Button
      size="xs"
      variant="ghost"
      aria-label={`复制${label}`}
      onClick={() => {
        if (!navigator.clipboard) return;
        void navigator.clipboard.writeText(value).then(() => {
          setCopied(true);
          window.setTimeout(() => setCopied(false), 1500);
        });
      }}
    >
      {copied ? "已复制" : "复制"}
    </Button>
  );
}

function SessionFilesCard({ session }: { session: NativeSession }) {
  return (
    <section
      aria-label="项目与文件"
      className="space-y-3 rounded-xl border border-border bg-surface-floating p-4"
    >
      <div className="flex flex-wrap items-center justify-between gap-2">
        <h3 className="text-body font-medium text-fg-default">项目与文件</h3>
        {session.projectId && !session.projectHidden && (
          <Button variant="tertiary" size="xs" asChild>
            <a href={`#/projects/${encodeURIComponent(session.projectId)}`}>
              查看项目
            </a>
          </Button>
        )}
      </div>
      <DetailList>
        <DetailListItem>
          <DetailListLabel>所属项目</DetailListLabel>
          <DetailListValue>
            {session.projectHidden
              ? "项目已隐藏"
              : (session.projectName ?? "未关联项目")}
            {!session.projectHidden && session.gitBranch
              ? ` (${session.gitBranch})`
              : ""}
          </DetailListValue>
        </DetailListItem>
        <DetailListItem>
          <DetailListLabel>路由归属</DetailListLabel>
          <DetailListValue>{sessionRouteLabel(session)}</DetailListValue>
        </DetailListItem>
        <DetailListItem>
          <DetailListLabel>项目路径</DetailListLabel>
          <DetailListValue className="flex items-start justify-end gap-1.5">
            <span className="font-mono text-label break-all select-text">
              {session.projectHidden
                ? "项目已隐藏"
                : (session.projectPath ?? "原生记录未提供")}
            </span>
            {!session.projectHidden && session.projectPath && (
              <CopyPathButton value={session.projectPath} label="项目路径" />
            )}
          </DetailListValue>
        </DetailListItem>
        <DetailListItem>
          <DetailListLabel>Git 远程地址</DetailListLabel>
          <DetailListValue className="font-mono text-label break-all select-text">
            {session.projectHidden
              ? "项目已隐藏"
              : (session.gitRemote ?? "原生记录未提供")}
          </DetailListValue>
        </DetailListItem>
        <DetailListItem>
          <DetailListLabel>原生会话文件</DetailListLabel>
          <DetailListValue className="flex items-start justify-end gap-1.5">
            <span className="font-mono text-label break-all select-text">
              {session.sourcePath || "未提供"}
            </span>
            {session.sourcePath && (
              <CopyPathButton value={session.sourcePath} label="原生会话文件" />
            )}
          </DetailListValue>
        </DetailListItem>
        <DetailListItem>
          <DetailListLabel>
            {session.diskScope === "native_database_payload"
              ? "内容估算 / 独立磁盘占用"
              : "文件大小 / 实际占用"}
          </DetailListLabel>
          <DetailListValue className="font-mono tabular-nums">
            {session.diskScope === "unreported"
              ? "未知"
              : `${bytes(session.diskBytes)} / ${bytes(session.diskAllocatedBytes)}`}
          </DetailListValue>
        </DetailListItem>
        <DetailListItem>
          <DetailListLabel>原生 ID / 版本</DetailListLabel>
          <DetailListValue className="font-mono text-label break-all select-text">
            {session.nativeId} · {session.agentVersion ?? "未知"}
          </DetailListValue>
        </DetailListItem>
      </DetailList>
      {session.projectHidden && (
        <p className="text-label text-fg-muted">
          此项目已隐藏，可在项目页恢复显示。
        </p>
      )}
      <p className="text-label text-fg-subtle">
        {session.diskScope === "unreported"
          ? "数据库由多个会话共享，单个会话的磁盘占用未知。"
          : session.diskScope === "native_database_payload"
            ? "数据库由多个会话共享，此处仅估算该会话记录的内容字节数；无法独立分摊 SQLite 页面、WAL、附件与缓存，实际占用未知。清理能力尚未接入。"
            : "占用仅统计此原生会话文件，不含附件、子 Agent 和缓存。清理能力尚未接入。"}
      </p>
    </section>
  );
}

export function ConversationReader({
  conversationAvailable,
  memoryAvailable,
  id,
  summary,
  requestsActive = false,
  onRequestsChange,
  anchor,
  cache,
  onSummary,
  returnAgent,
  returnTab,
  returnTo,
  initialView,
  embedded = false,
}: {
  conversationAvailable?: boolean;
  memoryAvailable?: boolean;
  id: string;
  summary?: NativeSession | null;
  requestsActive?: boolean;
  onRequestsChange?: (active: boolean) => void;
  anchor?: string;
  cache: ReadingCache;
  onSummary: (session: NativeSession) => void;
  returnAgent?: string;
  returnTab?: string;
  returnTo?: string;
  initialView?: "context" | "timeline";
  embedded?: boolean;
}) {
  const { agentNames, agentFamily } = useAgentDirectory();
  const epoch = useBackendReadEpoch();
  const previousEpoch = useRef(epoch);
  const cached = cache.get(id);
  const initial = !cached?.epoch || cached.epoch === epoch ? cached : undefined;
  const returnMcp = mcpReturnPath(
    returnTo,
    (id) => id === "unknown" || agentFamily(id) !== undefined,
  );
  const returnRequest = requestReturnPath(returnTo);
  const returnLog = invocationLogReturnPath(returnTo);
  const anchorView = initialView === "timeline" ? "timeline" : "conversation";
  const [view, setView] = useState<ReadingState>(
    () =>
      initial ?? {
        epoch,
        data: null,
        expanded: [],
        scroll: 0,
        tab: anchor ? anchorView : (initialView ?? "conversation"),
      },
  );
  const [loading, setLoading] = useState(false);
  const [awaitingIndex, setAwaitingIndex] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [request, setRequest] = useState(0);
  const [more, setMore] = useState(false);
  const scrollRef = useRef<HTMLDivElement>(null);
  const live = useRef(false);
  const sequence = useRef(0);
  const paging = useRef(false);
  const lastAnchor = useRef<string | null>(null);
  const patch = (next: ReadingState) => {
    keepReading(cache, id, next);
    setView(next);
  };
  useEffect(() => {
    if (requestsActive) return;
    const recovered = previousEpoch.current !== epoch;
    previousEpoch.current = epoch;
    for (const [cachedId, saved] of cache)
      if (saved.epoch && saved.epoch !== epoch) cache.delete(cachedId);
    live.current = true;
    paging.current = false;
    setMore(false);
    const token = ++sequence.current;
    let retryTimer: ReturnType<typeof setTimeout> | undefined;
    let finishWait: (() => void) | undefined;
    const current = () =>
      live.current &&
      sequence.current === token &&
      epoch === backendReadEpoch();
    let saved = cache.get(id);
    if (request > 0 || saved?.originAnchor !== anchor) saved = undefined;
    if (saved?.data) {
      const data = saved.data;
      saved = { ...saved, epoch: saved.epoch ?? epoch };
      if (anchor && saved.page?.anchor === anchor)
        saved = {
          ...saved,
          tab: anchorView,
          expanded: [...new Set([...saved.expanded, anchor])],
        };
      else if (initialView) saved = { ...saved, tab: initialView, scroll: 0 };
      keepReading(cache, id, saved);
      setView(saved);
      onSummary(data.session);
    } else {
      setLoading(true);
      setAwaitingIndex(false);
      setError(null);
      const position = saved;
      const page = position?.page ?? {
        anchor,
        scroll: 0,
        expanded: anchor ? [anchor] : [],
      };
      const read = async (): Promise<Conversation> => {
        for (let attempt = 0; ; attempt++) {
          try {
            return await sessionsApi.conversation(id, page.cursor, page.anchor);
          } catch (reason) {
            // Live context links can precede the first complete native index.
            // Retry only this bounded missing-record case; consent failures stop.
            if (
              !current() ||
              recovered ||
              initialView !== "context" ||
              anchor ||
              !(reason instanceof DesktopError) ||
              reason.code !== "not_found" ||
              attempt >= 5
            )
              throw reason;
            setAwaitingIndex(true);
            if (attempt === 0) {
              await sessionsApi.refreshSessions();
              if (!current()) throw reason;
            }
            await new Promise<void>((resolve) => {
              finishWait = resolve;
              retryTimer = setTimeout(
                resolve,
                Math.min(1000 * 2 ** attempt, 4000),
              );
            });
            if (!current()) throw reason;
          }
        }
      };
      void read()
        .then((data) => {
          if (!current()) return;
          const next = {
            epoch,
            data: { ...data, items: appendUniqueById([], data.items) },
            originAnchor: anchor,
            page,
            previous: position?.previous ?? [],
            expanded: position?.expanded ?? page.expanded,
            scroll: position?.scroll ?? page.scroll,
            tab: anchor
              ? anchorView
              : ((request > 0 ? cache.get(id)?.tab : initialView) ??
                cache.get(id)?.tab ??
                initialView ??
                "conversation"),
          };
          keepReading(cache, id, next);
          setView(next);
          onSummary(data.session);
        })
        .catch((reason) => {
          if (!current()) return;
          setError(reason instanceof Error ? reason.message : String(reason));
          if (
            reason instanceof DesktopError &&
            ["not_found", "unauthorized", "stale_snapshot"].includes(
              reason.code,
            )
          ) {
            cache.delete(id);
            setView({
              epoch,
              data: null,
              expanded: [],
              scroll: 0,
              tab: "conversation",
            });
          }
        })
        .finally(() => {
          if (current()) setLoading(false);
        });
    }
    return () => {
      live.current = false;
      sequence.current += 1;
      clearTimeout(retryTimer);
      finishWait?.();
    };
  }, [
    id,
    anchor,
    anchorView,
    initialView,
    cache,
    onSummary,
    request,
    epoch,
    requestsActive,
  ]);
  useEffect(() => {
    const node = scrollRef.current;
    if (!node || !view.data) return;
    const scroll = cache.get(id)?.scroll ?? view.scroll;
    const candidate =
      anchor && lastAnchor.current !== anchor && scroll === 0
        ? document.getElementById(anchor)
        : null;
    const target = candidate && node.contains(candidate) ? candidate : null;
    // Expanded details can change height after the first layout. Restore this
    // page until user interaction; observe only its bounded mounted children.
    let frame = 0;
    const position = () => {
      cancelAnimationFrame(frame);
      frame = requestAnimationFrame(() => {
        if (target)
          node.scrollTop +=
            target.getBoundingClientRect().top -
            node.getBoundingClientRect().top -
            12;
        else node.scrollTop = scroll;
      });
    };
    const observer = new ResizeObserver(position);
    if (target) observer.observe(target);
    else for (const child of node.children) observer.observe(child);
    position();
    if (target) lastAnchor.current = anchor!;
    const stop = () => {
      observer.disconnect();
      cancelAnimationFrame(frame);
    };
    const interactions = [
      "wheel",
      "touchstart",
      "pointerdown",
      "keydown",
    ] as const;
    const readingRegion = node.parentElement ?? node;
    for (const event of interactions)
      readingRegion.addEventListener(event, stop, {
        passive: true,
        once: true,
      });
    return () => {
      stop();
      for (const event of interactions)
        readingRegion.removeEventListener(event, stop);
    };
  }, [id, anchor, view.data, view.tab, view.scroll, cache, requestsActive]);
  const loadPage = async (back = false) => {
    if (
      !view.data ||
      (back ? !view.previous?.length : !view.data.nextCursor) ||
      paging.current ||
      more ||
      loading ||
      (view.epoch && view.epoch !== epoch)
    )
      return;
    paging.current = true;
    setMore(true);
    setError(null);
    const token = ++sequence.current;
    try {
      const previous = view.previous ?? [];
      const page: ReadingPage = back
        ? previous[previous.length - 1]
        : { cursor: view.data.nextCursor!, scroll: 0, expanded: [] };
      const data = await sessionsApi.conversation(id, page.cursor, page.anchor);
      if (
        !live.current ||
        token !== sequence.current ||
        epoch !== backendReadEpoch()
      )
        return;
      const current = cache.get(id);
      const next = {
        ...view,
        tab: current?.tab ?? view.tab,
        data: { ...data, items: appendUniqueById([], data.items) },
        page,
        previous: back
          ? previous.slice(0, -1)
          : [
              ...previous,
              {
                ...view.page,
                scroll: scrollRef.current?.scrollTop ?? view.scroll,
                expanded: current?.expanded ?? view.expanded,
              },
            ].slice(-READING_TRAIL_PAGES),
        expanded: page.expanded,
        scroll: page.scroll,
      };
      patch(next);
      onSummary(data.session);
      requestAnimationFrame(() => {
        if (live.current && sequence.current === token)
          scrollRef.current?.focus({ preventScroll: true });
      });
    } catch (reason) {
      if (
        live.current &&
        token === sequence.current &&
        epoch === backendReadEpoch()
      ) {
        setError(reason instanceof Error ? reason.message : String(reason));
        if (
          reason instanceof DesktopError &&
          ["not_found", "unauthorized", "stale_snapshot"].includes(reason.code)
        ) {
          cache.delete(id);
          setView({
            epoch,
            data: null,
            expanded: [],
            scroll: 0,
            tab: "conversation",
          });
        }
      }
    } finally {
      if (
        live.current &&
        token === sequence.current &&
        epoch === backendReadEpoch()
      ) {
        paging.current = false;
        setMore(false);
      }
    }
  };
  const data = view.epoch === epoch ? view.data : null;
  const session = data?.session
    ? {
        ...data.session,
        activityStatus: summary?.activityStatus,
        gatewayObserved: summary?.gatewayObserved,
      }
    : summary;
  const { setTitle } = useWorkspaceNavigation();
  const [inspect, setInspect] = useState(!embedded);
  const [activeTurn, setActiveTurn] = useState<string>();
  useEffect(() => {
    if (session?.title) setTitle(session.title);
  }, [session?.title, setTitle]);
  const observedContext = data?.context;
  const canShowMap =
    typeof observedContext?.inputTokens === "number" &&
    typeof observedContext.windowTokens === "number" &&
    observedContext.windowTokens > 0;
  const timeline = view.tab === "timeline";
  const readingTab = ["cost", "disk"].includes(view.tab) ? "context" : view.tab;
  const filteringMessages = readingTab === "messages";
  const flowTab = timeline
    ? "timeline"
    : filteringMessages
      ? "messages"
      : "conversation";
  const activeTab = requestsActive ? "requests" : readingTab;
  const project = session?.projectHidden
    ? "项目已隐藏"
    : `${session?.projectPath ?? "所属项目路径未知"}${session?.gitBranch ? ` (${session.gitBranch})` : ""}`;
  const projectLabel = session?.projectHidden
    ? project
    : (session?.projectName ??
      session?.projectPath?.split("/").filter(Boolean).at(-1) ??
      "所属项目未知");
  const [selectedTurnState, setSelectedTurnState] = useState<{
    sessionId: string;
    mode: "auto" | "all" | "explicit";
    turnId: string | null;
  }>({ sessionId: id, mode: anchor ? "all" : "auto", turnId: null });
  const turnSelection = useMemo(
    () =>
      selectedTurnState.sessionId === id
        ? selectedTurnState
        : {
            sessionId: id,
            mode: anchor ? ("all" as const) : ("auto" as const),
            turnId: null,
          },
    [selectedTurnState, id, anchor],
  );
  const setSelectedTurnId = (turnId: string | null) =>
    setSelectedTurnState({
      sessionId: id,
      mode: turnId === null ? "all" : "explicit",
      turnId,
    });

  const sessionTurns = useMemo(
    () => buildSessionTurns(data?.items ?? []),
    [data?.items],
  );
  const autoTurn = useMemo(() => {
    if (sessionTurns.length === 0) return null;
    return (
      [...sessionTurns]
        .reverse()
        .find((item) => item.hasError && item.calls.length > 0) ??
      [...sessionTurns].reverse().find((item) => item.calls.length > 0) ??
      sessionTurns[sessionTurns.length - 1]
    );
  }, [sessionTurns]);
  const effectiveSelectedTurn = useMemo(() => {
    if (turnSelection.mode === "all") return null;
    if (turnSelection.mode === "explicit" && turnSelection.turnId) {
      return (
        sessionTurns.find((item) => item.turnId === turnSelection.turnId) ??
        autoTurn
      );
    }
    // Default ("auto"): immediately surface the Hero Gantt Replay for the focused turn on full-canvas detail!
    return !embedded && sessionTurns.length > 0 ? autoTurn : null;
  }, [turnSelection, sessionTurns, autoTurn, embedded]);
  const replayTurn = useMemo(() => {
    if (effectiveSelectedTurn) return effectiveSelectedTurn;
    if (timeline && sessionTurns.length > 0) return autoTurn;
    return null;
  }, [effectiveSelectedTurn, sessionTurns, timeline, autoTurn]);

  const scopedItems = effectiveSelectedTurn
    ? effectiveSelectedTurn.events
    : (data?.items ?? []);
  const events = timeline
    ? scopedItems.filter(isConversationCall)
    : filteringMessages
      ? scopedItems.filter(
          (event) => event.role !== null || event.kind === "message",
        )
      : scopedItems;
  const turns = embedded
    ? []
    : (events ?? [])
        .filter((event) => event.role === "user")
        .map((event) => ({
          id: event.id,
          label: event.name,
          description: event.text?.slice(0, 240),
        }));
  const navigation = data && (
    <nav
      aria-label="对话分页"
      className="shrink-0 flex flex-wrap items-center gap-2 border-b border-border px-4 py-2"
    >
      <Button
        variant="tertiary"
        size="sm"
        disabled={loading || more || !view.previous?.length}
        onClick={() => void loadPage(true)}
      >
        上一页对话
      </Button>
      <Button
        variant="tertiary"
        size="sm"
        disabled={loading || more || !data.nextCursor}
        loading={more}
        onClick={() => void loadPage()}
      >
        下一页对话
      </Button>
      <span role="status" className="text-label text-fg-subtle">
        {timeline || filteringMessages
          ? `本页 ${events?.length ?? 0} 条${timeline ? "调用" : "消息"} · ${data.items.length} 条记录`
          : `本页 ${data.items.length} 条 · 会话共 ${data.total} 条`}
      </span>
      {(view.page?.cursor || anchor) && (
        <Button
          variant="ghost"
          size="sm"
          disabled={loading || more}
          onClick={() => {
            window.location.hash = window.location.hash
              .replace(/([?&])anchor=[^&]*&?/, "$1")
              .replace(/[?&]$/, "");
            keepReading(cache, id, {
              epoch,
              data: null,
              expanded: [],
              scroll: 0,
              tab: view.tab,
            });
            setRequest((n) => n + 1);
          }}
        >
          从对话开头阅读
        </Button>
      )}
    </nav>
  );
  return (
    <section
      aria-label="会话内容"
      className="flex min-h-0 min-w-0 flex-1 flex-col"
    >
      <div className="shrink-0 space-y-1.5 border-b border-border px-3.5 py-2.5">
        <PageHeader className="items-center px-0">
          {session && (
            <div className="flex min-w-0 items-center gap-2">
              <h2
                className={
                  embedded
                    ? "min-w-0 truncate text-body font-medium"
                    : "sr-only"
                }
                title={embedded ? session.title : undefined}
              >
                {session.title}
              </h2>
              <Badge
                size="sm"
                className="shrink-0"
                status={
                  session.activityStatus === "running" ? "success" : "neutral"
                }
              >
                {sessionActivityLabel(session)}
              </Badge>
            </div>
          )}
          <PageActions>
            <Button
              variant="tertiary"
              size="sm"
              aria-pressed={inspect}
              onClick={() => setInspect(!inspect)}
            >
              检视栏
            </Button>
            {(!requestsActive || returnLog) && (
              <Button asChild variant="tertiary" size="sm">
                <a
                  href={
                    returnLog
                      ? `#${returnLog}`
                      : sessionInvocationHref(id, session?.title)
                  }
                >
                  {returnLog ? "返回调用日志" : "调用记录"}
                </a>
              </Button>
            )}
            <ExtensionSlot
              points={["session.detail.actions"]}
              context={{ target: "session", objectId: id }}
            />
            {returnRequest && (
              <Button
                variant="tertiary"
                size="sm"
                onClick={() => {
                  window.location.hash = returnRequest;
                }}
              >
                返回来源请求
              </Button>
            )}
            {returnMcp && (
              <Button
                variant="tertiary"
                size="sm"
                onClick={() => {
                  window.location.hash = returnMcp;
                }}
              >
                返回 MCP 服务与调用
              </Button>
            )}
            {!requestsActive && (
              <Button
                variant="tertiary"
                size="sm"
                loading={loading}
                onClick={() => {
                  setRequest((n) => n + 1);
                }}
              >
                刷新对话
              </Button>
            )}
          </PageActions>
        </PageHeader>
        {session && (
          <>
            <div className="flex min-w-0 items-center gap-2 text-label whitespace-nowrap text-fg-muted">
              <span className="min-w-0 truncate" title={project}>
                {projectLabel}
                {!session.projectHidden && session.gitBranch
                  ? ` (${session.gitBranch})`
                  : ""}
              </span>
              <span aria-hidden="true">·</span>
              {session.agentProductId ? (
                <a
                  className="min-w-0 truncate text-fg-brand hover:underline"
                  href={`#/agents/${encodeURIComponent(session.agentProductId)}`}
                  title={sessionAgentLabel(session, agentNames)}
                >
                  {sessionAgentLabel(session, agentNames)} ↗
                </a>
              ) : (
                <span
                  className="min-w-0 truncate"
                  title={sessionAgentLabel(session, agentNames)}
                >
                  {sessionAgentLabel(session, agentNames)}
                </span>
              )}
              <span aria-hidden="true">·</span>
              <span
                className="min-w-0 truncate font-mono"
                title={session.primaryModel ?? "模型未知"}
              >
                {session.primaryModel ?? "模型未知"}
              </span>
            </div>
            {conversationAvailable &&
              !requestsActive &&
              !session.projectHidden &&
              !session.externalSourceId &&
              session.status === "imported" &&
              !session.partial &&
              (session.agentId === "claude" ||
                session.agentId === "opencode") &&
              !session.agentProducts?.includes("claude-code-desktop") && (
                <AgentConversation
                  agent={session.agentId}
                  key={id}
                  sessionId={id}
                  excerpt={
                    session.agentId === "claude" && data?.session.id === id
                      ? handoffExcerpt(data.items)
                      : undefined
                  }
                  onOpen={(next) => {
                    window.location.hash = sessionLink(next);
                  }}
                  onFinished={() => setRequest((n) => n + 1)}
                />
              )}
            {memoryAvailable &&
              session.projectId &&
              !session.projectHidden &&
              !requestsActive && <ConversationMemory sessionId={id} />}
            {session.modelErrorCount > 0 && session.latestFailureId && (
              <Button
                variant="tertiary"
                size="sm"
                onClick={() => {
                  window.location.hash = sessionLink(id, {
                    anchor: session.latestFailureId!,
                    from: returnAgent,
                    tab: returnTab,
                    returnTo,
                  });
                }}
              >
                已记录 {session.modelErrorCount} 条异常 · 查看最近异常
              </Button>
            )}
          </>
        )}
        {returnAgent && (
          <Button
            variant="tertiary"
            size="sm"
            onClick={() => {
              window.location.hash = `/agents/${returnAgent}?tab=${returnTab === "calls" ? "calls" : "sessions"}`;
            }}
          >
            返回 Agent {returnTab === "calls" ? "调用" : "Sessions"}
          </Button>
        )}
      </div>
      {!requestsActive && loading && awaitingIndex && (
        <p role="status" className="shrink-0 p-3 text-label text-fg-muted">
          会话暂未就绪，正在重试…
        </p>
      )}
      {!requestsActive && error && (
        <div className="shrink-0 p-3">
          <Alert>
            <AlertTitle>会话读取未完成</AlertTitle>
            <AlertDescription>
              {error} 可使用“刷新对话”重新读取。
            </AlertDescription>
          </Alert>
        </div>
      )}
      <Tabs
        value={activeTab}
        onValueChange={(tab) => {
          if (tab === "requests") {
            onRequestsChange?.(true);
            return;
          }
          if (requestsActive) onRequestsChange?.(false);
          if (tab !== readingTab) patch({ ...view, tab, scroll: 0 });
        }}
        variant="underline"
        color="default"
        className="flex min-h-0 flex-1 flex-col"
      >
        <div className="shrink-0 overflow-x-auto border-b border-border px-4">
          <TabsList aria-label="会话详情">
            <TabItem
              value="conversation"
              label="对话与执行流"
              badge={data?.total}
            />
            <TabItem
              value="messages"
              label="仅对话消息"
              badge={data?.session.messageCount}
            />
            <TabItem
              value="timeline"
              label="执行时间线"
              badge={
                session
                  ? session.modelCalls +
                    session.mcpCalls +
                    session.skillCalls +
                    session.toolCalls
                  : undefined
              }
            />
            <TabItem
              value="context"
              label={
                observedContext?.usedPercentage != null
                  ? `上下文与文件 (${Math.round(observedContext.usedPercentage)}%)`
                  : "上下文与文件"
              }
            />
            {requestsActive && <TabItem value="requests" label="调用记录" />}
          </TabsList>
        </div>
        {onRequestsChange && (
          <TabPanel value="requests" className="flex min-h-0 flex-1 flex-col">
            {requestsActive && (
              <SessionRequests id={id} title={session?.title} canReadNative />
            )}
          </TabPanel>
        )}
        {data ? (
          <>
            <TabPanel value={flowTab} className="flex min-h-0 flex-1 flex-col">
              {!embedded && sessionTurns.length > 0 && (
                <TurnSwitcherStrip
                  turns={sessionTurns}
                  selectedTurnId={effectiveSelectedTurn?.turnId ?? null}
                  onSelect={(turnId) => setSelectedTurnId(turnId)}
                />
              )}
              <ResizablePanelGroup
                className="min-h-0 flex-1"
                orientation="horizontal"
              >
                <ResizablePanel id="thread" minSize="38%">
                  <SurfaceProvider role="floating">
                    <div className="@container/thread flex h-full min-h-0 min-w-0 flex-col bg-surface-floating">
                      {navigation}
                      {!embedded && replayTurn && (
                        <div className="shrink-0 border-b border-border bg-surface-base px-4 py-3 @sm/thread:px-6">
                          <TurnReplayPanel
                            turn={replayTurn}
                            turnCount={sessionTurns.length}
                            onStepTurn={(delta) => {
                              const currentIdx = sessionTurns.findIndex(
                                (item) => item.turnId === replayTurn.turnId,
                              );
                              const next = sessionTurns[currentIdx + delta];
                              if (next) setSelectedTurnId(next.turnId);
                            }}
                            onJumpToEvent={(eventId) => {
                              const viewport = scrollRef.current;
                              const target = document.getElementById(eventId);
                              if (
                                viewport &&
                                target &&
                                viewport.contains(target)
                              ) {
                                viewport.scrollTop +=
                                  target.getBoundingClientRect().top -
                                  viewport.getBoundingClientRect().top -
                                  16;
                                target.focus({ preventScroll: true });
                              }
                              patch({
                                ...view,
                                scroll: scrollRef.current?.scrollTop ?? 0,
                                expanded: [
                                  ...new Set([...view.expanded, eventId]),
                                ],
                              });
                            }}
                          />
                        </div>
                      )}
                      <div className="flex min-h-0 flex-1">
                        <div
                          ref={activeTab === flowTab ? scrollRef : undefined}
                          role="region"
                          aria-label={
                            timeline ? "调用时间线滚动区域" : "对话滚动区域"
                          }
                          aria-busy={loading || more}
                          tabIndex={0}
                          className="min-h-0 min-w-0 flex-1 overflow-y-auto [overflow-anchor:none]"
                          onScroll={(event) => {
                            cache.scroll(id, event.currentTarget.scrollTop);
                          }}
                        >
                          <div className="mx-auto flex w-full max-w-4xl flex-col gap-0.5 px-4 pt-4 pb-6 @sm/thread:px-8">
                            {data.warnings.map((warning) => (
                              <p
                                key={warning}
                                role="status"
                                className="py-2 text-label text-fg-muted"
                              >
                                {warning}
                              </p>
                            ))}
                            {events?.map((event) => (
                              <ConversationEntry
                                key={event.id}
                                event={event}
                                mode={flowTab}
                                agentId={session!.agentId}
                                expanded={view.expanded.includes(event.id)}
                                onExpand={(open) =>
                                  patch({
                                    ...view,
                                    scroll: scrollRef.current?.scrollTop ?? 0,
                                    expanded: open
                                      ? [
                                          ...new Set([
                                            ...view.expanded,
                                            event.id,
                                          ]),
                                        ]
                                      : view.expanded.filter(
                                          (id) => id !== event.id,
                                        ),
                                  })
                                }
                              />
                            ))}
                            {!events?.length && (
                              <ConnectionEmpty
                                compact
                                title={
                                  timeline
                                    ? "本页没有已记录调用"
                                    : "此会话暂无可读对话"
                                }
                              />
                            )}
                            {activeTab === flowTab && !inspect && (
                              <ExtensionSlot
                                points={[]}
                                object={{
                                  target: "session",
                                  id,
                                  origin: { kind: "builtin" },
                                }}
                              />
                            )}
                          </div>
                        </div>
                        {turns.length > 0 && (
                          <MessageNavigation
                            className="my-auto hidden max-h-64 shrink-0 @md/thread:flex"
                            label="本页轮次"
                            activeId={activeTurn}
                            items={turns}
                            getItemLabel={(item, index) =>
                              `第 ${index + 1} 条用户消息 · ${item.label}`
                            }
                            onSelect={(entry) => {
                              const viewport = scrollRef.current;
                              const message = document.getElementById(entry);
                              if (
                                !viewport ||
                                !message ||
                                !viewport.contains(message)
                              )
                                return;
                              setActiveTurn(entry);
                              viewport.scrollTop +=
                                message.getBoundingClientRect().top -
                                viewport.getBoundingClientRect().top;
                              message.focus({ preventScroll: true });
                            }}
                          />
                        )}
                      </div>
                    </div>
                  </SurfaceProvider>
                </ResizablePanel>
                {inspect && (
                  <>
                    <ResizableHandle withHandle />
                    <ResizablePanel
                      id="inspector"
                      defaultSize="34%"
                      minSize="22%"
                      maxSize="46%"
                    >
                      <aside
                        className="h-full space-y-4 overflow-y-auto p-3"
                        aria-label="会话检视栏"
                      >
                        {canShowMap && observedContext && (
                          <ContextMap
                            className="min-h-48"
                            locale="zh-CN"
                            limit={observedContext.windowTokens!}
                            model={observedContext.model ?? undefined}
                            blocks={[
                              {
                                id: "known-input",
                                label: "最近输入 · 分类未知",
                                kind: "chat",
                                tokens: observedContext.inputTokens!,
                              },
                            ]}
                          />
                        )}
                        <SessionContextPanel
                          context={data.context}
                          partial={data.coverage === "partial"}
                          compact
                          onOpenFull={() =>
                            patch({ ...view, tab: "context", scroll: 0 })
                          }
                        />
                        {session && <SessionCacheSummary session={session} />}
                        <Accordion className="w-full">
                          {/^(codex|claude|opencode):/.test(id) && (
                            <AccordionItem value="native-telemetry">
                              <AccordionTrigger>
                                {id.startsWith("opencode:")
                                  ? "OpenCode 本机会话事件"
                                  : id.startsWith("codex:")
                                    ? "Codex 会话遥测"
                                    : "Claude Code 会话遥测"}
                              </AccordionTrigger>
                              <AccordionContent>
                                <NativeTelemetrySamples id={id} />
                              </AccordionContent>
                            </AccordionItem>
                          )}
                          <AccordionItem value="cost">
                            <AccordionTrigger>已核实关联费用</AccordionTrigger>
                            <AccordionContent>
                              <CostDetails key={id} scope="session" id={id} />
                            </AccordionContent>
                          </AccordionItem>
                          {session && (
                            <AccordionItem value="files">
                              <AccordionTrigger>项目与文件</AccordionTrigger>
                              <AccordionContent>
                                <DetailList>
                                  <DetailListItem>
                                    <DetailListLabel>项目</DetailListLabel>
                                    <DetailListValue>
                                      {session.projectHidden
                                        ? "项目已隐藏"
                                        : (session.projectName ?? "项目未知")}
                                    </DetailListValue>
                                  </DetailListItem>
                                  <DetailListItem>
                                    <DetailListLabel>
                                      实际磁盘占用
                                    </DetailListLabel>
                                    <DetailListValue>
                                      {bytes(session.diskAllocatedBytes)}
                                    </DetailListValue>
                                  </DetailListItem>
                                </DetailList>
                              </AccordionContent>
                            </AccordionItem>
                          )}
                        </Accordion>
                        <ExtensionSlot
                          points={[
                            "session.inspector.card",
                            "session.inspector.tab",
                          ]}
                          context={{ target: "session", objectId: id }}
                          object={{
                            target: "session",
                            id,
                            origin: { kind: "builtin" },
                          }}
                        />
                      </aside>
                    </ResizablePanel>
                  </>
                )}
              </ResizablePanelGroup>
            </TabPanel>
            <TabPanel
              value="context"
              className="min-h-0 flex-1 overflow-y-auto p-4 lg:p-6"
            >
              <div className="@container mx-auto w-full max-w-5xl space-y-4">
                {activeTab === "context" && (
                  <SessionContextPanel
                    context={data.context}
                    partial={data.coverage === "partial"}
                  />
                )}
                {session && (
                  <div className="grid items-start gap-4 @3xl:grid-cols-2">
                    <SessionCacheSummary session={session} elevated />
                    <SessionFilesCard session={session} />
                  </div>
                )}
                {activeTab === "context" && (
                  <ExtensionSlot
                    points={[]}
                    object={{
                      target: "session",
                      id,
                      origin: { kind: "builtin" },
                    }}
                  />
                )}
                <div className="rounded-xl border border-border bg-surface-floating px-4 py-1">
                  <Accordion type="multiple" className="w-full">
                    <AccordionItem value="cost" className="border-none">
                      <AccordionTrigger>费用</AccordionTrigger>
                      <AccordionContent className="space-y-3 pb-3">
                        <CostDetails key={id} scope="session" id={id} />
                        <div>
                          <Button variant="tertiary" size="sm" asChild>
                            <a
                              href={`#/requests?source=gateway&range=all&session=${encodeURIComponent(id)}`}
                            >
                              查看网关调用
                            </a>
                          </Button>
                        </div>
                      </AccordionContent>
                    </AccordionItem>
                  </Accordion>
                </div>
              </div>
            </TabPanel>
          </>
        ) : !requestsActive ? (
          <TabPanel
            value={activeTab}
            className="min-h-0 flex-1 overflow-y-auto"
          >
            <ConnectionEmpty
              title={loading ? "正在读取原生会话…" : "会话内容暂不可用"}
            />
          </TabPanel>
        ) : null}
      </Tabs>
    </section>
  );
}
