import { timeBounds } from "@/shared/lib/time-range";
import type { McpFilters, McpGroup, McpSnapshot, McpTool } from "./types";

export const defaultFilters: McpFilters = {
  agent: "all",
  days: "all",
  model: "all",
  project: "all",
  tool: "all",
  outcome: "all",
};

export function mcpHref(service: string | undefined, filters: McpFilters) {
  const params = new URLSearchParams();
  for (const [key, value] of Object.entries(filters))
    if (value !== "all")
      params.set(key === "days" && timeBounds(value) ? "window" : key, value);
  return `#/mcp${service ? `/${encodeURIComponent(service)}` : ""}${params.size ? `?${params}` : ""}`;
}

export const serviceFilters = {
  all: "全部服务",
  called: "有调用",
  errors: "有报错",
  configured: "有本机配置",
  history: "未读到本机配置",
  idle: "未见调用",
  unknown: "调用数未知",
};

export type DirectoryRow = McpGroup & {
  tools: McpTool[];
  matchedTool?: McpTool;
  disabled: boolean;
};

export function groupTitle(group: McpGroup) {
  return group.identity === "unattributed"
    ? "未确认服务的工具调用"
    : group.name;
}

function matches(group: McpGroup, filter: string) {
  switch (filter) {
    case "called":
      return (group.callCount ?? 0) > 0;
    case "errors":
      return group.errorCount > 0;
    case "configured":
      return group.configurationCount > 0;
    case "history":
      return group.configurationCount === 0 && group.identity === "server_name";
    case "idle":
      return group.callCount === 0;
    case "unknown":
      return group.callCount === null;
    default:
      return true;
  }
}

export function directoryRows(
  data: McpSnapshot,
  agentNames: Record<string, string>,
  search: string,
  filter: string,
): DirectoryRow[] {
  const term = search.trim().toLowerCase();
  const byGroup = new Map<string, McpTool[]>();
  for (const tool of data.facets.tools ?? []) {
    const tools = byGroup.get(tool.groupId) ?? [];
    tools.push(tool);
    byGroup.set(tool.groupId, tools);
  }
  const configured = new Map(
    data.services
      .filter((s) => s.configurationStatus === "present")
      .map((s) => [s.id, s]),
  );
  const rows: DirectoryRow[] = [];
  for (const group of data.groups) {
    if (!matches(group, filter)) continue;
    const tools = byGroup.get(group.id) ?? [];
    const matchedTool = term
      ? tools.find((t) => t.label.toLowerCase().includes(term))
      : undefined;
    if (term && !matchedTool) {
      const names = [...group.agentIds, ...group.configuredAgentIds].map(
        (id) => agentNames[id] ?? id,
      );
      if (
        ![groupTitle(group), ...names, ...group.projectPaths].some((s) =>
          s.toLowerCase().includes(term),
        )
      )
        continue;
    }
    const configs = group.serviceIds.flatMap((id) => configured.get(id) ?? []);
    const disabled =
      configs.length > 0 && configs.every((s) => s.configuredEnabled === false);
    rows.push({ ...group, tools, matchedTool, disabled });
  }
  return rows;
}

export function configurationLabel(row: DirectoryRow) {
  if (!row.configurationCount) return serviceFilters.history;
  if (row.disabled) return "配置已禁用";
  return `${row.configurationCount} 份配置`;
}

// Sources publish independently. A later scan keeps the previously indexed
// sessions available, while the first scan has no baseline for a total.
export function historyProgress(sources: McpSnapshot["sources"]) {
  const active = sources.filter((s) => s.enabled && s.runtimeActive !== false);
  const waiting = active.filter(
    (s) =>
      !s.error &&
      (s.status === "pending" || (s.status === "scanning" && !s.lastScan)),
  ).length;
  return {
    initializing: waiting > 0,
    checked: active.length - waiting,
    total: active.length,
  };
}
