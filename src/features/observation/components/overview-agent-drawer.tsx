import type { Snapshot } from "@/app/types";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import {
  DetailList,
  DetailListItem,
  DetailListLabel,
  DetailListValue,
} from "@/components/ui/detail-list";
import { connectionView } from "@/features/agents/connection-display";
import { BindingBudget } from "@/features/agents/components/binding-budget";
import { ModelServiceSettings } from "@/features/model-services/components/model-service-settings";
import { modelServiceHref } from "@/features/model-services/navigation";
import type { ModelServiceCatalog } from "@/features/model-services/types";
import { useIcon } from "@/lib/icon-context";
import { EntityMark } from "@/shared/ui/entity-mark";
import type { AgentDiscovery } from "@/shared/types/agent";
import { useEffect } from "react";
import { overviewServiceAttachment } from "../topology-model";

export function OverviewAgentDrawer({
  agent,
  data,
  canConfigure,
  catalog,
  now,
  refresh,
  onClose,
}: {
  agent: AgentDiscovery;
  data: Snapshot;
  canConfigure: boolean;
  catalog: ModelServiceCatalog | null;
  now: number;
  refresh?: () => Promise<void>;
  onClose: () => void;
}) {
  const Close = useIcon("x");
  const Arrow = useIcon("arrow-right");

  useEffect(() => {
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key === "Escape" && !event.defaultPrevented) onClose();
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [onClose]);

  const connection = connectionView({
    agentId: agent.configId,
    productId: agent.id,
    connections: agent.sourceId ? undefined : data.agentConnections,
    source: data.sessionSources.find(({ agentId }) => agentId === agent.family),
    now,
  });
  const editable = canConfigure && !agent.readonly && !agent.sourceId;
  const configured = overviewServiceAttachment(
    catalog,
    agent,
    data.agentConnections,
    now,
  );
  const attachment = configured?.attachment;
  const service = configured?.service;
  const policy = service?.routingPolicy;
  const rules = policy?.rules ?? [];

  return (
    <aside
      aria-label="Agent 原位分发检视栏"
      className="flex w-full shrink-0 flex-col border-t border-border bg-surface-floating xl:w-88 xl:border-t-0 xl:border-l"
    >
      <div className="flex items-center justify-between gap-2 border-b border-border px-3.5 py-2.5">
        <div className="flex min-w-0 items-center gap-2">
          <EntityMark kind="agent" name={agent.name} size={16} />
          <strong className="truncate text-body font-semibold text-fg-default">
            {agent.name}
          </strong>
        </div>
        <div className="flex shrink-0 items-center gap-1">
          <Button variant="ghost" size="xs" trailingIcon={Arrow} asChild>
            <a
              href={`#/agents/${encodeURIComponent(agent.id)}`}
              data-workspace-resource
              data-workspace-title={agent.name}
            >
              客户端档案
            </a>
          </Button>
          <Button
            variant="ghost"
            size="xs"
            iconOnly
            aria-label="关闭原位分发面板"
            onClick={onClose}
          >
            <Close aria-hidden="true" size={14} />
          </Button>
        </div>
      </div>

      <div className="min-h-0 flex-1 space-y-4 overflow-y-auto p-3.5">
        <DetailList>
          <DetailListItem>
            <DetailListLabel>当前通路状态</DetailListLabel>
            <DetailListValue>
              <Badge
                size="sm"
                status={connection.gatewayConfigured ? "info" : "neutral"}
              >
                {connection.label}
              </Badge>
            </DetailListValue>
          </DetailListItem>
          {(attachment || agent.location) && (
            <DetailListItem>
              <DetailListLabel>
                {attachment ? "本机网关地址" : "客户端位置"}
              </DetailListLabel>
              <DetailListValue className="wrap-anywhere text-label">
                {attachment?.localEndpoint ?? agent.location}
              </DetailListValue>
            </DetailListItem>
          )}
        </DetailList>

        {editable ? (
          <>
            {attachment && service && (
              <>
                <section
                  aria-label="条件路由"
                  className="space-y-2 border-t border-border-subtle pt-3"
                >
                  <div className="flex flex-wrap items-center justify-between gap-2">
                    <h3 className="text-body font-medium">条件路由</h3>
                    <Button
                      asChild
                      size="xs"
                      variant="tertiary"
                      trailingIcon={Arrow}
                    >
                      <a
                        href={modelServiceHref(service.id)}
                        data-workspace-resource
                        data-workspace-title={service.name}
                      >
                        编辑服务策略
                      </a>
                    </Button>
                  </div>
                  <p className="text-label text-fg-muted">
                    {service.name} · 版本 {service.revision} ·{" "}
                    {rules.length === 0
                      ? "未配置条件规则"
                      : policy?.enabled
                        ? `${rules.length} 条规则`
                        : "策略已停用"}
                  </p>
                  {!!rules.length && (
                    <ul className="space-y-1 text-label">
                      {rules.slice(0, 3).map((rule) => (
                        <li key={rule.id} className="wrap-anywhere">
                          {rule.name} ·{" "}
                          {service.models.find(({ id }) => id === rule.modelId)
                            ?.name ?? "目标待确认"}
                        </li>
                      ))}
                      {rules.length > 3 && (
                        <li className="text-fg-muted">
                          另有 {rules.length - 3} 条规则
                        </li>
                      )}
                    </ul>
                  )}
                </section>
                <div className="border-t border-border-subtle pt-3">
                  <BindingBudget
                    key={attachment.bindingId}
                    bindingId={attachment.bindingId}
                    services={catalog?.services ?? []}
                    revoked={false}
                  />
                </div>
              </>
            )}
            {!attachment && connection.gatewayConfigured && catalog && (
              <p role="status" className="text-label text-fg-muted">
                未确认当前模型服务绑定，条件路由与预算暂不可读取。
              </p>
            )}
            <ModelServiceSettings
              agentId={agent.configId}
              agentProductId={agent.id}
              name={agent.name}
              providers={data.providers}
              refresh={refresh}
            />
          </>
        ) : (
          <p className="text-label text-fg-muted">
            {agent.readonly || agent.sourceId
              ? "此来源为只读观测客户端，可在客户端档案中查看已上报会话与授权范围。"
              : "当前无法管理模型服务。"}
          </p>
        )}
      </div>
    </aside>
  );
}
