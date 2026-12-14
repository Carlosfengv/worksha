import {
  Accordion,
  AccordionContent,
  AccordionItem,
  AccordionTrigger,
} from "@/components/ui/accordion";
import { TabItem, Tabs, TabsList } from "@/components/ui/tabs";
import { useSessionGrouping } from "@/features/sessions/hooks/use-session-grouping";
import { groupSessionsByProject } from "@/features/sessions/session-collections";
import { useWorkspaceNavigation } from "@/shared/hooks/use-workspace-navigation";
import { ExtensionSlot } from "@/features/plugins/extension-slot";
import { useDeferredValue, useEffect, useMemo, useState } from "react";
import type { ColumnDef } from "@tanstack/react-table";
import { Button } from "@/components/ui/button";
import { Checkbox } from "@/components/ui/checkbox";
import { DataTable, useDataTable } from "@/shared/ui/data-table";
import { Input } from "@/components/ui/input";
import { useSharedRead, useSharedQuery } from "@/shared/hooks/use-shared-read";
import { useBackendReadEpoch } from "@/shared/hooks/use-backend-read-epoch";
import { formatDateTime } from "@/shared/lib/date-time";
import {
  domainDirectoryResource,
  unifiedConversationResource,
  unifiedSessionsResource,
} from "./queries";
import type {
  QueryScope,
  SessionItem,
  UnifiedCatalog,
  UnifiedSessionPage,
} from "./types";
import { FactWorkspace } from "./fact-workspace";
import { MessageText } from "./message-text";
import { ActivityWorkspace } from "./activity-workspace";
import { RequestWorkspace } from "./request-workspace";
import { ANTIGRAVITY_PLUGIN_ID } from "@/features/plugins/bundled-sources";
import { ReplyUsageSummary, ResponseUsage, TurnUsage } from "./response-usage";

export const domainNumber = (value: string | null | undefined) =>
  value === null || value === undefined
    ? "未知"
    : BigInt(value).toLocaleString("zh-CN");
const stateNames: Record<string, string> = {
  authorized: "已授权",
  required: "待授权",
  revoked: "授权已失效",
  unread: "未读取",
  current: "已读取",
  stale: "已过期",
  failed: "读取失败",
  complete: "范围已核查",
  partial: "范围不完整",
  unavailable: "范围不可用",
};
const sessionHref = (item: SessionItem) =>
  `#/sessions/${encodeURIComponent(item.record.id)}?scope=unified&source=${encodeURIComponent(item.sourceId)}`;

type Products = UnifiedCatalog["catalog"]["products"];

function sessionClient(item: SessionItem, products: Products) {
  const names = products
    .filter(
      (p) =>
        p.sourceId === item.sourceId && item.record.productIds.includes(p.id),
    )
    .map((p) => p.displayName);
  if (
    item.record.unknownClient ||
    !names.length ||
    names.length < item.record.productIds.length
  )
    names.push("客户端未知");
  return names.join(" / ");
}

const columnsFor = (products: Products): ColumnDef<SessionItem>[] => [
  {
    id: "title",
    header: "会话",
    cell: ({ row }) => (
      <div className="max-w-80 whitespace-normal break-words">
        <a
          href={sessionHref(row.original)}
          data-workspace-resource
          data-workspace-title={row.original.record.title}
          className="font-medium hover:underline"
        >
          {row.original.record.title}
        </a>
        <p className="text-label text-fg-muted">
          {formatDateTime(
            row.original.record.updatedAt ?? row.original.record.createdAt,
          )}{" "}
          · {domainNumber(row.original.record.usage.totalTokens)} Token
        </p>
      </div>
    ),
  },
  {
    id: "source",
    header: "来源",
    cell: ({ row }) => (
      <span
        title={row.original.sourceId}
        className="block max-w-48 whitespace-normal break-words text-label"
      >
        {sessionClient(row.original, products)}
      </span>
    ),
  },
];
export function UnifiedWorkspace({
  initialSource,
  initialSession,
  initialProduct,
  defaultAll = false,
  manageHref = "#/plugins",
}: {
  initialSource?: string;
  initialSession?: string;
  initialProduct?: string;
  defaultAll?: boolean;
  manageHref?: string;
}) {
  const directory = useSharedRead(domainDirectoryResource);
  const epoch = useBackendReadEpoch();
  const [identity, setIdentity] = useState({ epoch, revision: 0 });
  if (identity.epoch !== epoch)
    setIdentity({ epoch, revision: identity.revision + 1 });
  const [selection, setSelection] = useState<string[] | null>(
    initialSource ? [initialSource] : defaultAll ? null : [],
  );
  const sources = useMemo(
    () =>
      selection ??
      (directory.data?.catalog.sources ?? []).slice(0, 16).map((s) => s.id),
    [selection, directory.data],
  );
  const [search, setSearch] = useState("");
  const [choosing, setChoosing] = useState(!initialSource);
  const names = useMemo(
    () =>
      Object.fromEntries(
        (directory.data?.catalog.sources ?? []).map((s) => [
          s.id,
          directory.data?.catalog.products
            .filter((p) => p.sourceId === s.id)
            .map((p) => p.displayName)
            .join(" / ") || s.id,
        ]),
      ),
    [directory.data],
  );
  const query = useDeferredValue(search);
  const ids = useMemo(
    () =>
      sources
        .filter((id) =>
          directory.data?.catalog.sources.some((s) => s.id === id),
        )
        .sort(),
    [sources, directory.data],
  );
  const builtinIds = new Set(
    directory.data?.catalog.providers
      .filter((p) => p.executionKind === "builtin")
      .map((p) => p.providerKey),
  );
  const builtinCount = ids.filter((id) =>
    directory.data?.catalog.sources.some(
      (s) => s.id === id && builtinIds.has(s.providerKey),
    ),
  ).length;
  const scope: QueryScope = {
    kind: builtinCount
      ? builtinCount === ids.length
        ? "builtin"
        : "combined"
      : "external",
    sourceIds: ids,
  };
  return (
    <section aria-label="统一来源会话" className="flex h-full min-h-0 flex-col">
      {!initialSession && (
        <div className="shrink-0 space-y-2 border-b border-border p-2">
          {!initialProduct && (
            <details
              open={choosing}
              onToggle={(event) => setChoosing(event.currentTarget.open)}
            >
              <summary className="cursor-pointer text-label font-medium">
                选择来源 · 已选 {ids.length} 个
              </summary>
              <div
                className="flex max-h-24 flex-wrap gap-3 overflow-y-auto py-2"
                aria-label="统一会话来源选择"
              >
                {directory.data?.catalog.sources.map((source) => (
                  <label
                    key={source.id}
                    className="flex min-w-0 items-center gap-2 text-label"
                  >
                    <Checkbox
                      checked={sources.includes(source.id)}
                      disabled={
                        !sources.includes(source.id) && sources.length >= 16
                      }
                      onCheckedChange={(checked) =>
                        setSelection((old) => {
                          const current = old ?? sources;
                          return checked === true
                            ? [...new Set([...current, source.id])]
                            : current.filter((id) => id !== source.id);
                        })
                      }
                    />
                    <span className="break-words">
                      {names[source.id]} ·{" "}
                      {stateNames[source.status.authorization]}
                    </span>
                  </label>
                ))}
                <Button asChild variant="tertiary" size="sm">
                  <a href="#/agents">管理原生来源</a>
                </Button>
              </div>
              <p className="text-label text-fg-subtle">
                普通查询不会刷新来源；会话累计用量不计作模型调用次数。
              </p>
              {defaultAll && (
                <Button asChild variant="tertiary" size="sm">
                  <a href="#/sessions?scope=local">管理本机客户端会话</a>
                </Button>
              )}
            </details>
          )}
          <div className="flex min-w-0 items-center gap-2">
            <Input
              aria-label="搜索统一会话"
              value={search}
              onChange={(e) => setSearch(e.target.value)}
              placeholder="搜索会话标题或来源记录 ID"
            />
            <Button
              variant="tertiary"
              size="sm"
              onClick={() => void directory.invalidate()}
            >
              重读目录
            </Button>
            <Button asChild variant="tertiary" size="sm">
              <a href={manageHref}>管理授权</a>
            </Button>
            <ExtensionSlot points={["sessions.toolbar.actions"]} />
          </div>
          {directory.loading && !directory.data && (
            <p role="status" className="text-label text-fg-muted">
              正在读取来源目录…
            </p>
          )}
          {(directory.error || directory.data?.externalProblem) && (
            <p role="alert" className="text-label text-fg-muted">
              扩展目录暂不可用。{directory.error}
            </p>
          )}
        </div>
      )}
      {ids.length ? (
        <UnifiedPane
          key={`${identity.revision}:${directory.data?.catalog.revision}:${JSON.stringify(scope)}:${query}`}
          scope={scope}
          search={query}
          names={names}
          products={directory.data?.catalog.products ?? []}
          productId={initialProduct ?? null}
          directSession={
            initialSession &&
            initialSource &&
            ids.length === 1 &&
            ids[0] === initialSource
              ? { id: initialSession, sourceId: initialSource }
              : undefined
          }
        />
      ) : (
        <p className="p-4 text-body text-fg-muted">
          请选择要查询的来源。未授权来源保留不可用状态。
        </p>
      )}
    </section>
  );
}
function UnifiedPane({
  scope,
  search,
  names,
  products,
  productId,
  directSession,
}: {
  scope: QueryScope;
  search: string;
  names: Record<string, string>;
  products: Products;
  productId: string | null;
  directSession?: { id: string; sourceId: string };
}) {
  const [trail, setTrail] = useState<
    { snapshotToken: string | null; cursor: string | null }[]
  >([{ snapshotToken: null, cursor: null }]);
  const selected = directSession?.id;
  const [retryItem, setRetryItem] = useState<SessionItem | null>(null);
  const [facts, setFacts] = useState<{ sessionId: string | null } | null>(null);
  const [activity, setActivity] = useState<{ sessionId: string | null } | null>(
    null,
  );
  const [requests, setRequests] = useState<{ sessionId: string | null } | null>(
    null,
  );
  const current = trail[trail.length - 1];
  const parameters = {
    scope,
    filter: { query: search || null, productId, days: null },
  };
  const head = useSharedQuery(unifiedSessionsResource, {
    ...parameters,
    snapshotToken: null,
    cursor: null,
  });
  const paged = useSharedQuery(
    unifiedSessionsResource,
    { ...parameters, ...current },
    current.snapshotToken !== null,
  );
  const resource = current.snapshotToken === null ? head : paged;
  const page = resource.error || resource.loading ? null : resource.data;
  const rows = useMemo(() => page?.items ?? [], [page]);
  const listed = rows.find((r) => r.record.id === selected);
  // The same session can be outside the new first page. The conversation
  // endpoint checks membership in the refreshed scope before returning text.
  const active =
    listed ??
    (page?.nextCursor &&
    retryItem &&
    retryItem.record.id === selected &&
    page.sourceStates.some(
      (s) =>
        s.sourceId === retryItem.sourceId &&
        s.authorization === "authorized" &&
        s.coverage !== "unavailable",
    )
      ? retryItem
      : null);
  // The frozen conversation endpoint rechecks exact membership and authorization
  // even when the linked session falls outside the first page.
  const linked = directSession;
  const direct =
    linked &&
    page?.sourceStates.some(
      (source) =>
        source.sourceId === linked.sourceId &&
        source.authorization === "authorized" &&
        source.coverage !== "unavailable",
    )
      ? linked
      : undefined;
  const activeId = active?.record.id ?? direct?.id;
  const activeSource = active?.sourceId ?? direct?.sourceId;
  const { grouped, setGrouped } = useSessionGrouping();
  const { setTitle } = useWorkspaceNavigation();
  useEffect(() => {
    if (directSession && active?.record.title) setTitle(active.record.title);
  }, [active?.record.title, directSession, setTitle]);
  const groups = useMemo(
    () =>
      groupSessionsByProject(
        rows.map((item) => ({
          ...item,
          // Unified facts expose an opaque project reference, never a local path.
          projectPath: item.record.projectRef ?? null,
          projectHidden: false,
        })),
      ),
    [rows],
  );
  const refresh = (item: SessionItem | null = null) => {
    setTrail([{ snapshotToken: null, cursor: null }]);
    setRetryItem(item);
    void head.invalidate();
  };
  if (requests)
    return (
      <RequestWorkspace
        scope={scope}
        productId={productId}
        sessionId={requests.sessionId}
        names={names}
        onClose={() => setRequests(null)}
      />
    );
  if (activity)
    return (
      <ActivityWorkspace
        scope={scope}
        productId={productId}
        sessionId={activity.sessionId}
        names={names}
        onClose={() => setActivity(null)}
      />
    );
  if (facts)
    return (
      <FactWorkspace
        scope={scope}
        sessionId={facts.sessionId}
        names={names}
        onClose={() => setFacts(null)}
      />
    );
  return (
    <div className="flex min-h-0 flex-1 flex-col">
      {page && (
        <div
          tabIndex={0}
          aria-label="统一范围统计"
          className="max-h-24 shrink-0 space-y-1 overflow-y-auto border-b border-border p-2 text-label"
        >
          <p>
            {stateNames[page.coverage]} · 查询于 {formatDateTime(page.asOf)}
          </p>
          {page.sourceStates.map((s) => (
            <p key={s.sourceId} className="break-all text-fg-muted">
              {names[s.sourceId] ?? s.sourceId}：{stateNames[s.authorization]} ·{" "}
              {stateNames[s.freshness]}
              {s.problem ? " · 需要核查来源状态" : ""}
            </p>
          ))}
          <SourceSummaries page={page} names={names} />
        </div>
      )}
      {resource.error && (
        <div role="alert" className="shrink-0 space-y-2 p-3 text-label">
          <p>{resource.error}</p>
          <Button variant="tertiary" onClick={() => refresh(retryItem)}>
            重新查询当前范围
          </Button>
        </div>
      )}
      <div className="flex min-h-0 flex-1 flex-col overflow-hidden">
        {!directSession && (
          <div className="flex min-h-0 min-w-0 flex-col">
            <Tabs
              value={grouped ? "project" : "time"}
              onValueChange={(value) => setGrouped(value === "project")}
              variant="segment"
              color="default"
              className="p-2"
            >
              <TabsList aria-label="会话排列">
                <TabItem value="project" label="按项目分组" />
                <TabItem value="time" label="按时间排序" />
              </TabsList>
            </Tabs>
            <div className="min-h-0 flex-1 overflow-y-auto">
              {grouped && groups.size ? (
                <Accordion
                  key={trail.at(-1)?.cursor ?? "first"}
                  type="multiple"
                  defaultValue={[...groups.keys()]}
                  className="w-full p-2"
                >
                  {[...groups].map(([ref, items], index) => (
                    <AccordionItem key={ref} value={ref}>
                      <AccordionTrigger>
                        {ref === "项目未知" ? ref : `项目 ${index + 1}`} · 本页{" "}
                        {items.length} 个会话
                      </AccordionTrigger>
                      <AccordionContent>
                        <UnifiedSessionTable
                          products={products}
                          items={items}
                        />
                      </AccordionContent>
                    </AccordionItem>
                  ))}
                </Accordion>
              ) : (
                <UnifiedSessionTable
                  products={products}
                  items={rows}
                  loading={resource.loading && !page}
                  complete={page?.coverage === "complete"}
                />
              )}
            </div>
            <div className="flex shrink-0 flex-wrap items-center gap-2 border-t border-border p-2">
              <Button
                variant="tertiary"
                size="sm"
                disabled={resource.loading || trail.length < 2}
                onClick={() => {
                  setTrail((old) => old.slice(0, -1));
                  setRetryItem(null);
                }}
              >
                上一页会话
              </Button>
              <Button
                variant="tertiary"
                size="sm"
                disabled={resource.loading || !page?.nextCursor}
                onClick={() => {
                  const nextCursor = page?.nextCursor;
                  if (page && nextCursor) {
                    setTrail((old) => [
                      ...old.map((p) => ({
                        ...p,
                        snapshotToken: page.snapshotToken,
                      })),
                      {
                        snapshotToken: page.snapshotToken,
                        cursor: nextCursor,
                      },
                    ]);
                    setRetryItem(null);
                  }
                }}
              >
                下一页会话
              </Button>
              <Button variant="tertiary" size="sm" onClick={() => refresh()}>
                重新查询
              </Button>
              <Button
                variant="tertiary"
                size="sm"
                onClick={() => setFacts({ sessionId: activeId ?? null })}
              >
                {activeId ? "查看此会话项目与响应" : "查看项目与响应事实"}
              </Button>
              <Button
                variant="tertiary"
                size="sm"
                onClick={() => setActivity({ sessionId: activeId ?? null })}
              >
                {activeId ? "查看此会话活动" : "查看活动快照"}
              </Button>
              <span className="text-label text-fg-muted">
                <Button
                  variant="tertiary"
                  size="sm"
                  onClick={() => setRequests({ sessionId: activeId ?? null })}
                >
                  {activeId ? "查看此会话请求" : "查看统一请求"}
                </Button>
              </span>
              <span className="text-label text-fg-muted">
                本页 {rows.length} 个
              </span>
            </div>
          </div>
        )}
        {directSession &&
          (page && activeId && activeSource ? (
            <UnifiedBody
              key={`${page.snapshotToken}:${activeId}`}
              item={active}
              sessionId={activeId}
              scope={scope}
              snapshotToken={page.snapshotToken}
              sourceName={
                active ? sessionClient(active, products) : activeSource
              }
              onRetry={() => refresh(active)}
            />
          ) : (
            <p
              className="p-4 text-body text-fg-muted"
              role={retryItem || linked ? "status" : undefined}
            >
              {retryItem || linked
                ? resource.loading
                  ? "正在刷新会话快照…"
                  : "当前快照中无法读取原会话，请检查来源状态或重新选择会话。"
                : "此会话暂不可读取。"}
            </p>
          ))}
      </div>
    </div>
  );
}
function UnifiedSessionTable({
  products,
  items,
  loading,
  complete,
}: {
  products: Products;
  items: SessionItem[];
  loading?: boolean;
  complete?: boolean;
}) {
  const columns = useMemo(() => columnsFor(products), [products]);
  const { table } = useDataTable({
    data: items,
    columns,
    getRowId: (row) => row.record.id,
    manualPagination: true,
    manualSorting: true,
    manualFiltering: true,
    enableSorting: false,
    enableRowSelection: false,
    enableHiding: false,
  });
  return (
    <DataTable
      table={table}
      showPagination={false}
      isLoading={loading}
      loadingMessage="正在查询统一会话"
      emptyMessage={complete ? "没有匹配会话" : "当前范围尚无可读会话"}
      onRowActivate={({ original }) => {
        window.location.hash = sessionHref(original);
      }}
    />
  );
}
function SourceSummaries({
  page,
  names,
}: {
  page: UnifiedSessionPage;
  names: Record<string, string>;
}) {
  return (
    <div className="space-y-1">
      {page.sourceSummaries.map((s) => (
        <p key={s.sourceId} className="break-all">
          {names[s.sourceId] ?? s.sourceId}：{domainNumber(s.sessions)} 个会话 ·
          已知会话累计 {domainNumber(s.usage.totalTokens)} Token ·{" "}
          {domainNumber(s.knownUsageSessions)} 个会话有已知用量
        </p>
      ))}
      {page.overlapUnknown && (
        <p className="text-fg-muted">
          各来源保留独立小计，跨来源重叠情况未知。
        </p>
      )}
    </div>
  );
}
function UnifiedBody({
  item,
  sessionId,
  scope,
  snapshotToken,
  sourceName,
  onRetry,
}: {
  item: SessionItem | null;
  sessionId: string;
  scope: QueryScope;
  snapshotToken: string;
  sourceName: string;
  onRetry: () => void;
}) {
  const [cursors, setCursors] = useState<(string | null)[]>([null]);
  const resource = useSharedQuery(unifiedConversationResource, {
    sessionId,
    snapshotToken,
    cursor: cursors[cursors.length - 1],
    anchor: null,
  });
  const body =
    resource.error || resource.loading
      ? undefined
      : resource.data?.conversation;
  const antigravity = item?.sourceId === ANTIGRAVITY_PLUGIN_ID + ":antigravity";
  const replies =
    body?.events.filter((event) => event.role === "assistant") ?? [];
  return (
    <section
      className="flex min-h-0 min-w-0 flex-col"
      aria-label="统一会话正文"
    >
      <div className="shrink-0 space-y-2 border-b border-border p-3">
        <h3 className="break-words text-body font-medium">
          {item?.record.title ?? "会话详情"}
        </h3>
        <p className="break-all text-label text-fg-muted">
          {sourceName}
          {item
            ? ` · ${domainNumber(item.record.usage.totalTokens)} Token`
            : ""}
          {item?.record.partial && " · 记录不完整"}
        </p>
        <div className="flex flex-wrap gap-2">
          {item && (
            <ExtensionSlot
              points={["session.detail.actions"]}
              context={{
                target: "session",
                objectId: item.record.id,
                scope: item.sourceId,
              }}
            />
          )}
          <Button
            variant="tertiary"
            size="sm"
            disabled={resource.loading || cursors.length < 2}
            onClick={() => setCursors((old) => old.slice(0, -1))}
          >
            上一页正文
          </Button>
          <span
            className="text-label text-fg-muted tabular-nums"
            aria-live="polite"
          >
            第 {cursors.length} 页{body?.complete ? " · 末页" : ""}
          </span>
          <Button
            variant="tertiary"
            size="sm"
            disabled={resource.loading || !body?.nextCursor}
            onClick={() => {
              const next = body?.nextCursor;
              if (next) setCursors((old) => [...old, next]);
            }}
          >
            下一页正文
          </Button>
        </div>
      </div>
      <div
        key={cursors.length}
        tabIndex={0}
        aria-label="统一正文滚动区域"
        className="min-h-0 flex-1 space-y-3 overflow-y-auto p-3"
      >
        {item && (
          <ExtensionSlot
            points={["session.inspector.card", "session.inspector.tab"]}
            context={{
              target: "session",
              objectId: item.record.id,
              scope: item.sourceId,
            }}
            object={{
              target: "session",
              id: item.record.id,
              origin: {
                kind: "unified",
                scope,
                sourceId: item.sourceId,
                snapshotToken,
              },
            }}
          />
        )}
        {resource.loading && !body && <p role="status">正在读取正文…</p>}
        {antigravity && body && item.record.partial && (
          <p className="text-label text-fg-muted">
            {body.events.some((e) => e.status === "truncated")
              ? "旧版桥接已截断正文。更新桥接并重新同步后可读取日志中保留的内容。"
              : "快照不完整，部分正文或用量可能缺失。"}
          </p>
        )}
        {antigravity && body && (cursors.length > 1 || !body.complete) && (
          <p className="text-label text-fg-muted">
            同一轮对话可能跨页，以下用量仅统计本页调用。
          </p>
        )}
        {body && <ReplyUsageSummary events={replies} />}
        {resource.error ? (
          <div role="alert" className="space-y-2">
            <p>{resource.error}</p>
            <Button variant="tertiary" onClick={onRetry}>
              重试读取正文
            </Button>
          </div>
        ) : (
          body?.events.map((event) => (
            <article
              key={event.id}
              className="space-y-2 rounded-xl border border-border p-3"
            >
              <p className="text-label text-fg-muted">
                {event.role === "assistant"
                  ? "模型回复"
                  : event.role === "user"
                    ? "用户"
                    : event.kind === "runtime-context"
                      ? "运行上下文"
                      : event.kind === "message-part"
                        ? "长消息续文"
                        : event.kind}
              </p>
              {antigravity && event.role === "user" && (
                <TurnUsage turnId={event.turnId} replies={replies} />
              )}
              {antigravity && event.role === "assistant" && !event.text && (
                <p className="text-label text-fg-muted">
                  本次调用没有记录回复正文
                </p>
              )}
              {event.role === "assistant" && event.usage && (
                <ResponseUsage
                  usage={event.usage}
                  model={event.model}
                  previous={replies[replies.indexOf(event) - 1]}
                />
              )}
              {[event.text, event.input, event.output]
                .filter((s): s is string => s !== null)
                .map((text, n) => (
                  <MessageText key={n} text={text} />
                ))}
            </article>
          ))
        )}
        {body && body.events.length === 0 && !resource.error && (
          <p className="text-body text-fg-muted">此会话没有已记录正文。</p>
        )}
        {body && !resource.error && (
          <p className="text-label text-fg-muted">
            本页 {body.events.length} 条{body.complete ? " · 已到末页" : ""}
          </p>
        )}
      </div>
    </section>
  );
}
