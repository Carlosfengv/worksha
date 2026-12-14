import { bundledAntigravityManifest } from "@/features/plugins/bundled-antigravity";
import { bundledDshManifest } from "@/features/plugins/bundled-dsh";
import type { AgentDiscovery } from "@/shared/types/agent";

const manifest = bundledDshManifest;
const product = manifest.source.products[0];
const productId = `${manifest.id}:${product.id}`;

// The bundled model bridge is available before a session source is installed.
export const bundledDshAgent: AgentDiscovery = {
  id: productId,
  configId: productId,
  family: manifest.id,
  name: product.displayName,
  pluginId: manifest.id,
  sourceId: `${manifest.id}:${manifest.source.id}`,
  capabilities: manifest.capabilities,
  connectionAdapter: "agent.connection@1",
  readonly: true,
  found: false,
  connected: false,
  location: null,
};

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
