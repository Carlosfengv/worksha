import { useEffect, useMemo, useRef, useState } from "react";
import { useAgentDirectory } from "@/shared/hooks/use-agent-directory";
import { useBackendReadEpoch } from "@/shared/hooks/use-backend-read-epoch";
import { backendReadEpoch } from "@/shared/lib/backend-recovery";
import { DesktopError } from "@/shared/lib/desktop-command";
import { periodFields } from "@/shared/lib/time-range";
import { mcpApi } from "../api";
import { historyProgress } from "../directory";
import type { McpFilters, McpQuery, McpSnapshot } from "../types";

type SnapshotState = {
  query: McpQuery;
  data: McpSnapshot | null;
  loading: boolean;
  error: string | null;
};

function failed(previous: SnapshotState, reason: unknown) {
  const keep =
    !(reason instanceof DesktopError) ||
    ["transport_timeout", "transport_connection", "busy"].includes(reason.code);
  return {
    ...previous,
    data: keep ? previous.data : null,
    loading: false,
    error: reason instanceof Error ? reason.message : String(reason),
  };
}

export function useMcpSnapshot(
  enabled: boolean,
  service: string | undefined,
  { agent, days, model, project, tool, outcome }: McpFilters,
  refreshToken?: number | string,
  sourceRevision?: string,
  inactiveSources?: string[],
) {
  const epoch = useBackendReadEpoch();
  const { agentFamily } = useAgentDirectory();
  const [refresh, setRefresh] = useState(0);
  const [more, setMore] = useState(false);
  const sequence = useRef(0);
  // A new authorization or backend generation must discard the previous
  // snapshot even when the visible filter values haven't changed.
  const scope = useMemo(
    () => ({
      enabled,
      epoch,
      sourceRevision,
      query: {
        agent: agent === "all" ? undefined : agent,
        ...periodFields(days),
        model: model === "all" ? undefined : model,
        project: project === "all" ? undefined : project,
        tool: tool === "all" ? undefined : tool,
        outcome: outcome === "all" ? undefined : outcome,
        service,
      },
    }),
    [
      agent,
      days,
      model,
      project,
      tool,
      outcome,
      service,
      epoch,
      sourceRevision,
      enabled,
    ],
  );
  const { query } = scope;
  const [state, setState] = useState<SnapshotState | null>(null);
  useEffect(() => {
    if (!enabled) return;
    const token = ++sequence.current;
    const current = () =>
      token === sequence.current && epoch === backendReadEpoch();
    setMore(false);
    setState((old) => ({
      query,
      data: old?.query === query ? old.data : null,
      loading: true,
      error: null,
    }));
    async function read(retry: boolean) {
      try {
        const data = await mcpApi.mcp(query);
        if (current()) setState({ query, data, loading: false, error: null });
      } catch (reason) {
        if (!current()) return;
        // Publishing a source can invalidate a read in flight. Drop the old
        // data and retry once against the new revision, without a cursor.
        if (
          retry &&
          reason instanceof DesktopError &&
          reason.code === "stale_snapshot"
        ) {
          setState({ query, data: null, loading: true, error: null });
          await read(false);
        } else {
          setState((old) => old && failed(old, reason));
        }
      }
    }
    void read(true);
    return () => {
      sequence.current = token + 1;
    };
  }, [enabled, query, refresh, refreshToken, epoch]);

  const current = state?.query === query ? state : null;
  const data = current?.data ?? null;
  const loading = !current || current.loading;
  const family = agentFamily(agent);
  // The native MCP snapshot can omit runtimeActive. A source disabled at
  // startup still has consent but will never publish a first scan.
  const sources =
    data?.sources
      .filter(
        (s) => agent === "all" || agent === "unknown" || s.agentId === family,
      )
      .map((s) =>
        inactiveSources?.includes(s.agentId)
          ? { ...s, runtimeActive: false }
          : s,
      ) ?? [];
  const progress = historyProgress(sources);
  // The shell can miss a fast source transition between two snapshots.
  // Recheck only while waiting for the first scan, after the last read ends.
  useEffect(() => {
    if (!progress.initializing || loading || current?.error) return;
    const check = () => {
      if (document.visibilityState === "visible") setRefresh((n) => n + 1);
    };
    const timer = window.setTimeout(check, 2000);
    document.addEventListener("visibilitychange", check);
    return () => {
      window.clearTimeout(timer);
      document.removeEventListener("visibilitychange", check);
    };
  }, [progress.initializing, loading, current]);

  async function loadMore() {
    if (!data?.nextCursor || loading || more) return;
    const token = sequence.current;
    setMore(true);
    try {
      const next = await mcpApi.mcp({
        ...data.appliedFilter,
        cursor: data.nextCursor,
      });
      if (sequence.current === token && epoch === backendReadEpoch()) {
        const calls = [...data.calls];
        const seen = new Set(calls.map(({ call }) => call.id));
        for (const item of next.calls) {
          if (seen.has(item.call.id)) continue;
          seen.add(item.call.id);
          calls.push(item);
        }
        setState({
          query,
          data: { ...next, calls },
          error: null,
          loading: false,
        });
      }
    } catch (reason) {
      if (sequence.current === token && epoch === backendReadEpoch())
        setState((old) => old && failed(old, reason));
    } finally {
      if (sequence.current === token && epoch === backendReadEpoch())
        setMore(false);
    }
  }
  function reload() {
    setState((old) => old && { ...old, loading: true });
    setRefresh((n) => n + 1);
  }
  return {
    data,
    sources,
    progress,
    loading,
    error: current?.error ?? null,
    more,
    loadMore,
    reload,
    epoch,
  };
}
