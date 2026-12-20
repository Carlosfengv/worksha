import type { Snapshot } from "@/app/types";
import { AgentVersions } from "./agent-versions";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { SegmentedBar } from "@/components/ui/chart-primitives";
import { accountsResource } from "@/features/accounts/queries";
import {
  currentWindow,
  currentSnapshot,
} from "@/features/accounts/subscription";
import { quotaPercent } from "@/features/accounts/forecast";
import {
  DetailList,
  DetailListItem,
  DetailListLabel,
  DetailListValue,
} from "@/components/ui/detail-list";
import {
  InfoItem,
  InfoItemContent,
  InfoItemDescription,
  InfoItemLeading,
  InfoItemTitle,
  InfoItemTrailing,
} from "@/components/ui/info-item";
import { observationApi } from "@/features/observation/api";
import { calendarRange } from "@/features/observation/request-display";
import type { RequestSummary } from "@/features/observation/request-types";
import { AgentInstallationStatus } from "./agent-installation";
import { overviewAccountState } from "@/features/providers/overview";
import { providerCosts } from "@/features/providers/usage-display";
import { sessionsApi } from "@/features/sessions/api";
import { SessionRecords } from "@/features/sessions/components/session-records";
import {
  collectorLabel,
  number,
  sessionLink,
} from "@/features/sessions/display";
import { useNativePage } from "@/features/sessions/hooks/use-native-page";
import { useIcon } from "@/lib/icon-context";
import { useSharedQuery, useSharedRead } from "@/shared/hooks/use-shared-read";
import { createReadResourceFamily } from "@/shared/lib/read-resource";
import { isSharedSource, type AgentDiscovery } from "@/shared/types/agent";
import { EntityMark } from "@/shared/ui/entity-mark";
import { useCallback } from "react";
import { connectionView } from "../connection-display";
import { agentDetailHref } from "./agent-detail-layout";

type ProfileSource = {
  family: string;
  native: boolean;
  authorization?: number;
};

const week = createReadResourceFamily(
  ({ family }: ProfileSource) =>
    observationApi.requestDashboard({
      source: "unified",
      agent: family,
      clientProfiles: true,
      ...calendarRange("7"),
    }),
  { interval: 30_000 },
);
const familySessions = createReadResourceFamily(
  ({ family }: ProfileSource) =>
    sessionsApi.sessions({ agent: family, includeGateway: true }),
  { interval: 30_000 },
);

export function AgentProfileOverview({
  agent,
  data,
}: {
  agent: AgentDiscovery;
  data: Snapshot;
}) {
  const Folder = useIcon("folder");
  const source = data.sessionSources.find(
    ({ agentId }) => agentId === agent.family,
  );

  const profileSource = {
    family: agent.family,
    native: !!source?.enabled && source.runtimeActive !== false,
    authorization: source?.authorizationRevision,
  };
  const usage = useSharedQuery(week, profileSource);
  const observed = usage.error ? null : usage.data;
  const sharedSource = isSharedSource(agent.family, data.agents);
  const current = observed?.clientProfiles?.find(({ id }) => id === agent.id);
  const shared = observed?.clientProfiles?.find(
    ({ id }) => id === `${agent.family}-unknown`,
  );
  const collector = observed?.sourceReport?.collectors.find(
    ({ agentId }) => agentId === agent.family,
  );
  const emptyKnown =
    !!observed &&
    !observed.sourceError &&
    !!collector?.enabled &&
    ["ready", "empty"].includes(collector.status);
  const unavailable = usage.error || observed?.sourceError;
  const count = (summary?: RequestSummary) => {
    if (summary?.requests) {
      return `${number(summary.requests)} 次 · ${number(summary.usage.totalTokens)} tok`;
    }
    if (emptyKnown) return "0 次";
    return usage.loading ? "正在读取…" : "未知";
  };
  const loader = useCallback(
    (cursor?: string) =>
      sessionsApi.sessions({ agent: agent.id, includeGateway: true, cursor }),
    [agent.id],
  );
  const listing = useNativePage(
    JSON.stringify([agent.id, profileSource]),
    loader,
    "page",
  );
  const sessions = listing.data?.items ?? [];
  const family = useSharedQuery(
    familySessions,
    profileSource,
    sharedSource && profileSource.native,
  );
  const cumulative = sharedSource ? family : listing;
  const cumulativeTokens =
    profileSource.native && !cumulative.error
      ? cumulative.data?.cumulativeTokens
      : undefined;
  const connection = connectionView({
    agentId: agent.configId,
    productId: agent.id,
    connections: data.agentConnections,
    source,
  });
  const providerId = connection.gatewayConfigured
    ? connection.config?.providerId
    : undefined;
  const nativeQuotaId =
    connection.mode === "official_login" &&
    (agent.family === "codex" || agent.id === "claude-code-cli")
      ? `native-${agent.family}`
      : undefined;
  const accounts = useSharedRead(
    accountsResource,
    !!(nativeQuotaId || providerId),
  );
  const quotas = (accounts.data?.accounts ?? []).filter(
    (account) =>
      account.accountType === "subscription" &&
      (nativeQuotaId
        ? account.id === nativeQuotaId
        : account.providerId === providerId),
  );
  const quota = quotas.length === 1 ? quotas[0] : undefined;
  const now = Date.now();
  const quotaState = overviewAccountState(quota ?? null, now, !!accounts.error);
  const quotaWindow =
    quota && !accounts.error && currentSnapshot(quota, now)
      ? quota.snapshot?.windows.find((w) => currentWindow(w, now))
      : undefined;
  const remaining =
    quotaWindow?.remainingPercent ??
    (quotaWindow?.usedPercent == null ? null : 100 - quotaWindow.usedPercent);
  const windowValue =
    quotaWindow && remaining != null && remaining >= 0 && remaining <= 100
      ? quotaWindow.resetsAt != null && quotaWindow.resetsAt * 1000 <= now
        ? "窗口待更新"
        : `${quotaWindow.label} 剩 ${quotaPercent(remaining)}`
      : quotaState;
  const nativeOnly =
    !!(current?.nativeResponses || shared?.nativeResponses) &&
    !current?.summary.attempts;
  const timing =
    current?.meanTtftMs != null
      ? `${Math.round(current.meanTtftMs)} ms（网关）`
      : nativeOnly
        ? connection.mode === "official_login" || connection.mode === "direct"
          ? "原生直连无首字计时"
          : "原生记录无首字计时"
        : emptyKnown
          ? "暂无样本"
          : "未知";
  const projects = new Map<
    string,
    { name: string; path: string; count: number; tokens: number | null }
  >();
  for (const item of sessions) {
    if (!item.projectId || item.projectHidden || !item.projectPath) continue;
    const prior = projects.get(item.projectId);
    projects.set(item.projectId, {
      name: item.projectName ?? item.projectPath,
      path: item.projectRoot ?? item.projectPath,
      count: (prior?.count ?? 0) + 1,
      tokens:
        item.usage.totalTokens == null
          ? (prior?.tokens ?? null)
          : (prior?.tokens ?? 0) + item.usage.totalTokens,
    });
  }
  const sessionsHref = `#/sessions?agent=${encodeURIComponent(agent.id)}`;

  return (
    <div className="space-y-4">
      <section className="space-y-3 rounded-lg border border-border-subtle bg-surface-base p-3">
        <div className="flex flex-wrap items-start justify-between gap-2">
          <div className="min-w-0">
            <h2 className="flex flex-wrap items-center gap-2 text-body font-semibold text-fg-default">
              <EntityMark kind="agent" name={agent.name} size={18} />
              <span>{agent.name}</span>
              <AgentInstallationStatus agent={agent} compact />
              <AgentVersions agentId={agent.configId ?? agent.family} />
            </h2>
            <p className="mt-1 wrap-anywhere text-label text-fg-muted">
              观测源{" "}
              {source?.enabled
                ? (source.locations[0] ?? "来源未报告路径")
                : "待授权"}{" "}
              · {connection.title}
            </p>
          </div>
          <Button size="sm" variant="tertiary" asChild>
            <a
              href={agentDetailHref(agent.id, "connection")}
              data-workspace-resource
              data-workspace-title={agent.name}
            >
              当前模型分发通路
            </a>
          </Button>
        </div>

        <DetailList>
          <DetailListItem>
            <DetailListLabel>分发通路</DetailListLabel>
            <DetailListValue>
              {connection.config?.providerName
                ? `${connection.label} · ${connection.config.providerName}`
                : connection.label}
            </DetailListValue>
          </DetailListItem>
          <DetailListItem>
            <DetailListLabel>
              {sharedSource ? "本端已确认 · 近 7 天" : "近 7d 调用 / Token"}
            </DetailListLabel>
            <DetailListValue className="font-mono tabular-nums">
              {count(current?.summary)}
            </DetailListValue>
          </DetailListItem>
          {sharedSource && (
            <>
              <DetailListItem>
                <DetailListLabel>同家族未区分端</DetailListLabel>
                <DetailListValue className="font-mono tabular-nums">
                  {count(shared?.summary)}
                </DetailListValue>
              </DetailListItem>
              <DetailListItem>
                <DetailListLabel>家族合计 · 近 7 天</DetailListLabel>
                <DetailListValue className="font-mono tabular-nums">
                  {count(observed?.summary)}
                </DetailListValue>
              </DetailListItem>
            </>
          )}
          {cumulativeTokens != null && (
            <DetailListItem>
              <DetailListLabel>
                {sharedSource ? "同家族会话累计 Token" : "会话累计 Token"}
              </DetailListLabel>
              <DetailListValue>
                {number(cumulativeTokens)} · 全历史 · 无逐次调用明细
              </DetailListValue>
            </DetailListItem>
          )}
          <DetailListItem>
            <DetailListLabel>当前连接与订阅额度</DetailListLabel>
            <DetailListValue>
              {quota ? (
                <a
                  href="#/providers?tab=quotas"
                  className="underline decoration-border underline-offset-2"
                >
                  {[quota.name, quota.snapshot?.plan, windowValue]
                    .filter(Boolean)
                    .join(" · ")}
                </a>
              ) : quotas.length > 1 ? (
                <a
                  href="#/providers?tab=quotas"
                  className="underline decoration-border underline-offset-2"
                >
                  已关联 {quotas.length} 个订阅账号
                </a>
              ) : accounts.loading ? (
                "正在读取额度…"
              ) : connection.mode === "official_login" ? (
                "订阅额度待核验"
              ) : connection.fresh &&
                (providerId || connection.mode === "official_api") ? (
                "暂无已关联订阅额度"
              ) : (
                "额度归属待确认"
              )}
            </DetailListValue>
          </DetailListItem>
          <DetailListItem>
            <DetailListLabel>近 7 天可归属费用</DetailListLabel>
            <DetailListValue>
              {providerCosts(current?.summary.cost, true)}
            </DetailListValue>
          </DetailListItem>
          <DetailListItem>
            <DetailListLabel>实测均值 TTFT</DetailListLabel>
            <DetailListValue className="font-mono tabular-nums">
              {timing}
            </DetailListValue>
          </DetailListItem>
        </DetailList>

        {unavailable && (
          <p role="status" className="text-label text-fg-muted">
            近 7 天部分观测暂不可用
          </p>
        )}
        {!unavailable && observed && !emptyKnown && (
          <p className="text-label text-fg-muted">
            原生观测 · {collectorLabel(collector?.status ?? "")}
          </p>
        )}
        {!!observed?.sourceReport?.usageConflicts && (
          <p className="text-label text-fg-muted">
            {number(observed.sourceReport.usageConflicts)} 条关联记录的 Token
            不一致，采用网关用量
          </p>
        )}
      </section>

      <section
        className="space-y-2.5 rounded-lg border border-border-subtle bg-surface-base p-3"
        aria-label="模型调用分布"
      >
        <h3 className="text-body font-medium">模型调用分布 (近 7 天)</h3>
        <ModelDistribution
          title={sharedSource ? "本端已确认" : undefined}
          models={current?.models}
          loading={usage.loading}
          ready={emptyKnown}
        />
        {sharedSource && (
          <ModelDistribution
            title="同家族未区分端"
            models={shared?.models}
            loading={usage.loading}
            ready={emptyKnown}
          />
        )}
      </section>

      <section className="space-y-2">
        <div className="flex flex-wrap items-baseline justify-between gap-2">
          <h3 className="text-body font-medium">关联项目 ({projects.size})</h3>
          <span className="text-label text-fg-subtle">
            本页会话 · 点击项目过滤会话
          </span>
        </div>
        <div className="grid gap-2 @md:grid-cols-2">
          {[...projects].map(([id, project]) => (
            <a
              key={id}
              href={`${sessionsHref}&project=${encodeURIComponent(id)}`}
              className="block min-w-0 rounded-lg border border-border-subtle bg-surface-base p-2 transition-colors hover:bg-surface-hover"
            >
              <InfoItem className="px-0 py-0">
                <InfoItemLeading className="size-7 rounded-md border border-border-subtle bg-surface-raised text-fg-muted">
                  <Folder aria-hidden="true" size={14} />
                </InfoItemLeading>
                <InfoItemContent className="min-w-0">
                  <InfoItemTitle className="truncate">
                    {project.name}
                  </InfoItemTitle>
                  <InfoItemDescription
                    className="truncate font-mono"
                    title={project.path}
                  >
                    {project.path}
                  </InfoItemDescription>
                  <InfoItemDescription>
                    记忆待核对 · {number(project.tokens)} tok
                  </InfoItemDescription>
                </InfoItemContent>
                <InfoItemTrailing>
                  <Badge size="sm">{project.count} 会话</Badge>
                </InfoItemTrailing>
              </InfoItem>
            </a>
          ))}
        </div>
        {!projects.size && (
          <p className="text-label text-fg-muted">暂无已识别的项目</p>
        )}
      </section>

      <section className="space-y-2">
        <div className="flex items-center justify-between gap-2">
          <h3 className="text-body font-medium">
            此客户端的会话 ({number(listing.data?.total)})
          </h3>
          <Button size="sm" variant="ghost" asChild>
            <a href={sessionsHref}>查看全部</a>
          </Button>
        </div>
        {listing.error ? (
          <p role="status" className="text-label text-fg-muted">
            会话暂不可读取
          </p>
        ) : sessions.length > 0 ? (
          <SessionRecords
            agentProfile
            items={sessions.slice(0, 5)}
            href={(item) => `#${sessionLink(item.id, { agent: agent.id })}`}
          />
        ) : (
          <p className="text-label text-fg-muted">
            {listing.loading ? "正在读取会话…" : "暂无已关联会话"}
          </p>
        )}
      </section>
    </div>
  );
}

function ModelDistribution({
  title,
  models,
  loading,
  ready,
}: {
  title?: string;
  models?: { id: string; label: string; value: number | null }[];
  loading: boolean;
  ready: boolean;
}) {
  const distribution = (models ?? []).flatMap(({ id, label, value }) =>
    value == null || value <= 0 ? [] : [{ id, label, value }],
  );
  const tokenSum = distribution.reduce((sum, entry) => sum + entry.value, 0);
  return (
    <div className="space-y-1.5">
      {title && <h4 className="text-label font-medium">{title}</h4>}
      {tokenSum > 0 ? (
        <>
          <SegmentedBar
            mode="distribution"
            segments={distribution}
            valueText="按已报告 Token 分布"
          />
          {distribution.map(({ id, label, value }) => (
            <div
              key={id}
              className="flex items-center justify-between gap-2 text-label"
            >
              <span className="inline-flex min-w-0 items-center gap-1.5">
                <EntityMark kind="model" name={label} size={13} />
                <span className="wrap-anywhere font-mono">{label}</span>
              </span>
              <span className="shrink-0 font-mono text-fg-muted tabular-nums">
                {number(value)} tok ({Math.round((value / tokenSum) * 100)}%)
              </span>
            </div>
          ))}
        </>
      ) : (
        <p className="text-label text-fg-muted">
          {loading
            ? "正在读取模型分布…"
            : ready
              ? "暂无已报告的模型用量"
              : "模型用量待确认"}
        </p>
      )}
    </div>
  );
}
