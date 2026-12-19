import { useEffect, useEffectEvent, useRef, useState } from "react";
import { useSharedRead } from "@/shared/hooks/use-shared-read";
import type { AgentDiscovery } from "@/shared/types/agent";
import {
  checkReleases,
  expired,
  installations,
  installedProduct,
} from "./installations";
import type { InstallationGroup } from "./types";

// The service persists successful lookups for a day. Avoid retry loops on
// network errors, including remounts while switching between workspace tabs.
const retryAfter = new Map<string, number>();

export function useAgentUpdates(agents: AgentDiscovery[]) {
  const inventory = useSharedRead(installations);
  const { data, error, invalidate } = inventory;
  const [checking, setChecking] = useState(false);
  const [failed, setFailed] = useState<string[]>([]);
  const running = useRef(false);

  const check = async (automatic: boolean) => {
    if (!data || error || running.current) return;
    const groups = new Set<InstallationGroup>();
    for (const agent of agents) {
      const match = installedProduct(agent, data);
      if (
        !match ||
        !match.item ||
        match.item.kind === "bundled" ||
        !match.channels.length
      )
        continue;
      const { group, channels } = match;
      if (group.activeOperation) continue;
      if (
        automatic &&
        (!channels.some(expired) ||
          (retryAfter.get(group.agentId) ?? 0) > Date.now())
      )
        continue;
      groups.add(group);
    }
    if (!groups.size) return;
    running.current = true;
    setChecking(true);
    setFailed([]);
    for (const { agentId } of groups)
      retryAfter.set(agentId, Date.now() + 15 * 60_000);
    try {
      setFailed(await checkReleases([...groups]));
      await invalidate();
    } finally {
      running.current = false;
      setChecking(false);
    }
  };

  const checkVisible = useEffectEvent(() => {
    if (document.visibilityState === "visible") void check(true);
  });

  useEffect(() => {
    if (!data || error) return;
    const visible = () => checkVisible();
    visible();
    document.addEventListener("visibilitychange", visible);
    return () => document.removeEventListener("visibilitychange", visible);
  }, [data, error, agents]);

  useEffect(() => {
    if (!data?.groups.some((g) => g.activeOperation) || error) return;
    const timer = window.setTimeout(() => void invalidate(), 3000);
    return () => window.clearTimeout(timer);
  }, [data, error, invalidate]);

  return { inventory, checking, failed, check: () => check(false) };
}
