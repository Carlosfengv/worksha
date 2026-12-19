import {
  ANTIGRAVITY_PLUGIN_ID,
  GROK_PLUGIN_ID,
} from "@/features/plugins/bundled-sources";
import { createReadResource } from "@/shared/lib/read-resource";
import type { AgentDiscovery } from "@/shared/types/agent";
import { bundledDshAgent } from "./bundled-source";
import { agentVersionsApi } from "./api";
import type {
  AgentInstallation,
  AgentRelease,
  InstallationGroup,
  InstallationInventory,
} from "./types";

export const installations = createReadResource(() => agentVersionsApi.list(), {
  interval: false,
});

function product(agent: AgentDiscovery) {
  if (agent.id === bundledDshAgent.id) return { id: "dsh", desktop: true };
  if (agent.pluginId === ANTIGRAVITY_PLUGIN_ID) {
    if (agent.id === ANTIGRAVITY_PLUGIN_ID + ":app")
      return { id: "antigravity", desktop: true };
    if (agent.id === ANTIGRAVITY_PLUGIN_ID + ":cli")
      return { id: "antigravity", desktop: false };
    return null;
  }
  if (agent.pluginId === GROK_PLUGIN_ID) return { id: "grok", desktop: false };
  if (agent.sourceId || agent.pluginId) return null;
  return { id: agent.configId, desktop: agent.id.endsWith("-desktop") };
}

const desktopCopy = (item: AgentInstallation) =>
  item.kind === "desktop" || item.kind === "managedDesktop";

export function installedProduct(
  agent: AgentDiscovery,
  inventory: InstallationInventory | null,
) {
  const target = product(agent);
  if (!target) return null;
  const group = inventory?.groups.find((g) => g.agentId === target.id);
  if (!group) return undefined;

  // A shared provider, data directory, or session grant is not an installation.
  const matches = group.installations.filter(
    (i) => desktopCopy(i) === target.desktop,
  );
  const usable = matches.filter((i) => i.executable);
  const independent = usable.filter((i) => i.kind !== "bundled");
  const item =
    usable.find((i) => i.id === group.preferredId) ??
    independent.find((i) => i.onPath) ??
    independent[0] ??
    usable[0];
  const channels =
    group.releases?.filter((r) => r.desktop === target.desktop) ?? [];
  const source = channels.find((r) => r.source === item?.update?.source);
  return {
    group,
    item,
    channels,
    source,
    invalid: !item && matches.length > 0,
    canInstall: channels.some((r) => r.managed),
  };
}

export function expired(r: AgentRelease) {
  const age = Date.now() - Date.parse(r.checkedAt ?? "");
  return (
    r.stale ||
    !!r.error ||
    !r.latest ||
    !Number.isFinite(age) ||
    age < 0 ||
    age >= 86_400_000
  );
}

const inFlight = new Map<string, Promise<unknown>>();
export function checkRelease(id: string) {
  const pending = inFlight.get(id);
  if (pending) return pending;
  const request = agentVersionsApi.check(id).finally(() => inFlight.delete(id));
  inFlight.set(id, request);
  return request;
}

export async function checkReleases(groups: InstallationGroup[]) {
  const failures: string[] = [];
  for (let i = 0; i < groups.length; i += 2) {
    const batch = groups.slice(i, i + 2);
    const results = await Promise.allSettled(
      batch.map((g) => checkRelease(g.agentId)),
    );
    batch.forEach((g, index) => {
      if (results[index].status === "rejected") failures.push(g.name);
    });
  }
  return failures;
}
