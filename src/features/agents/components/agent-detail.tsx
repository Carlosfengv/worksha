import { periodFields } from "@/shared/lib/time-range";
import { connectionProfile } from "@/shared/types/agent-connection";
import { AssociatedCostsView } from "@/shared/ui/associated-costs";
import type { Snapshot } from "@/app/types";
import { Button } from "@/components/ui/button";
import { InputCopy } from "@/components/ui/input-copy";
import {
  Accordion,
  AccordionItem,
  AccordionTrigger,
  AccordionContent,
} from "@/components/ui/accordion";
import {
  DetailList,
  DetailListItem,
  DetailListLabel,
  DetailListValue,
} from "@/components/ui/detail-list";
import { TabPanel } from "@/components/ui/tabs";
import { AccountQuota } from "@/features/accounts/components/account-quota";
import { AgentConnectionStatus } from "@/features/agents/components/agent-connection-status";
import { connectionView } from "@/features/agents/connection-display";
import { AgentModelUsage } from "@/features/agents/components/agent-model-usage";
import { ObservationConnection } from "@/features/observation/components/observation-connection";
import { ModelServiceSettings } from "@/features/model-services/components/model-service-settings";
import { ProviderActivationStatus } from "@/features/providers/components/provider-activation-status";
import type { ProviderModelSelection } from "@/features/providers/navigation";
import { sessionsApi } from "@/features/sessions/api";
import { SessionDateFilter } from "@/features/sessions/components/session-date-filter";
import { SessionList } from "@/features/sessions/components/session-list";
import { SessionPagination } from "@/features/sessions/components/session-pagination";
import { useBackendReadEpoch } from "@/shared/hooks/use-backend-read-epoch";
import { SessionSourceControl } from "@/features/sessions/components/session-source";
import {
  date,
  number,
  sessionLink,
  sourceLabel,
} from "@/features/sessions/display";
import { useNativePage } from "@/features/sessions/hooks/use-native-page";
import { groupSessionsByProject } from "@/features/sessions/session-collections";
import type { NativeSession, SessionSource } from "@/features/sessions/types";
import type { AgentDiscovery } from "@/shared/types/agent";
import { ConnectionEmpty } from "@/shared/ui/connection-empty";
import { useCallback, useEffect, useMemo, useState } from "react";
import { AgentCalls } from "./agent-calls";
import { AgentMemory } from "./agent-memory";
import { NativeTelemetry } from "./native-telemetry";
import {
  AgentDetailLayout,
  agentDetailHref,
  agentDetailTabs,
  Stat,
} from "./agent-detail-layout";

const tabs = [
  agentDetailTabs.overview,
  agentDetailTabs.calls,
  agentDetailTabs.sessions,
  { id: "memory", label: "记忆" },
  { id: "quota", label: "用量与额度" },
  agentDetailTabs.connection,
];

export function AgentDetail({
  agent,
  source,
  tab,
  refresh,
  data,
  modelSelection,
}: {
  agent: AgentDiscovery;
  source?: SessionSource;
  tab?: string;
  refresh: () => Promise<void>;
  data: Snapshot;
  modelSelection?: ProviderModelSelection;
}) {
  const [days, setDays] = useState("all");
  const hasNativeMemory = agent.family !== "hermes";
  const availableTabs = hasNativeMemory
    ? tabs
    : tabs.filter(({ id }) => id !== "memory");
  const [grouped, setGrouped] = useState(false);
  const epoch = useBackendReadEpoch();
  const queryKey = `${agent.id}:${days}:${source?.enabled}`;
  const [recent, setRecent] = useState<{
    key: string;
    epoch: symbol;
    items: NativeSession[];
  } | null>(null);
  const canConfigure =
    !agent.readonly && !agent.sourceId && !!connectionProfile(agent.configId);
  const loader = useCallback(
    (cursor?: string) =>
      sessionsApi.sessions({
        agent: agent.id,
        ...periodFields(days),
        cursor,
      }),
    [agent.id, days],
  );
  const sessions = useNativePage(queryKey, loader, "page");
  useEffect(() => {
    if (sessions.scopeInvalid) setRecent(null);
    else if (sessions.data && sessions.cursor === undefined)
      setRecent({
        key: queryKey,
        epoch,
        items: sessions.data.items.slice(0, 5),
      });
  }, [sessions.data, sessions.cursor, sessions.scopeInvalid, queryKey, epoch]);
  const recentItems = sessions.scopeInvalid
    ? []
    : sessions.cursor === undefined
      ? (sessions.data?.items.slice(0, 5) ?? [])
      : recent?.key === queryKey && recent.epoch === epoch
        ? recent.items
        : [];
  const value = availableTabs.find(({ id }) => id === tab)?.id ?? "connection";
  const connection = connectionView({
    agentId: agent.configId,
    productId: agent.id,
    connections: data.agentConnections,
    source,
  });
  const openSession = (session: NativeSession) => {
    window.location.hash = sessionLink(session.id, {
      agent: agent.id,
      from: agent.id,
      tab: "sessions",
    });
  };
  const groups = useMemo(
    () =>
      grouped
        ? groupSessionsByProject(sessions.data?.items ?? [])
        : new Map<string, NativeSession[]>(),
    [grouped, sessions.data?.items],
  );
  return (
    <div className="space-y-6">
      <AgentDetailLayout
        agent={agent}
        description={sourceLabel(source)}
        tabs={availableTabs}
        value={value}
        canConfigure={canConfigure}
        refresh={refresh}
        activation={
          canConfigure && <ProviderActivationStatus agentId={agent.configId} />
        }
        status={<AgentConnectionStatus agentId={agent.id} data={data} />}
      >
        <TabPanel value="overview" className="pt-4">
          {connection.nativeDefault &&
            source &&
            !source.enabled &&
            source.runtimeActive !== false && (
              <div className="mb-4">
                <SessionSourceControl
                  source={source}
                  refresh={refresh}
                  compact
                />
              </div>
            )}
          {value === "overview" &&
            ["codex", "claude"].includes(agent.configId) && (
              <div className="mb-4">
                <AccountQuota
                  accountId={`native-${agent.configId}`}
                  agentId={agent.configId}
                  overviewHref={`#/agents/${encodeURIComponent(agent.id)}?tab=quota`}
                />
              </div>
            )}
          {source?.enabled ? (
            <div className="space-y-4">
              <SessionDateFilter value={days} onChange={setDays} />
              <dl className="grid gap-3 sm:grid-cols-2 lg:grid-cols-4">
                <Stat
                  label="已读取会话"
                  value={number(
                    sessions.scopeInvalid ? undefined : sessions.data?.total,
                  )}
                />
                <Stat
                  label="已报告 Token"
                  value={number(sessions.data?.summary?.usage.totalTokens)}
                />
                <Stat
                  label="模型响应"
                  value={number(sessions.data?.summary?.modelCalls)}
                />
                <Stat
                  label="工具 / MCP / Skill"
                  value={
                    sessions.data?.summary
                      ? number(
                          sessions.data.summary.toolCalls +
                            sessions.data.summary.mcpCalls +
                            sessions.data.summary.skillCalls,
                        )
                      : "未知"
                  }
                />
              </dl>
              {Boolean(sessions.data?.summary?.usageUnknownSessions) && (
                <p className="text-label text-fg-muted">
                  {number(sessions.data?.summary?.usageUnknownSessions)}{" "}
                  个会话用量不完整
                </p>
              )}
              <AssociatedCostsView value={sessions.data?.associatedCosts} />
              <h3 className="text-title font-medium">最近会话</h3>
              <SessionList items={recentItems} onSelect={openSession} />
            </div>
          ) : (
            <ConnectionEmpty
              title="读取本机已有会话"
              description="在连接与观测中确认只读来源，查看完整对话、工具和原生用量。"
              action="连接与观测"
              onAction={() => {
                window.location.hash = agentDetailHref(agent.id, "connection");
              }}
            />
          )}
        </TabPanel>
        <TabPanel value="calls">
          {value === "calls" && (
            <AgentCalls agentId={agent.id} enabled={Boolean(source?.enabled)} />
          )}
        </TabPanel>
        <TabPanel value="sessions">
          <div className="space-y-3">
            <div className="flex flex-wrap items-center justify-between gap-2">
              <SessionDateFilter value={days} onChange={setDays} />
              <Button
                variant="tertiary"
                size="sm"
                active={grouped}
                onClick={() => setGrouped(!grouped)}
              >
                {grouped ? "会话列表" : "按项目分组"}
              </Button>
            </div>
            <p className="text-label text-fg-muted">
              共 {number(sessions.data?.total)} 个会话，本页{" "}
              {sessions.data?.items.length ?? 0} 个。
            </p>
            {grouped ? (
              [...groups].map(([path, items]) => (
                <section key={path} className="space-y-2">
                  <h3 className="break-all text-body font-medium">
                    {path} · 本页 {items.length} 个
                  </h3>
                  {items[0]?.projectId && !items[0].projectHidden && (
                    <Button
                      variant="tertiary"
                      size="sm"
                      onClick={() => {
                        window.location.hash = `/projects/${encodeURIComponent(items[0].projectId!)}`;
                      }}
                    >
                      查看项目全部 Agent
                    </Button>
                  )}
                  <SessionList items={items} onSelect={openSession} />
                </section>
              ))
            ) : (
              <SessionList
                items={sessions.data?.items ?? []}
                onSelect={openSession}
              />
            )}
            {!sessions.loading &&
              !sessions.scopeInvalid &&
              sessions.data?.total === 0 && (
                <ConnectionEmpty
                  compact
                  title="暂无匹配会话"
                  description={
                    source?.enabled
                      ? "可调整日期范围，或等待后台读取完成。"
                      : "先在连接与观测中读取原生会话。"
                  }
                />
              )}
            <SessionPagination
              loading={sessions.loading}
              previous={sessions.previousCursors.length > 0}
              next={Boolean(sessions.data?.nextCursor)}
              first={sessions.cursor === undefined}
              count={sessions.data?.items.length ?? 0}
              total={sessions.scopeInvalid ? undefined : sessions.data?.total}
              partial={sessions.data?.coverage === "partial"}
              onNext={() => void sessions.loadMore()}
              onPrevious={() => void sessions.loadPrevious()}
              onFirst={() => void sessions.reload()}
            />
            {sessions.scopeInvalid && !sessions.error && (
              <ConnectionEmpty
                compact
                title="会话来源暂不可读"
                description="请在连接与观测中重新核对原生读取范围。"
              />
            )}
          </div>
        </TabPanel>
        <TabPanel value="memory">
          {value === "memory" && (
            <AgentMemory
              key={agent.id}
              agentId={agent.id}
              enabled={Boolean(source?.enabled)}
            />
          )}
        </TabPanel>
        <TabPanel value="quota">
          {value === "quota" && (
            <div className="mb-6 rounded-xl border border-border p-4">
              <AgentModelUsage agentId={agent.id} />
            </div>
          )}
          {!canConfigure ? (
            <ConnectionEmpty
              compact
              title="账户额度读取尚未接入"
              description="此只读来源尚未提供账户额度；原生 Token 不代表订阅额度或费用。"
            />
          ) : (
            <AccountQuota agentId={agent.configId} />
          )}
        </TabPanel>
        <TabPanel value="connection">
          <div className="grid min-w-0 items-start gap-5 lg:grid-cols-2">
            {canConfigure ? (
              <div className="mb-6">
                <ModelServiceSettings
                  agentId={agent.configId}
                  agentProductId={agent.id}
                  name={agent.name}
                  providers={data.providers}
                  providerStoreId={data.providerWriteProtocol?.storeId}
                  modelSelection={modelSelection}
                  refresh={refresh}
                  showConfigurationPreview
                />
                {agent.family === "opencode" && (
                  <p className="mt-3 text-label text-fg-muted">
                    OpenCode CLI 和 Desktop
                    共用本机默认模型配置。从任一入口切换，
                    都会更新这份配置。模型服务可按请求报告的客户端设置路由规则。
                  </p>
                )}
              </div>
            ) : (
              <ConnectionEmpty
                compact
                title="只读来源"
                description="此来源提供历史与观测读取，尚未提供模型连接切换。"
              />
            )}
            <div className="min-w-0 space-y-4">
              <h3 className="text-title font-medium">只读会话来源</h3>
              {agent.family === "opencode" && (
                <Button asChild variant="tertiary" size="sm">
                  <a href="#/sessions?agent=opencode">查看 OpenCode 共享会话</a>
                </Button>
              )}
              {source && (
                <SessionSourceControl source={source} refresh={refresh} />
              )}
              <DetailList>
                <DetailListItem>
                  <DetailListLabel>默认数据目录</DetailListLabel>
                  <DetailListValue>
                    {agent.location ? (
                      <InputCopy value={agent.location} />
                    ) : (
                      "未发现"
                    )}
                  </DetailListValue>
                </DetailListItem>
                <DetailListItem>
                  <DetailListLabel>观测模式</DetailListLabel>
                  <DetailListValue>
                    {agent.family === "hermes"
                      ? "默认只读索引会话与用量，可在此关闭。仅在查看对话或核验写入时读取相应消息。"
                      : "原生历史与活动；API 网关请求另行观测"}
                  </DetailListValue>
                </DetailListItem>
                <DetailListItem>
                  <DetailListLabel>记录版本</DetailListLabel>
                  <DetailListValue>
                    {source?.versions.join("、") || "尚未读取"}
                  </DetailListValue>
                </DetailListItem>
                <DetailListItem>
                  <DetailListLabel>最近检查</DetailListLabel>
                  <DetailListValue>{date(source?.lastScan)}</DetailListValue>
                </DetailListItem>
              </DetailList>
              {source?.capabilities.map((capability) => (
                <div key={capability.name} className="space-y-1">
                  <h3 className="text-body font-medium">{capability.name}</h3>
                  <p className="text-label text-fg-muted">
                    {capability.reason}
                  </p>
                </div>
              ))}
              {agent.id.endsWith("cli") &&
                ["claude", "codex"].includes(agent.family) && (
                  <Accordion className="w-full">
                    <AccordionItem value="advanced">
                      <AccordionTrigger>高级观测入口</AccordionTrigger>
                      <AccordionContent>
                        <ObservationConnection
                          agentId={agent.family}
                          data={data}
                          onSaved={() => void refresh()}
                        />
                      </AccordionContent>
                    </AccordionItem>
                  </Accordion>
                )}
              {value === "connection" &&
                (agent.family === "codex" ||
                  agent.family === "claude" ||
                  agent.family === "opencode") && (
                  <NativeTelemetry key={agent.family} agent={agent.family} />
                )}
              {value === "connection" && agent.family === "claude" && (
                <AgentMemory
                  key={agent.id}
                  agentId={agent.id}
                  enabled={Boolean(source?.enabled)}
                />
              )}
            </div>
          </div>
        </TabPanel>
      </AgentDetailLayout>
      {sessions.error && (
        <div role="alert" className="space-y-2 text-body text-fg-muted">
          <p>{sessions.error}</p>
          <Button
            variant="tertiary"
            size="sm"
            onClick={() => void sessions.reload()}
          >
            重新读取会话列表
          </Button>
        </div>
      )}
    </div>
  );
}
