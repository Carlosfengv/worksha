import { useState } from "react";
import type { Snapshot } from "@/app/types";
import { Button } from "@/components/ui/button";
import { PageAside, PageHeader } from "@/components/ui/page-layout";
import { useIcon } from "@/lib/icon-context";
import { AgentList } from "@/features/agents/components/agent-list";
import type { ProviderModelSelection } from "@/features/providers/navigation";
import { ConnectionEmpty } from "@/shared/ui/connection-empty";
import { bundledDshAgent, isListedAgent } from "./bundled-source";
import { AgentDetail } from "./components/agent-detail";
import { SourceAgentDetail } from "./components/source-agent-detail";
import { LocalConnectionsPanel } from "./components/local-connections";
import { AgentProfileOverview } from "./components/agent-profile-overview";

export function AgentsPage({
  data,
  selectedId,
  selectedTab,
  modelSelection,
  refresh,
}: {
  data: Snapshot | null;
  selectedId?: string;
  selectedTab?: string;
  modelSelection?: ProviderModelSelection;
  refresh: () => Promise<void>;
}) {
  const [inspectedId, setInspectedId] = useState<string | null | undefined>();
  const [connectionsOpen, setConnectionsOpen] = useState(false);
  const Close = useIcon("x");
  const Plus = useIcon("plus");

  if (!data)
    return (
      <div className="min-w-0 space-y-4">
        <PageHeader className="px-0">
          <h2 className="text-title font-medium">本机 Agents</h2>
        </PageHeader>
        <ConnectionEmpty title="尚未连接本机数据" icon="brain" />
      </div>
    );
  const agents = [
    ...data.agents.map((agent) =>
      agent.id === bundledDshAgent.id && !agent.connectionAdapter
        ? { ...agent, connectionAdapter: bundledDshAgent.connectionAdapter }
        : agent,
    ),
    ...(!data.agents.some(({ id }) => id === bundledDshAgent.id)
      ? [bundledDshAgent]
      : []),
  ];
  const selected =
    agents.find((agent) => agent.id === selectedId) ??
    agents.find((agent) => agent.configId === selectedId) ??
    agents.find((agent) => agent.family === selectedId);
  if (selectedId && !selected)
    return (
      <ConnectionEmpty
        title="找不到此 Agent"
        description="返回列表查看可用 Agent。"
        action="返回列表"
        onAction={() => {
          window.location.hash = "/agents";
        }}
      />
    );
  if (selected?.readonly || selected?.sourceId)
    return (
      <SourceAgentDetail
        key={selected.id}
        agent={selected}
        tab={selectedTab}
        data={data}
        modelSelection={modelSelection}
        refresh={refresh}
      />
    );
  if (selected)
    return (
      <AgentDetail
        key={`${selected.id}:${JSON.stringify(data.hiddenProjects ?? [])}`}
        agent={selected}
        source={data.sessionSources.find((s) => s.agentId === selected.family)}
        tab={selectedTab}
        refresh={refresh}
        data={data}
        modelSelection={modelSelection}
      />
    );

  const listedAgents = agents.filter(isListedAgent);
  const inspected =
    inspectedId === undefined
      ? listedAgents.find((agent) => !agent.sourceId && agent.found)
      : listedAgents.find((agent) => agent.id === inspectedId);

  return (
    <div className="min-w-0 space-y-3">
      <AgentList
        data={data}
        agents={listedAgents}
        refresh={refresh}
        onInspectAgent={(agent) => setInspectedId(agent.id)}
        activeId={inspected?.id}
        headerExtraActions={
          <Button
            variant={connectionsOpen ? "secondary" : "tertiary"}
            size="sm"
            leadingIcon={connectionsOpen ? undefined : Plus}
            aria-expanded={connectionsOpen}
            onClick={() => setConnectionsOpen((open) => !open)}
          >
            {connectionsOpen ? "收起本机连接与预算" : "添加本机通用连接"}
          </Button>
        }
        beforeColumns={
          connectionsOpen ? (
            <LocalConnectionsPanel onClose={() => setConnectionsOpen(false)} />
          ) : null
        }
        inspector={
          inspected && (
            <PageAside
              aria-label="Agent 详情检视器"
              className="@container space-y-3 rounded-xl border border-border bg-surface-floating p-3.5 shadow-xs"
            >
              <div className="flex items-center justify-between gap-2 border-b border-border-subtle pb-2">
                <span className="text-label font-medium text-fg-muted">
                  客户端档案与观测详情
                </span>
                <Button
                  variant="ghost"
                  size="xs"
                  iconOnly
                  aria-label="收起面板"
                  onClick={() => setInspectedId(null)}
                >
                  <Close aria-hidden="true" />
                </Button>
              </div>
              {inspected.readonly || inspected.sourceId ? (
                <SourceAgentDetail
                  key={inspected.id}
                  agent={inspected}
                  data={data}
                  refresh={refresh}
                />
              ) : (
                <AgentProfileOverview
                  key={`${inspected.id}:${JSON.stringify(data.hiddenProjects ?? [])}`}
                  agent={inspected}
                  data={data}
                />
              )}
            </PageAside>
          )
        }
      />
    </div>
  );
}
