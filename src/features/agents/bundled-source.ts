import { bundledAntigravityManifest } from "@/features/plugins/bundled-antigravity";
import { bundledDshManifest } from "@/features/plugins/bundled-dsh";
import type { AgentDiscovery } from "@/shared/types/agent";

// Expose onboarding before the reader has published a directory. Discovery
// and connection state must still come from the service.
function bundledProduct(
  manifest: typeof bundledDshManifest | typeof bundledAntigravityManifest,
  product: { id: string; displayName: string },
): AgentDiscovery {
  const id = `${manifest.id}:${product.id}`;
  return {
    id,
    configId: id,
    family: manifest.id,
    name: product.displayName,
    pluginId: manifest.id,
    sourceId: `${manifest.id}:${manifest.source.id}`,
    capabilities: manifest.capabilities,
    readonly: true,
    found: false,
    connected: false,
    location: null,
  };
}

export const bundledDshAgent: AgentDiscovery = {
  ...bundledProduct(bundledDshManifest, bundledDshManifest.source.products[0]),
  connectionAdapter: "agent.connection@1",
};

const bundledAgents = [
  bundledDshAgent,
  ...bundledAntigravityManifest.source.products
    .filter(({ id }) => id === "app" || id === "cli")
    .map((product) => bundledProduct(bundledAntigravityManifest, product)),
];

export function withBundledAgents(discovered: readonly AgentDiscovery[]) {
  const ids = new Set(discovered.map(({ id }) => id));
  return [
    ...discovered.map((agent) =>
      agent.id === bundledDshAgent.id && !agent.connectionAdapter
        ? { ...agent, connectionAdapter: bundledDshAgent.connectionAdapter }
        : agent,
    ),
    ...bundledAgents.filter(({ id }) => !ids.has(id)),
  ];
}

// The signed source retains IDE attribution for old records and deep links.
// A shared source grant does not establish a separate local IDE connection.
export function isListedAgent(agent: Pick<AgentDiscovery, "id">) {
  return agent.id !== `${bundledAntigravityManifest.id}:ide`;
}

export function countActiveAgents(agents: readonly AgentDiscovery[]) {
  return agents.filter(
    (agent) => isListedAgent(agent) && (agent.found || agent.connected),
  ).length;
}
