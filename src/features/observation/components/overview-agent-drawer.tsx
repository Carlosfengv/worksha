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
import { ModelServiceSettings } from "@/features/model-services/components/agent-service-control";
import { useIcon } from "@/lib/icon-context";
import { EntityMark } from "@/shared/ui/entity-mark";
import type { AgentDiscovery } from "@/shared/types/agent";
import { useEffect } from "react";

export function OverviewAgentDrawer({
  agent,
  data,
  now,
  refresh,
  onClose,
}: {
  agent: AgentDiscovery;
  data: Snapshot;
  now: number;
  refresh?: () => Promise<void>;
  onClose: () => void;
}) {
  const Close = useIcon("x");
  const Arrow = useIcon("arrow-right");

  useEffect(() => {
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key === "Escape") onClose();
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
          <DetailListItem>
            <DetailListLabel>配置路径与说明</DetailListLabel>
            <DetailListValue className="wrap-anywhere text-label">
              {agent.location ??
                connection.config?.endpoint ??
                connection.title}
            </DetailListValue>
          </DetailListItem>
        </DetailList>

        {!agent.readonly && !agent.sourceId ? (
          <ModelServiceSettings
            agentId={agent.configId}
            agentProductId={agent.id}
            name={agent.name}
            providers={data.providers}
            refresh={refresh}
          />
        ) : (
          <p className="text-label text-fg-muted">
            此来源为只读观测客户端，可在客户端档案中查看已上报会话与授权范围。
          </p>
        )}
      </div>
    </aside>
  );
}
