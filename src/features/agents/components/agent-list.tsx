import { useCallback, useMemo, useState, type ReactNode } from "react";
import type { ColumnDef } from "@tanstack/react-table";
import type { Snapshot } from "@/app/types";
import { Alert, AlertDescription, AlertTitle } from "@/components/ui/alert";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { DataTable, useDataTable } from "@/shared/ui/data-table";
import {
  InfoItem,
  InfoItemContent,
  InfoItemDescription,
  InfoItemLeading,
  InfoItemTitle,
} from "@/components/ui/info-item";
import {
  PageActions,
  PageColumns,
  PageHeader,
  PagePrimary,
} from "@/components/ui/page-layout";
import { useIcon } from "@/lib/icon-context";
import { connectionView } from "@/features/agents/connection-display";
import { activationLabel } from "@/features/providers/components/provider-activation-status";
import { ProviderConfigControl } from "@/features/providers/components/provider-config-control";
import { AgentServiceControl } from "@/features/model-services/components/agent-service-control";
import type { ModelServiceCatalog } from "@/features/model-services/types";
import type { NativeConfig, ProviderStatus } from "@/features/providers/types";
import { sourceLabel } from "@/features/sessions/display";
import { SessionSourceControl } from "@/features/sessions/components/session-source";
import { useSharedRead } from "@/shared/hooks/use-shared-read";
import { providerStatusResource } from "@/features/providers/queries";
import { modelServicesResource } from "@/features/model-services/queries";
import { fullPluginDirectoryResource } from "@/features/plugins/queries";
import type { AgentDiscovery, AgentProductId } from "@/shared/types/agent";
import type { Status as SourcePackage } from "../../../../contracts/plugins/sources/types";
import { sourceStatus } from "../source-status";
import { PluginAgentConnection } from "./plugin-agent-connection";
import { agentDetailHref } from "./agent-detail-layout";
import { EntityMark } from "@/shared/ui/entity-mark";

const testedAgentBaselines: Record<string, string> = {
  claude: "2.1.34",
  opencode: "2.0.8",
  codex: "0.166.0",
};

function compareSemver(installed: string, baseline: string): number | null {
  const parse = (v: string) => {
    const match = v.match(/(\d+)\.(\d+)\.(\d+)/);
    return match
      ? [Number(match[1]), Number(match[2]), Number(match[3])]
      : null;
  };
  const a = parse(installed);
  const b = parse(baseline);
  if (!a || !b) return null;
  for (let i = 0; i < 3; i += 1) {
    if (a[i] !== b[i]) return a[i] - b[i];
  }
  return 0;
}

type AgentRow = {
  agent: AgentDiscovery;
  sourcePackage?: SourcePackage;
  data: Snapshot;
  status: ProviderStatus | null;
  checking: boolean;
  unavailable: boolean;
  services: ModelServiceCatalog | null;
  servicesUnavailable: boolean;
  reloadServices: () => void;
  refresh?: () => Promise<void>;
  onSelect: (
    agent: AgentDiscovery,
    config: NativeConfig,
    providerId: string,
  ) => void;
};
const columns: ColumnDef<AgentRow>[] = [
  {
    id: "agent",
    header: "Agent",
    size: 384,
    cell: function AgentCell({ row: { original: item } }) {
      const { agent, data, status } = item;
      const source = data.sessionSources.find(
        (s) => s.agentId === agent.family,
      );
      const connection = connectionView({
        agentId: agent.configId,
        productId: agent.id,
        connections: data.agentConnections,
        source,
      });
      const activation = status
        ? activationLabel(status, agent.configId)
        : null;
      const version =
        agent.id === "opencode-desktop"
          ? undefined
          : status?.runtimes.find((r) => r.agentId === agent.configId)?.version;
      const baseline = testedAgentBaselines[agent.family];
      const versionBehind =
        version && baseline
          ? (compareSemver(version, baseline) ?? 0) < 0
          : false;
      return (
        <InfoItem className="min-w-48 items-start px-0 py-1 whitespace-normal">
          <InfoItemLeading className="mt-0.5 size-8 rounded-lg border border-border-subtle bg-surface-raised">
            <EntityMark kind="agent" name={agent.name} size={20} />
          </InfoItemLeading>
          <InfoItemContent>
            <div className="flex flex-wrap items-center gap-x-2 gap-y-1">
              <InfoItemTitle>
                <a
                  href={agentDetailHref(agent.id)}
                  data-workspace-resource
                  data-workspace-title={agent.name}
                  aria-label={`详情 ${agent.name}`}
                  title={agent.name}
                  className="block max-w-56 truncate rounded-sm outline-none focus-visible:ring-1 focus-visible:ring-focus-ring"
                >
                  {agent.name}
                </a>
              </InfoItemTitle>
              {version && (
                <span className="font-mono text-label text-fg-subtle">
                  {version}
                </span>
              )}
              {versionBehind && baseline && (
                <Badge
                  size="sm"
                  variant="solid"
                  status="warning"
                  title={`已验证兼容基线 v${baseline}`}
                >
                  基线 v{baseline}
                </Badge>
              )}
            </div>
            <InfoItemDescription
              title={
                !agent.sourceId
                  ? [connection.description, source?.error]
                      .filter(Boolean)
                      .join(" · ")
                  : undefined
              }
            >
              {agent.readonly || agent.sourceId ? (
                <>
                  {agent.connectionAdapter &&
                    connection.mode !== "unknown" &&
                    `${connection.label} · `}
                  {sourceStatus(agent, item.sourcePackage)}
                </>
              ) : (
                <>
                  {connection.label} · {connection.title}
                  {agent.family === "opencode" ? " · 默认模型配置共享" : ""}
                  {!connection.showNative && ` · ${sourceLabel(source)}`}
                </>
              )}
            </InfoItemDescription>
            {activation && (
              <Badge size="sm" status="warning">
                {activation}
              </Badge>
            )}
            {connection.nativeDefault &&
              source &&
              !source.enabled &&
              source.runtimeActive !== false &&
              item.refresh && (
                <SessionSourceControl
                  source={source}
                  refresh={item.refresh}
                  compact
                />
              )}
          </InfoItemContent>
        </InfoItem>
      );
    },
  },
  {
    id: "provider",
    size: 264,
    header: () => <span className="block text-right">当前模型分发通路</span>,
    cell: ({ row: { original: item } }) =>
      item.agent.sourceId &&
      !item.agent.found &&
      !item.agent.connectionAdapter ? (
        <div className="flex justify-end">
          <Button asChild variant="tertiary" size="sm">
            <a href={agentDetailHref(item.agent.id, "connection")}>
              连接与观测<span className="sr-only"> {item.agent.name}</span>
            </a>
          </Button>
        </div>
      ) : (item.agent.readonly || item.agent.sourceId) &&
        !item.agent.connectionAdapter ? (
        <span className="block text-right text-label text-fg-muted">
          仅观测
        </span>
      ) : (
        <div
          className="flex justify-end"
          onClick={(event) => event.stopPropagation()}
          onKeyDown={(event) => event.stopPropagation()}
        >
          {item.agent.connectionAdapter ? (
            <PluginAgentConnection
              compact
              agent={item.agent}
              providers={item.data.providers}
              refresh={item.refresh}
            />
          ) : (
            <AgentServiceControl
              compact
              agentId={item.agent.configId}
              agentProductId={item.agent.id as AgentProductId}
              name={item.agent.name}
              providers={item.data.providers}
              status={item.status}
              catalog={item.services}
              checking={item.checking}
              unavailable={item.unavailable}
              servicesUnavailable={item.servicesUnavailable}
              onProviderSelect={(config, providerId) =>
                item.onSelect(item.agent, config, providerId)
              }
              reload={item.reloadServices}
            />
          )}
        </div>
      ),
  },
];

function AgentTable({
  data,
  agents,
  sourcePackages,
  status,
  checking,
  unavailable,
  services,
  servicesUnavailable,
  reloadServices,
  refresh,
  onSelect,
  onInspectAgent,
  activeId,
}: Omit<AgentRow, "agent" | "sourcePackage"> & {
  agents: AgentDiscovery[];
  sourcePackages?: SourcePackage[];
  onInspectAgent?: (agent: AgentDiscovery) => void;
  activeId?: string;
}) {
  const rows = useMemo(
    () =>
      agents.map((agent) => ({
        agent,
        sourcePackage: sourcePackages?.find(
          (item) => item.enabled && item.manifest.id === agent.pluginId,
        ),
        data,
        status,
        checking,
        unavailable,
        services,
        servicesUnavailable,
        reloadServices,
        refresh,
        onSelect,
      })),
    [
      agents,
      sourcePackages,
      data,
      status,
      checking,
      unavailable,
      onSelect,
      services,
      servicesUnavailable,
      reloadServices,
      refresh,
    ],
  );
  const { table } = useDataTable({
    data: rows,
    columns,
    getRowId: (row) => row.agent.id,
    manualPagination: true,
    enableRowSelection: false,
    enableSorting: false,
    enableHiding: false,
  });
  return (
    <DataTable
      table={table}
      role="region"
      showPagination={false}
      aria-label="Agent 列表"
      activeRowId={activeId}
      data-workspace-row-preview={onInspectAgent ? true : undefined}
      emptyMessage="尚未发现 Agent"
      onRowActivate={(row) => {
        if (onInspectAgent) {
          onInspectAgent(row.original.agent);
          return;
        }
        window.location.hash = agentDetailHref(row.original.agent.id);
      }}
    />
  );
}

export function AgentList({
  data,
  agents = data.agents,
  refresh,
  onInspectAgent,
  activeId,
  inspector,
  headerExtraActions,
  beforeColumns,
}: {
  data: Snapshot;
  agents?: AgentDiscovery[];
  refresh?: () => Promise<void>;
  onInspectAgent?: (agent: AgentDiscovery) => void;
  activeId?: string;
  inspector?: ReactNode;
  headerExtraActions?: ReactNode;
  beforeColumns?: ReactNode;
}) {
  const Refresh = useIcon("rotate-ccw");
  const status = useSharedRead(providerStatusResource);
  const services = useSharedRead(modelServicesResource);
  const sources = useSharedRead(
    fullPluginDirectoryResource,
    agents.some((agent) => agent.found && !!agent.sourceId),
  );
  const reloadProviderStatus = status.invalidate;
  const reloadServiceCatalog = services.invalidate;
  const reloadServices = useCallback(() => {
    reloadProviderStatus();
    reloadServiceCatalog();
  }, [reloadProviderStatus, reloadServiceCatalog]);
  const [active, setActive] = useState<AgentDiscovery | null>(null);
  const [refreshing, setRefreshing] = useState(false);
  const [refreshError, setRefreshError] = useState("");
  const refreshList = async () => {
    if (refreshing) return;
    setRefreshing(true);
    setRefreshError("");
    try {
      await Promise.all([
        refresh?.(),
        status.reload(),
        services.reload(),
        sources.reload(),
      ]);
    } catch (reason) {
      setRefreshError(
        reason instanceof Error ? reason.message : String(reason),
      );
    } finally {
      setRefreshing(false);
    }
  };
  const renderTable = (
    openSwitch: (config: NativeConfig, providerId: string) => void,
    busy = false,
  ) => (
    <AgentTable
      data={data}
      agents={agents}
      sourcePackages={sources.error ? undefined : sources.data?.items}
      status={status.data}
      checking={status.loading || busy}
      unavailable={!!status.error}
      services={services.data}
      servicesUnavailable={!!services.error}
      reloadServices={reloadServices}
      refresh={refresh}
      onInspectAgent={onInspectAgent}
      activeId={activeId}
      onSelect={(agent, config, providerId) => {
        setActive(agent);
        openSwitch(config, providerId);
      }}
    />
  );
  return (
    <div className="min-w-0 space-y-3">
      <PageHeader className="items-center px-0">
        <div className="flex items-center gap-2">
          <h2 className="text-title font-medium">本机 Agents</h2>
          <span className="hidden text-label text-fg-subtle lg:inline">
            客户端版本提示、模型服务或官方订阅直连，以及各客户端专属用量、项目与会话
          </span>
        </div>
        <PageActions>
          {headerExtraActions}
          <Button
            variant="tertiary"
            size="sm"
            leadingIcon={Refresh}
            loading={refreshing}
            disabled={refreshing}
            onClick={() => void refreshList()}
          >
            重新读取配置
          </Button>
        </PageActions>
      </PageHeader>
      {beforeColumns}
      {(refreshError || status.error) && (
        <Alert status="warning" role="alert">
          <AlertTitle>
            {refreshError ? "列表更新未完成" : "Provider 配置读取未完成"}
          </AlertTitle>
          <AlertDescription>
            {refreshError || `${status.error}。重新读取后再切换。`}
          </AlertDescription>
        </Alert>
      )}
      <PageColumns
        asideWidth={inspector ? "26rem" : 0}
        columnsAt="xl"
        className={inspector ? "gap-3" : "gap-0"}
      >
        <PagePrimary className="w-full">
          {status.data ? (
            <ProviderConfigControl
              status={status.data}
              providers={data.providers}
              reload={status.invalidate}
              checking={status.loading || !!status.error}
              onlyAgent={active?.configId}
              agentProductId={active?.id ?? ""}
              renderPicker={renderTable}
            />
          ) : (
            renderTable(() => {})
          )}
        </PagePrimary>
        {inspector}
      </PageColumns>
    </div>
  );
}
