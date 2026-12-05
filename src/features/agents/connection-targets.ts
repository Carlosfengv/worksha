import type { AgentDiscovery, ConfigAgentId } from "@/shared/types/agent";

export function modelConnectionTargets(
  agents: readonly AgentDiscovery[],
  nativeAgents: readonly ConfigAgentId[],
) {
  return agents.filter(
    (agent) =>
      agent.connectionAdapter === "agent.connection@1" ||
      (agent.found &&
        !agent.readonly &&
        !agent.sourceId &&
        nativeAgents.includes(agent.configId)),
  );
}
