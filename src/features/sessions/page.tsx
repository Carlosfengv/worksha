import { periodFields } from "@/shared/lib/time-range";
import { useAgentDirectory } from "@/shared/hooks/use-agent-directory";
import type { Page, Snapshot } from "@/app/types";
import {
  Accordion,
  AccordionContent,
  AccordionItem,
  AccordionTrigger,
} from "@/components/ui/accordion";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import {
  Combobox,
  ComboboxContent,
  ComboboxEmpty,
  ComboboxInput,
  ComboboxItem,
  ComboboxList,
} from "@/components/ui/combobox";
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
import { useIcon } from "@/lib/icon-context";
import { AgentConversation } from "@/features/workbench/conversation-dialog";
import {
  Popover,
  PopoverContent,
  PopoverTrigger,
} from "@/components/ui/popover";
import { SessionProjectFilter } from "./components/session-project-filter";
import {
  ResizableHandle,
  ResizablePanel,
  ResizablePanelGroup,
} from "@/components/ui/resizable";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
} from "@/components/ui/select";
import { sessionsApi } from "@/features/sessions/api";
import { ConversationReader } from "@/features/sessions/components/conversation-reader";
import { ReadingCache } from "./reading-cache";
import { SessionRecords } from "./components/session-records";
import { useSessionGrouping } from "./hooks/use-session-grouping";
import { TabItem, Tabs, TabsList } from "@/components/ui/tabs";
import { SessionPagination } from "./components/session-pagination";
import { useBackendReadEpoch } from "@/shared/hooks/use-backend-read-epoch";
import { number, sessionLink } from "@/features/sessions/display";
import { useNativePage } from "@/features/sessions/hooks/use-native-page";
import { useSessionPosition } from "./hooks/use-session-position";
import type { NativeSession, SessionSort } from "@/features/sessions/types";
import { groupSessionsByProject } from "./session-collections";
import { ConnectionEmpty } from "@/shared/ui/connection-empty";

import {
  useCallback,
  useEffect,
  useDeferredValue,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
  type RefObject,
} from "react";
import { SessionDateFilter } from "./components/session-date-filter";
import { SessionRequests } from "./components/session-requests";
import { UnifiedWorkspace } from "@/features/domain/session-workspace";

interface SessionProps {
  conversationAvailable?: boolean;
  memoryAvailable?: boolean;
  initialUnified?: boolean;
  initialDomainSource?: string;
  nativeOnly?: boolean;
  projectsAvailable?: boolean;
  data: Snapshot | null;
  navigate: (page: Page) => void;
  selectedId?: string;
  initialAgent?: string;
  initialProject?: string;
  anchor?: string;
  returnAgent?: string;
  returnTab?: string;
  returnTo?: string;
  initialView?: "context" | "requests" | "timeline";
}

type SessionListView = {
  agent: string;
  project: string | null;
  status: string;
  search: string;
  days: string;
  model: string;
  sort: SessionSort;
  splitOpen: boolean;
  splitId: string | null;
};

let lastSessionList:
  { scope: string; epoch: symbol; view: SessionListView } | undefined;

export function SessionsPage(props: SessionProps) {
  const nativeSourceKey =
    props.data?.sessionSources
      .map((s) => `${s.agentId}:${s.enabled}`)
      .join(",") ?? "offline";
  const externalSourceKey =
    props.data?.agents
      .filter((agent) => agent.sourceId)
      .map((agent) => `${agent.sourceId}:${agent.connected}`)
      .join(",") ?? "";
  const sourceKey = `${nativeSourceKey}|${externalSourceKey}`;
  if (props.initialUnified && (props.initialDomainSource || !props.selectedId))
    return (
      <UnifiedWorkspace
        key={`${props.initialDomainSource ?? ""}:${props.selectedId ?? ""}`}
        initialSource={props.initialDomainSource}
        initialSession={props.selectedId}
        defaultAll={!props.initialDomainSource}
      />
    );
  const scope = `${sourceKey}:${JSON.stringify(props.data?.hiddenProjects ?? [])}`;
  const resumeKey =
    !props.selectedId && !props.initialAgent && !props.initialProject
      ? scope
      : undefined;
  return <SessionWorkspace key={scope} {...props} resumeKey={resumeKey} />;
}
function SessionWorkspace({
  data,
  navigate,
  selectedId,
  initialAgent,
  initialProject,
  anchor,
  returnAgent,
  returnTab,
  returnTo,
  initialView,
  projectsAvailable,
  conversationAvailable,
  memoryAvailable,
  resumeKey,
}: SessionProps & { resumeKey?: string }) {
  const { agentFamily, agentProducts, familyNames, isSharedSource } =
    useAgentDirectory();
  const Search = useIcon("search");
  const Panel = useIcon("layout-align-right");
  const epoch = useBackendReadEpoch();
  const [listView, setListView] = useState<SessionListView>(() =>
    lastSessionList &&
    lastSessionList.scope === resumeKey &&
    lastSessionList.epoch === epoch
      ? lastSessionList.view
      : {
          agent: initialAgent ?? "all",
          project: initialProject ?? null,
          status: "all",
          search: "",
          days: "all",
          model: "",
          sort: "updated",
          splitOpen: false,
          splitId: null,
        },
  );
  const {
    agent,
    project,
    status,
    search,
    days,
    model,
    sort,
    splitOpen,
    splitId,
  } = listView;
  const changeListView = <K extends keyof SessionListView>(
    key: K,
    value: SessionListView[K],
  ) => setListView((prev) => ({ ...prev, [key]: value }));
  const deferredSearch = useDeferredValue(search);
  const deferredModel = useDeferredValue(model.trim());
  const { grouped, setGrouped } = useSessionGrouping();
  const [wide, setWide] = useState(
    () => matchMedia("(min-width: 64rem)").matches,
  );
  const [refreshing, setRefreshing] = useState(false);
  const [refreshError, setRefreshError] = useState<string | null>(null);
  const [detailSummary, setDetailSummary] = useState<NativeSession | null>(
    null,
  );
  const cache = useRef(new ReadingCache());
  const queryKey = JSON.stringify([
    agent,
    project,
    status,
    deferredSearch,
    days,
    deferredModel,
    sort,
  ]);
  const [entry, setEntry] = useState({
    id: selectedId,
    query: queryKey,
    relaxing: false,
  });
  const [choice, setChoice] = useState<{
    id: string;
    query: string;
    epoch: symbol;
    route?: string;
  } | null>(null);
  const loader = useCallback(
    (cursor?: string) =>
      sessionsApi.sessions({
        agent: agent === "all" ? undefined : agent,
        query: deferredSearch || undefined,
        ...periodFields(days),
        status: status === "all" ? undefined : status,
        project: project ?? undefined,
        model: deferredModel || undefined,
        sort: sort === "updated" ? undefined : sort,
        cursor,
        includeGateway: true,
      }),
    [agent, deferredSearch, days, deferredModel, sort, project, status],
  );
  const sessions = useNativePage(queryKey, loader, "page");
  useLayoutEffect(() => {
    if (!resumeKey) return;
    // The main list remounts after visiting another workspace section.
    lastSessionList = sessions.scopeInvalid
      ? undefined
      : { scope: resumeKey, epoch, view: listView };
  }, [resumeKey, epoch, listView, sessions.scopeInvalid]);
  const items = sessions.data?.items ?? [];
  const modelChoices = [
    ...new Set(
      [
        ...items.flatMap(({ primaryModel }) =>
          primaryModel ? [primaryModel] : [],
        ),
        ...(data?.providers ?? []).flatMap((provider) =>
          provider.configured ? [provider.model, ...provider.models] : [],
        ),
      ].filter(Boolean),
    ),
  ].sort();
  const hasFilter =
    Boolean(search || model || project) || days !== "all" || status !== "all";
  const readerOpen = splitOpen && wide && items.length > 0;
  const readerId = readerOpen
    ? ((items.find(({ id }) => id === splitId) ?? items[0])?.id ?? null)
    : null;
  useEffect(() => {
    const media = matchMedia("(min-width: 64rem)");
    const sync = () => setWide(media.matches);
    sync();
    media.addEventListener("change", sync);
    return () => media.removeEventListener("change", sync);
  }, []);
  const knownSelection =
    items.some((item) => item.id === selectedId) ||
    (choice !== null &&
      choice.id === selectedId &&
      choice.query === queryKey &&
      choice.epoch === epoch);
  const incoming = selectedId !== undefined && entry.id !== selectedId;
  const confirmedEmpty =
    sessions.data?.total === 0 &&
    ["native_history", "gateway_history"].includes(sessions.data.coverage);
  const targetId =
    incoming || entry.relaxing
      ? selectedId
      : choice?.query === queryKey &&
          choice.epoch === epoch &&
          choice.route === selectedId
        ? choice.id
        : selectedId;
  const explicitAgent = targetId?.split(":")[0];
  const sourceEnabled = data?.sessionSources.some(
    (s) => s.enabled && s.agentId === explicitAgent,
  );
  const selectedInList = items.some((s) => s.id === targetId);
  const requestedRequests =
    initialView === "requests" && targetId === selectedId;
  const retainedChoice =
    choice?.query === queryKey &&
    choice.epoch === epoch &&
    choice.id === targetId;
  const requestedVisible =
    targetId &&
    (!confirmedEmpty || requestedRequests) &&
    !sessions.scopeInvalid &&
    (sourceEnabled ||
      selectedInList ||
      requestedRequests ||
      (retainedChoice && detailSummary?.status === "observed")) &&
    (incoming ||
      entry.relaxing ||
      agent === "all" ||
      agent === "unknown" ||
      explicitAgent === agentFamily(agent)) &&
    (incoming ||
      entry.relaxing ||
      selectedInList ||
      retainedChoice ||
      (!hasFilter && entry.query === queryKey && entry.id === selectedId));
  const effectiveId = sessions.scopeInvalid
    ? undefined
    : requestedVisible
      ? targetId
      : undefined;
  const selectedSourceEnabled =
    effectiveId &&
    data?.sessionSources.some(
      (s) => s.enabled && s.agentId === effectiveId.split(":")[0],
    );
  const selectedSession =
    items.find((s) => s.id === effectiveId) ??
    (retainedChoice && detailSummary?.id === effectiveId
      ? detailSummary
      : null);
  const showRequests =
    selectedSession?.status === "observed" ||
    (initialView === "requests" && effectiveId === selectedId);
  const canReadConversation = Boolean(
    selectedSourceEnabled && selectedSession?.status !== "observed",
  );
  const {
    desktopList,
    expandedProjects,
    expandProjects,
    rememberScroll,
    turn,
  } = useSessionPosition({
    scope: queryKey,
    epoch,
    pages: sessions,
    drawer: false,
    selected: effectiveId,
    summaryId: detailSummary?.id,
  });
  const onSummary = useCallback(
    (session: NativeSession) => {
      setDetailSummary(session);
      setChoice({ id: session.id, query: queryKey, epoch, route: selectedId });
    },
    [queryKey, epoch, selectedId],
  );
  useEffect(() => {
    if (selectedSession?.status === "observed" && !retainedChoice)
      onSummary(selectedSession);
  }, [selectedSession, retainedChoice, onSummary]);
  useEffect(() => {
    const conflict =
      selectedId &&
      agent !== "all" &&
      agent !== "unknown" &&
      selectedId.split(":")[0] !== agentFamily(agent);
    if (entry.id === selectedId && !conflict) {
      if (entry.relaxing && entry.query === queryKey)
        setEntry({ ...entry, relaxing: false });
      return;
    }
    if (selectedId && !knownSelection && (hasFilter || agent !== "all")) {
      setListView((view) => ({
        ...view,
        search: "",
        days: "all",
        agent: "all",
        model: "",
      }));
      setEntry({
        id: selectedId,
        query: JSON.stringify(["all", "", "all", "", sort]),
        relaxing: true,
      });
    } else setEntry({ id: selectedId, query: queryKey, relaxing: false });
  }, [
    selectedId,
    queryKey,
    entry,
    hasFilter,
    agent,
    agentFamily,
    knownSelection,
    sort,
  ]);
  useEffect(() => {
    if (sessions.scopeInvalid) {
      cache.current = new ReadingCache();
    }
  }, [sessions.scopeInvalid]);
  const linkFor = useCallback(
    (id: string, view?: "requests") =>
      sessionLink(id, {
        agent: agent === "all" ? undefined : agent,
        from: returnAgent,
        tab: returnTab,
        returnTo,
        view,
      }),
    [agent, returnAgent, returnTab, returnTo],
  );
  const openSession = (id: string, view?: "requests") => {
    window.location.hash = linkFor(id, view);
  };
  const rowHref = useCallback(
    (session: NativeSession) =>
      session.externalSourceId
        ? `#/sessions/${encodeURIComponent(session.id)}?scope=unified&source=${encodeURIComponent(session.externalSourceId)}`
        : `#${linkFor(session.id, session.status === "observed" ? "requests" : undefined)}`,
    [linkFor],
  );
  const refresh = async () => {
    if (refreshing) return;
    setRefreshing(true);
    setRefreshError(null);
    try {
      await sessionsApi.refreshSessions();
      await sessions.invalidate();
    } catch (reason) {
      setRefreshError(
        reason instanceof Error ? reason.message : String(reason),
      );
    } finally {
      setRefreshing(false);
    }
  };
  const groups = useMemo(
    () =>
      grouped
        ? groupSessionsByProject(sessions.data?.items ?? [])
        : new Map<string, NativeSession[]>(),
    [grouped, sessions.data?.items],
  );
  const toolbar = (
    <>
      <PageContentHeader className="min-h-11 px-3.5 py-1.5">
        <div className="flex items-center gap-2">
          <PageTitle>会话与任务流</PageTitle>
          <Badge size="sm">
            {number(sessions.scopeInvalid ? undefined : sessions.data?.total)}
          </Badge>
        </div>
        {(conversationAvailable || (wide && items.length > 0)) && (
          <PageActions>
            {wide && items.length > 0 && (
              <Button
                variant="tertiary"
                size="sm"
                leadingIcon={Panel}
                aria-expanded={readerOpen}
                onClick={() =>
                  setListView((view) => ({
                    ...view,
                    splitOpen: !view.splitOpen,
                  }))
                }
              >
                {readerOpen ? "收起阅读器" : "展开阅读器"}
              </Button>
            )}
            {conversationAvailable && (
              <AgentConversation
                onFinished={() => void refresh()}
                onOpen={openSession}
              />
            )}
          </PageActions>
        )}
      </PageContentHeader>
      <div
        data-session-toolbar
        className="shrink-0 space-y-1.5 border-b border-border bg-surface-base px-3.5 py-1"
      >
        <div className="flex flex-wrap items-center gap-1.5">
          <Tabs
            value={status}
            onValueChange={(value) => changeListView("status", value)}
            variant="segment"
            color="default"
          >
            <TabsList
              aria-label="会话状态"
              className="m-0 rounded-lg bg-surface-raised p-0.5"
            >
              <TabItem value="all" label="全部" />
              <TabItem value="running" label="进行中" />
              <TabItem value="ended" label="已结束" />
            </TabsList>
          </Tabs>
          <InputGroup size="sm" className="min-w-40 flex-1">
            <InputGroupAddon>
              <Search />
            </InputGroupAddon>
            <InputGroupInput
              aria-label="搜索会话"
              placeholder="搜索会话标题、项目或分支…"
              maxLength={300}
              value={search}
              onChange={(event) => {
                changeListView("search", event.target.value);
              }}
            />
          </InputGroup>
          <div className="flex flex-wrap items-center gap-1.5">
            <SessionProjectFilter
              value={project}
              onChange={(value) => changeListView("project", value)}
              label="筛选会话项目"
            />
            <Select
              size="sm"
              value={agent}
              onValueChange={(value) => changeListView("agent", value)}
            >
              <SelectTrigger
                aria-label="筛选会话 Agent"
                wrapperClassName="min-w-0"
                className="w-full min-w-0 max-w-36"
                contentSized
              />
              <SelectContent>
                <SelectItem value="all">全部 Agents</SelectItem>
                {agentProducts.map((p) => (
                  <SelectItem key={p.id} value={p.id}>
                    {p.name}
                  </SelectItem>
                ))}
                <SelectItem value="unknown">客户端来源未知</SelectItem>
                {isSharedSource(agent) && (
                  <SelectItem value={agent}>{familyNames[agent]}</SelectItem>
                )}
                {agent.endsWith("-unknown") && (
                  <SelectItem value={agent}>
                    {familyNames[agent.slice(0, -8)]?.replace(
                      " · 全部客户端",
                      "",
                    ) ?? agent.slice(0, -8)}{" "}
                    · 客户端来源未知
                  </SelectItem>
                )}
              </SelectContent>
            </Select>
            <div className="w-31">
              <Combobox<string>
                size="sm"
                items={["全部模型", ...modelChoices]}
                inputValue={model}
                value={model || null}
                onInputValueChange={(value, details) => {
                  if (
                    details.reason === "input-change" ||
                    details.reason === "input-clear"
                  )
                    changeListView("model", value);
                }}
                onValueChange={(value) =>
                  changeListView(
                    "model",
                    value === "全部模型" ? "" : (value ?? ""),
                  )
                }
              >
                <ComboboxInput
                  aria-label="筛选会话模型"
                  triggerAriaLabel="展开模型筛选"
                  placeholder="全部模型"
                  maxLength={160}
                />
                <ComboboxContent>
                  <ComboboxEmpty>按输入的模型名称查询</ComboboxEmpty>
                  <ComboboxList>
                    {(value: string) => (
                      <ComboboxItem key={value} value={value}>
                        {value}
                      </ComboboxItem>
                    )}
                  </ComboboxList>
                </ComboboxContent>
              </Combobox>
            </div>
          </div>
          <div className="ml-auto flex flex-wrap items-center gap-1.5">
            <SessionDateFilter
              value={days}
              onChange={(value) => changeListView("days", value)}
            />
            <Select
              size="sm"
              value={sort}
              onValueChange={(value) =>
                changeListView("sort", value as SessionSort)
              }
            >
              <SelectTrigger
                aria-label="会话排序方式"
                wrapperClassName="min-w-0"
                className="w-full min-w-0"
                contentSized
              />
              <SelectContent>
                <SelectItem value="updated">按最近活动 ↓</SelectItem>
                <SelectItem value="tokens">按 Token 消耗 ↓</SelectItem>
                <SelectItem value="cache">按缓存命中率 ↓</SelectItem>
                <SelectItem value="duration">按持续耗时 ↓</SelectItem>
              </SelectContent>
            </Select>
            <ExtensionSlot points={["sessions.toolbar.actions"]} />
            <Popover>
              <PopoverTrigger
                render={
                  <Button variant="ghost" size="sm">
                    列表选项
                  </Button>
                }
              />
              <PopoverContent className="space-y-2">
                <Tabs
                  value={grouped ? "project" : "time"}
                  onValueChange={(value) => setGrouped(value === "project")}
                  variant="segment"
                  color="default"
                >
                  <TabsList aria-label="会话排列">
                    <TabItem value="project" label="按项目分组" />
                    <TabItem value="time" label="按时间排序" />
                  </TabsList>
                </Tabs>
                <Button
                  variant="ghost"
                  size="sm"
                  loading={refreshing}
                  onClick={() => void refresh()}
                >
                  重新检查来源
                </Button>
              </PopoverContent>
            </Popover>
          </div>
        </div>
        {data?.sessionSources.some(
          (s) => s.enabled && ["pending", "scanning"].includes(s.status),
        ) && (
          <p role="status" className="text-label text-fg-subtle">
            正在读取会话…
          </p>
        )}
      </div>
    </>
  );
  const sidebar = (listRef: RefObject<HTMLDivElement | null>) => (
    <aside
      aria-label="会话列表"
      className="flex min-h-0 min-w-0 flex-1 flex-col"
    >
      <div
        ref={listRef}
        aria-label="会话列表滚动区域"
        tabIndex={0}
        className="min-h-0 flex-1 overflow-y-auto [overflow-anchor:none]"
        aria-busy={sessions.loading}
        onScroll={(event) => rememberScroll(event.currentTarget.scrollTop)}
      >
        {grouped ? (
          <Accordion
            type="multiple"
            value={expandedProjects}
            onValueChange={expandProjects}
            className="w-full p-2"
          >
            {[...groups].map(([path, group]) => (
              <AccordionItem key={path} value={path}>
                <div className="flex items-center gap-2">
                  <AccordionTrigger className="min-w-0 flex-1">
                    <span className="truncate">
                      {group[0].projectHidden
                        ? path
                        : (group[0].projectName ?? path)}{" "}
                      · 本页 {group.length} 个会话
                    </span>
                  </AccordionTrigger>
                  {projectsAvailable &&
                    group[0].projectId &&
                    !group[0].projectHidden && (
                      <Button variant="tertiary" size="sm" asChild>
                        <a
                          href={`#/projects/${encodeURIComponent(group[0].projectId)}`}
                          onClick={(event) => event.stopPropagation()}
                        >
                          项目监控
                        </a>
                      </Button>
                    )}
                </div>
                <AccordionContent>
                  <SessionRecords
                    items={group}
                    href={rowHref}
                    compact={readerOpen || !wide}
                    selectedId={readerId ?? undefined}
                    onSelect={
                      readerOpen
                        ? (session) => changeListView("splitId", session.id)
                        : undefined
                    }
                  />
                </AccordionContent>
              </AccordionItem>
            ))}
          </Accordion>
        ) : items.length > 0 ? (
          <SessionRecords
            items={items}
            href={rowHref}
            flush
            compact={readerOpen || !wide}
            selectedId={readerId ?? undefined}
            onSelect={
              readerOpen
                ? (session) => changeListView("splitId", session.id)
                : undefined
            }
          />
        ) : null}
        {!sessions.loading && sessions.data && items.length === 0 && (
          <ConnectionEmpty
            compact
            title={
              hasFilter || agent !== "all"
                ? "没有匹配会话"
                : sessions.data.coverage === "partial"
                  ? "会话列表尚未完成核查"
                  : sessions.data.coverage === "not_connected"
                    ? "尚未读取会话"
                    : sessions.data.coverage === "native_history"
                      ? "没有匹配会话"
                      : "暂无会话记录"
            }
            description={
              hasFilter || agent !== "all"
                ? "可调整搜索、Agent、日期或模型。"
                : "有会话标识的模型请求会自动出现在这里。客户端保存的对话可在 Agents 中授权读取。"
            }
            action={hasFilter || agent !== "all" ? "清除筛选" : "查看 Agents"}
            onAction={() => {
              if (hasFilter || agent !== "all") {
                setListView((view) => ({
                  ...view,
                  search: "",
                  days: "all",
                  agent: "all",
                  model: "",
                }));
              } else navigate("agents");
            }}
          />
        )}
        {sessions.loading && !sessions.data && (
          <p role="status" className="p-4 text-body text-fg-muted">
            正在读取会话列表…
          </p>
        )}
      </div>
      <SessionPagination
        loading={sessions.loading}
        previous={sessions.previousCursors.length > 0}
        next={Boolean(sessions.data?.nextCursor)}
        first={sessions.cursor === undefined}
        count={items.length}
        total={sessions.scopeInvalid ? undefined : sessions.data?.total}
        partial={sessions.data?.coverage === "partial"}
        missingCounts={sessions.data?.missingCounts}
        onNext={() => turn("next")}
        onPrevious={() => turn("previous")}
        onFirst={() => turn("first")}
      />
      {(sessions.error || refreshError) && (
        <div className="shrink-0 space-y-2 border-t border-border p-3">
          <p role="alert" className="text-label text-fg-muted">
            {sessions.error ?? refreshError}
          </p>
          <Button
            variant="tertiary"
            size="sm"
            onClick={() => void sessions.reload()}
          >
            刷新列表
          </Button>
        </div>
      )}
    </aside>
  );
  if (!selectedId) {
    if (!readerOpen)
      return (
        <>
          {toolbar}
          {sidebar(desktopList)}
        </>
      );
    const activeSplitId = readerId;
    const splitSession = items.find((s) => s.id === activeSplitId) ?? null;
    const splitSourceEnabled =
      activeSplitId &&
      data?.sessionSources.some(
        (s) => s.enabled && s.agentId === activeSplitId.split(":")[0],
      );
    const splitCanRead = Boolean(
      splitSourceEnabled && splitSession?.status !== "observed",
    );
    return (
      <>
        {toolbar}
        <ResizablePanelGroup orientation="horizontal" className="flex-1">
          <ResizablePanel
            defaultSize="43.6%"
            minSize="28%"
            className="flex flex-col"
          >
            {sidebar(desktopList)}
          </ResizablePanel>
          <ResizableHandle withHandle />
          <ResizablePanel
            defaultSize="56.4%"
            minSize="32%"
            className="flex flex-col"
          >
            {activeSplitId && splitSession?.externalSourceId ? (
              <UnifiedWorkspace
                key={`${splitSession.externalSourceId}:${splitSession.id}`}
                initialSource={splitSession.externalSourceId}
                initialSession={splitSession.id}
              />
            ) : activeSplitId && splitCanRead ? (
              <ConversationReader
                conversationAvailable={conversationAvailable}
                memoryAvailable={memoryAvailable}
                key={activeSplitId}
                embedded
                id={activeSplitId}
                summary={splitSession}
                requestsActive={false}
                onRequestsChange={(active) =>
                  openSession(activeSplitId, active ? "requests" : undefined)
                }
                cache={cache.current}
                onSummary={onSummary}
              />
            ) : activeSplitId && splitSession?.status === "observed" ? (
              <SessionRequests
                key={activeSplitId}
                id={activeSplitId}
                title={splitSession.title}
              />
            ) : (
              <section
                aria-label="会话预览"
                className="flex min-h-0 flex-1 items-center justify-center p-6"
              >
                <ConnectionEmpty
                  compact
                  title={activeSplitId ? "所选会话暂不可读" : "选择会话预览"}
                  description={
                    activeSplitId
                      ? undefined
                      : "选择左侧会话行可预览，点击标题可打开独立标签。"
                  }
                  icon="message-circle"
                />
              </section>
            )}
          </ResizablePanel>
        </ResizablePanelGroup>
      </>
    );
  }
  return (
    <div className="flex min-h-0 min-w-0 flex-1 flex-col">
      {effectiveId && canReadConversation ? (
        <ConversationReader
          conversationAvailable={conversationAvailable}
          memoryAvailable={memoryAvailable}
          key={effectiveId}
          id={effectiveId}
          summary={selectedSession}
          requestsActive={showRequests}
          onRequestsChange={(active) =>
            openSession(effectiveId, active ? "requests" : undefined)
          }
          anchor={selectedId === effectiveId ? anchor : undefined}
          initialView={
            selectedId === effectiveId && initialView !== "requests"
              ? initialView
              : undefined
          }
          cache={cache.current}
          onSummary={onSummary}
          returnAgent={returnAgent}
          returnTab={returnTab}
          returnTo={returnTo}
        />
      ) : effectiveId && showRequests ? (
        <SessionRequests
          key={effectiveId}
          id={effectiveId}
          title={selectedSession?.title}
          returnTo={returnTo}
        />
      ) : (
        <section
          aria-label="会话内容"
          className="min-h-0 flex-1 overflow-y-auto"
        >
          <ConnectionEmpty
            title={sessions.loading ? "正在读取会话" : "会话暂不可读"}
            action="查看 Agents"
            onAction={() => navigate("agents")}
            icon="message-circle"
          />
        </section>
      )}
    </div>
  );
}
import { ExtensionSlot } from "@/features/plugins/extension-slot";
