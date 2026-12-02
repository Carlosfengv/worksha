import type { Snapshot } from "@/app/types";
import { connectionView } from "@/features/agents/connection-display";
import { modelServiceHref } from "@/features/model-services/navigation";
import {
  commonCapabilities,
  type ModelService,
  type ModelServiceCatalog,
  type ServiceModel,
} from "@/features/model-services/types";
import {
  createAgentNames,
  recordAgentKey,
  type AgentDiscovery,
} from "@/shared/types/agent";
import { gatewayEventTime } from "./activity-group";
import type { useCurrentActivities } from "./components/current-activities";
import { activityWindowSeconds } from "./session-activities";
import type { GatewayActivity, OverviewLinkScope } from "./types";

type ActivityRow = ReturnType<typeof useCurrentActivities>["rows"][number];

export interface TopologyAgentNode {
  id: string;
  key: string;
  name: string;
  detail: string;
  active: boolean;
  selectable: boolean;
  configured?: boolean;
}

interface TopologyServiceNode {
  key: string;
  id: string | null;
  name: string;
  detail: string;
}

interface TopologySupplyNode {
  key: string;
  href: string;
  name: string;
  detail: string;
  backups?: { id: string; name: string; detail: string }[];
}

export interface TopologyLink {
  from: string;
  to: string;
  active: boolean;
  direct?: boolean;
  configured?: boolean;
}

type ObservedAgent = TopologyAgentNode & { timestamp: number };

export function overviewServiceAttachment(
  catalog: ModelServiceCatalog | null,
  agent: AgentDiscovery,
  connections: Snapshot["agentConnections"],
  now: number,
) {
  if (!catalog || !agent.found || agent.readonly || agent.sourceId) return;
  const connection = connectionView({
    agentId: agent.configId,
    connections,
    now,
  });
  if (!connection.gatewayConfigured || !connection.config?.endpoint) return;
  const endpoint = connection.config.endpoint;
  const attachment = catalog.attachments.find(
    (item) =>
      item.agentId === agent.configId &&
      item.attached &&
      !item.configurationUnknown &&
      item.localEndpoint === endpoint,
  );
  const service = catalog.services.find(
    ({ id }) => id === attachment?.serviceId,
  );
  if (attachment && service) return { attachment, service };
}

function configuredCandidates(
  catalog: ModelServiceCatalog,
  service: ModelService,
  installed: ModelService,
  now: number,
) {
  const policy = service.routingPolicy;
  const health = catalog.routingHealth?.filter(
    ({ serviceId }) => serviceId === service.id,
  );
  const labels = {
    ready: "无冷却记录",
    cooling: "冷却中",
    unknown: "健康待核查",
    waitingForProbe: "恢复待探测",
    probing: "恢复探测中",
  };
  const describe = (model: ServiceModel) => {
    const status = health?.find(({ modelId }) => modelId === model.id)?.status;
    const state =
      status?.state === "cooling" &&
      status.untilMs !== null &&
      status.untilMs <= now
        ? "unknown"
        : (status?.state ?? "unknown");
    return {
      id: model.id,
      name: model.child ? model.name : model.provider.name,
      detail: `${model.child ? "嵌套模型服务" : model.provider.model || model.name} · ${labels[state]}`,
    };
  };
  // The default entry checks current targets against the capabilities of the
  // directory installed in the client, which may be an older service revision.
  const required = commonCapabilities(installed);
  const candidates = service.models.filter(
    ({ id, capabilities }) =>
      !(policy?.enabled && policy.disabledModels.includes(id)) &&
      capabilities.contextWindow >= required.contextWindow &&
      capabilities.maxOutputTokens >= required.maxOutputTokens &&
      (!required.tools || capabilities.tools) &&
      required.inputModalities.every((modality) =>
        capabilities.inputModalities.includes(modality),
      ),
  );
  const preferred = candidates.find(({ id }) => id === service.defaultModelId);
  const backups =
    preferred &&
    policy?.enabled &&
    policy.maxAttempts > 1 &&
    (policy.fallbackOnFailure ||
      policy.fallbackOnRateLimit ||
      policy.fallbackOnAccessDenied) &&
    (!policy.accountPools?.length || policy.fallbackAcrossModels)
      ? candidates
          .filter(({ id }) => id !== service.defaultModelId)
          .map(describe)
      : [];
  return { preferred: preferred && describe(preferred), backups };
}

function rememberAgent(
  agents: Map<string, ObservedAgent>,
  node: ObservedAgent,
) {
  const previous = agents.get(node.id);
  if (
    !previous ||
    (previous.active === node.active
      ? node.timestamp > previous.timestamp
      : node.active)
  ) {
    agents.set(node.id, node);
  }
}

export function buildOverviewTopology({
  data,
  catalog,
  rows,
  gatewayActivities = [],
  agentFilter,
  now,
  scope,
  overviewExpired,
}: {
  data: Snapshot;
  catalog: ModelServiceCatalog | null;
  rows: readonly ActivityRow[];
  gatewayActivities?: readonly GatewayActivity[];
  agentFilter: string;
  now: number;
  scope: OverviewLinkScope;
  overviewExpired: boolean;
}) {
  const cutoff = now - activityWindowSeconds * 1000;
  const recent = (timestamp: number) => timestamp >= cutoff && timestamp <= now;
  const agentNames = createAgentNames(data.agents);
  const agents = new Map(data.agents.map((agent) => [agent.id, agent]));
  const gatewayAgents = new Map<string, ObservedAgent>();
  const directAgents = new Map<string, ObservedAgent>();
  const unresolvedAgents = new Map<string, ObservedAgent>();
  const services = new Map<string, TopologyServiceNode>();
  const gatewaySupplies = new Map<string, TopologySupplyNode>();
  const directSupplies = new Map<string, TopologySupplyNode>();
  const links = new Map<string, TopologyLink>();
  const addLink = (link: TopologyLink) => {
    const key = JSON.stringify([link.from, link.to]);
    if (!links.get(key)?.active) links.set(key, link);
  };
  if (scope !== "native") {
    for (const activity of gatewayActivities) {
      const { request, stale } = activity;
      const active =
        !overviewExpired && !stale && request.status === "in_progress";
      const timestamp = Date.parse(gatewayEventTime(activity));
      if (!active && !recent(timestamp)) continue;
      const id = recordAgentKey(request, data.agents);
      if (
        agentFilter !== "all" &&
        (agentFilter === "unknown"
          ? !id.endsWith("-unknown")
          : id !== agentFilter)
      ) {
        continue;
      }
      const from = `agent:gateway:${id}`;
      const detail = request.model ?? "网关请求";
      rememberAgent(gatewayAgents, {
        id,
        key: from,
        name: agentNames[id] ?? `${request.agentId} · 客户端来源未知`,
        detail,
        timestamp: Number.isFinite(timestamp) ? timestamp : 0,
        active,
        selectable: agents.has(id),
      });

      const service = request.routing?.service;
      const serviceKey = `service:${service?.serviceId ?? "gateway"}`;
      if (active || !services.has(serviceKey)) {
        services.set(serviceKey, {
          key: serviceKey,
          id: service?.serviceId ?? null,
          name: service?.serviceName || "本机网关",
          detail: service?.modelName || detail,
        });
      }
      addLink({ from, to: serviceKey, active });

      if (request.provider) {
        const supplyKey = `upstream:${request.providerId ?? request.provider}`;
        const supply = data.providers.find(
          ({ id }) => id === request.providerId,
        );
        if (active || !gatewaySupplies.has(supplyKey)) {
          gatewaySupplies.set(supplyKey, {
            key: supplyKey,
            href: supply
              ? `#/providers/${encodeURIComponent(supply.id)}`
              : "#/providers",
            name: supply?.name ?? request.provider,
            detail,
          });
        }
        addLink({ from: serviceKey, to: supplyKey, active });
      }
    }
  }

  if (scope !== "gateway") {
    for (const row of rows) {
      if (
        !row.agentKey ||
        (!row.reported && (row.source === "网关请求" || row.metricRequest))
      ) {
        continue;
      }
      const timestamp = Date.parse(row.time);
      if (!row.active && !recent(timestamp)) continue;
      const agent = agents.get(row.agentKey);
      const connection =
        agent &&
        connectionView({
          agentId: agent.configId,
          productId: agent.id,
          connections: agent.sourceId ? undefined : data.agentConnections,
          now,
        });
      if (scope === "native" && connection?.mode !== "official_login") continue;
      const node = {
        id: row.agentKey,
        name: row.agentName,
        detail: row.title,
        timestamp: Number.isFinite(timestamp) ? timestamp : 0,
        active: row.active,
        selectable: Boolean(agent),
      };
      if (
        connection?.config &&
        connection.mode !== "unknown" &&
        connection.mode !== "gateway"
      ) {
        const name = connection.config.providerName || connection.label;
        const key = `direct:${connection.mode}:${name}`;
        const from = `agent:direct:${node.id}`;
        directSupplies.set(key, {
          key,
          href:
            connection.mode === "official_login"
              ? "#/providers?tab=quotas"
              : "#/providers",
          name,
          detail: connection.label,
        });
        addLink({ from, to: key, active: row.active, direct: true });
        rememberAgent(directAgents, { ...node, key: from });
      } else if (scope === "all" && !gatewayAgents.has(node.id)) {
        rememberAgent(unresolvedAgents, {
          ...node,
          key: `agent:unresolved:${node.id}`,
        });
      }
    }
  }

  if (catalog && scope !== "native" && agentFilter !== "unknown") {
    for (const agent of data.agents) {
      if (agentFilter !== "all" && agentFilter !== agent.id) continue;
      const observed = gatewayAgents.get(agent.id);
      if (observed?.active) continue;
      const configured = overviewServiceAttachment(
        catalog,
        agent,
        data.agentConnections,
        now,
      );
      if (!configured) continue;
      const { attachment, service } = configured;
      const from = `agent:gateway:${agent.id}`;
      const serviceKey = `service:configured:${service.versionId}:${attachment.installed.versionId}`;
      gatewayAgents.set(agent.id, {
        ...(observed ?? {
          id: agent.id,
          key: from,
          name: agent.name,
          detail: "默认网关通路",
          timestamp: 0,
          active: false,
          selectable: true,
        }),
        configured: true,
      });
      addLink({ from, to: serviceKey, active: false, configured: true });
      if (services.has(serviceKey)) continue;
      const { preferred, backups } = configuredCandidates(
        catalog,
        service,
        attachment.installed,
        now,
      );
      services.set(serviceKey, {
        key: serviceKey,
        id: service.id,
        name: service.name,
        detail:
          !preferred || attachment.directorySyncRequired
            ? "已配置 · 目录待同步"
            : "已配置 · 默认通路",
      });
      if (preferred) {
        const key = `upstream:${serviceKey}`;
        gatewaySupplies.set(key, {
          key,
          href: modelServiceHref(service.id),
          name: preferred.name,
          detail: `默认首选 · ${preferred.detail}`,
          backups,
        });
        addLink({ from: serviceKey, to: key, active: false, configured: true });
      }
    }
  }

  return {
    gatewayAgents: [...gatewayAgents.values()],
    directAgents: [...directAgents.values()],
    unresolvedAgents: [...unresolvedAgents.values()],
    services: [...services.values()],
    gatewaySupplies: [...gatewaySupplies.values()],
    directSupplies: [...directSupplies.values()],
    links: [...links.values()],
  };
}
