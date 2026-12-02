import type { Snapshot } from "@/app/types";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { SegmentedBar } from "@/components/ui/chart-primitives";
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
import { providerStatusResource } from "@/features/providers/queries";
import { providerCosts } from "@/features/providers/usage-display";
import { sessionsApi } from "@/features/sessions/api";
import { SessionRecords } from "@/features/sessions/components/session-records";
import { number, sessionLink } from "@/features/sessions/display";
import { useNativePage } from "@/features/sessions/hooks/use-native-page";
import { useIcon } from "@/lib/icon-context";
import { useSharedQuery, useSharedRead } from "@/shared/hooks/use-shared-read";
import { createReadResourceFamily } from "@/shared/lib/read-resource";
import type { AgentDiscovery } from "@/shared/types/agent";
import { EntityMark } from "@/shared/ui/entity-mark";
import { useCallback } from "react";
import { connectionView } from "../connection-display";
import { agentDetailHref } from "./agent-detail-layout";

const week = createReadResourceFamily(
  (agent: string) =>
    observationApi.requestDashboard({
      source: "unified",
      agent,
      metric: "tokens",
      dimension: "model",
      ...calendarRange("7"),
    }),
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
  const runtimes = useSharedRead(providerStatusResource);
  const version =
    runtimes.error || agent.id === "opencode-desktop"
      ? undefined
      : runtimes.data?.runtimes.find(
          ({ agentId }) => agentId === agent.configId,
        )?.version;
  const usage = useSharedQuery(week, agent.id);
  const observed = usage.error ? null : usage.data;
  const loader = useCallback(
    (cursor?: string) =>
      sessionsApi.sessions({ agent: agent.id, includeGateway: true, cursor }),
    [agent.id],
  );
  const listing = useNativePage(agent.id, loader, "page");
  const sessions = listing.data?.items ?? [];
  const connection = connectionView({
    agentId: agent.configId,
    productId: agent.id,
    connections: data.agentConnections,
    source,
  });
  const timing =
    observed?.items.flatMap(({ ttftMs }) => (ttftMs == null ? [] : [ttftMs])) ??
    [];
  const exactTtft =
    observed &&
    !observed.sourceError &&
    timing.length &&
    observed.items.length === observed.total &&
    timing.length === observed.summary.ttft.samples
      ? `${Math.round(timing.reduce((sum, value) => sum + value, 0) / timing.length)} ms`
      : "未知";
  const distribution = (observed?.groups ?? []).flatMap(
    ({ id, label, value }) =>
      value == null || value <= 0 ? [] : [{ id, label, value }],
  );
  const tokenSum = distribution.reduce((sum, entry) => sum + entry.value, 0);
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
              <Badge size="sm">{version ?? "版本待确认"}</Badge>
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
            <DetailListLabel>近 7d 调用 / Token</DetailListLabel>
            <DetailListValue className="font-mono tabular-nums">
              {number(observed?.summary?.requests)} 次 ·{" "}
              {number(observed?.summary?.usage.totalTokens)} tok
            </DetailListValue>
          </DetailListItem>
          <DetailListItem>
            <DetailListLabel>费用 / 订阅归属</DetailListLabel>
            <DetailListValue>
              {providerCosts(observed?.summary?.cost, true)}
            </DetailListValue>
          </DetailListItem>
          <DetailListItem>
            <DetailListLabel>实测均值 TTFT</DetailListLabel>
            <DetailListValue className="font-mono tabular-nums">
              {exactTtft}
            </DetailListValue>
          </DetailListItem>
        </DetailList>

        {(usage.error || observed?.sourceError) && (
          <p role="status" className="text-label text-fg-muted">
            近 7 天部分观测暂不可用
          </p>
        )}
      </section>

      <section
        className="space-y-2.5 rounded-lg border border-border-subtle bg-surface-base p-3"
        aria-label="模型调用分布"
      >
        <h3 className="text-body font-medium">模型调用分布 (近 7 天)</h3>
        {tokenSum > 0 ? (
          <>
            <SegmentedBar
              mode="distribution"
              segments={distribution}
              valueText="按已报告 Token 分布"
            />
            <div className="space-y-1.5 pt-1">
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
                    {number(value)} tok ({Math.round((value / tokenSum) * 100)}
                    %)
                  </span>
                </div>
              ))}
            </div>
          </>
        ) : (
          <p className="text-label text-fg-muted">
            {usage.loading ? "正在读取模型分布…" : "暂无已报告的模型用量"}
          </p>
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
