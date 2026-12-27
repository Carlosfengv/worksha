import { appApi } from "@/app/api";
import { domainApi } from "@/features/domain/api";
import { mcpApi } from "@/features/mcp/api";
import type { McpGroup, McpService } from "@/features/mcp/types";
import type { SessionSource } from "@/features/sessions/types";
import { DesktopError } from "@/shared/lib/desktop-command";
import { mcpGroup, mcpCalls } from "./data";

const sourceId = "example:mcp";
const observedAt = "2026-12-22T09:21:10Z";
const configured = "b".repeat(64);
const used = "a".repeat(64);
const archived = "c".repeat(64);
const unverified = "9".repeat(64);

function sessionSource(agentId: string, status: string): SessionSource {
  const scanned = status === "ready" || status === "partial";
  return {
    agentId,
    enabled: true,
    runtimeActive: true,
    locations: [],
    status,
    sessionCount: scanned ? 10 : 0,
    scannedFiles: scanned ? 10 : 0,
    totalFiles: 10,
    skippedFiles: status === "partial" ? 1 : 0,
    lastScan: scanned ? observedAt : null,
    error: null,
    versions: [],
    capabilities: [],
  };
}

export function installMcpDirectory(params: URLSearchParams) {
  const snapshot = appApi.snapshot;
  appApi.snapshot = async () => {
    const data = await snapshot();
    return {
      ...data,
      sessionSources: params.has("startup")
        ? [{ ...sessionSource("stopped", "pending"), runtimeActive: false }]
        : data.sessionSources,
      agents: [
        ...data.agents,
        {
          id: "example:desktop",
          name: "Example Desktop",
          family: "example",
          configId: "example:desktop",
          capabilities: params.has("unsupported")
            ? []
            : ["domain.mcp-source@1"],
          sourceId,
          found: true,
          connected: true,
          location: null,
        },
      ],
    };
  };
  domainApi.catalog = async () => ({
    catalog: {
      apiVersion: "1",
      revision: "1",
      providers: [],
      products: [
        { id: "example:desktop", displayName: "Example Desktop", sourceId },
      ],
      sources: [
        {
          id: sourceId,
          providerKey: "fixture",
          productIds: ["example:desktop"],
          status: {
            authorization: "authorized",
            freshness: "current",
            enabled: true,
            grantRevision: "1",
            runtimeActive: true,
          },
        },
      ],
    },
    consents: [],
  });
  domainApi.facts = async (query) => {
    window.scopeQueries.push({ feature: "mcp-plugin", query: { ...query } });
    const catalog = query.kind === "mcp-catalog";
    const revoked = params.has("revoked");
    const complete = catalog || revoked || params.has("complete");
    return {
      asOf: observedAt,
      appliedQuery: query,
      hiddenProjects: [],
      overlapUnknown: false,
      snapshotToken: "fixture",
      sourceSummaries: [],
      sourceStates: [
        {
          authorization: revoked ? "revoked" : "authorized",
          coverage: complete ? "complete" : "partial",
          freshness: complete ? "current" : "stale",
          sourceId,
        },
      ],
      items:
        catalog && !revoked
          ? [
              {
                id: "1",
                identity: {
                  sourceId,
                  observedAt,
                  providerKey: "fixture",
                  epoch: "1",
                  grantRevision: "1",
                  implementationIdentity: "fixture",
                  evidence: "source-reported",
                },
                sourceRevision: "1",
                value: {
                  kind: "mcp-catalog",
                  value: {
                    serverName: "Plugin Notes",
                    nativeId: "1",
                    toolNames: ["new_note"],
                  },
                },
              },
            ]
          : [],
    };
  };
  const unused: McpGroup = {
    ...mcpGroup,
    id: configured,
    serviceIds: ["files"],
    name: "files",
    callCount: 0,
    agentIds: [],
    returnedCount: 0,
    sessionCount: 0,
    tokenMissingCalls: 0,
    durationSamples: 0,
    p95Ms: null,
  };
  const services: McpService[] = [
    {
      id: "files",
      name: "files",
      agentId: "claude",
      applicableAgentIds: unused.configuredAgentIds,
      projectPath: null,
      configuredEnabled: false,
      configurationStatus: "present",
      connectionStatus: "unknown",
      observationStatus: "native_history",
      sources: [
        {
          scope: "local",
          path: "/sample/.claude.json",
          modifiedAt: observedAt,
        },
      ],
      transport: "stdio",
      callCount: 0,
      recordedToolCount: 0,
      sessionCount: 0,
      toolCatalogCount: null,
      returnedCount: 0,
      errorCount: 0,
      errorRate: null,
      unknownCount: 0,
      durationSamples: 0,
      p95Ms: null,
      lastCallAt: null,
    },
  ];
  const tools = [
    {
      id: "d".repeat(64),
      groupId: used,
      label: "get_issue",
      callCount: 52,
      errorCount: 0,
    },
    {
      id: archived,
      groupId: used,
      label: "archive_issue",
      callCount: 1,
      errorCount: 1,
    },
  ];
  let startup = params.has("startup");
  let stale = false;
  window.releaseMcpRefresh = () => {
    startup = false;
    stale = params.has("stale");
  };
  mcpApi.mcp = async (query) => {
    window.scopeQueries.push({ feature: "mcp", query: { ...query } });
    if (stale) {
      stale = false;
      throw new DesktopError({ code: "stale_snapshot", message: "来源已更新" });
    }
    const issues: McpGroup = {
      ...mcpGroup,
      id: used,
      configurationCount: 0,
      configuredAgentIds: [],
      name: "issues",
      callCount: 53,
      errorCount: 1,
      returnedCount: 52,
      agentIds: ["claude-code-cli"],
      lastCallAt: observedAt,
    };
    const unknown: McpGroup = {
      ...unused,
      id: "e".repeat(64),
      name: "search",
      callCount: null,
      serviceIds: [],
    };
    const groups = [unused, unknown, issues];
    const sources: SessionSource[] = [];
    const facets = [...tools];
    if (params.has("unverified")) {
      sources.push(sessionSource("opencode", "ready"), {
        ...sessionSource("hermes", "missing"),
        error: "未找到 Hermes Agent 会话库",
        lastScan: observedAt,
      });
      groups.push({
        ...issues,
        id: unverified,
        name: "来源未知",
        agentIds: ["opencode-unknown"],
        identity: "unattributed",
        callCount: 19,
        returnedCount: 18,
        sessionCount: 7,
      });
      facets.push({
        id: "8".repeat(64),
        groupId: unverified,
        label: "sample_project_read",
        callCount: 19,
        errorCount: 1,
      });
    }
    if (params.has("startup") || params.has("background")) {
      const codex = sessionSource("codex", startup ? "scanning" : "partial");
      if (params.has("background")) codex.status = "scanning";
      sources.push(
        sessionSource("claude", "ready"),
        codex,
        sessionSource("opencode", startup ? "pending" : "ready"),
        { ...sessionSource("disabled", "pending"), enabled: false },
        {
          ...sessionSource("stopped", "pending"),
          runtimeActive: params.has("startup") ? undefined : false,
        },
      );
      issues.callCount = 5;
      issues.returnedCount = 4;
      facets[0] = { ...tools[0], callCount: 4 };
      if (!startup && !query.agent) {
        const apps = {
          ...issues,
          id: "f".repeat(64),
          name: "codex_apps",
          agentIds: ["codex-desktop", "codex-unknown"],
          callCount: 18532,
          returnedCount: 18531,
        };
        groups.push(apps);
        facets.push(
          {
            ...tools[0],
            id: "1".repeat(64),
            groupId: apps.id,
            label: "github.fetch_workflow_run_jobs",
          },
          {
            ...tools[1],
            id: "2".repeat(64),
            groupId: apps.id,
            label: "list_repositories",
          },
        );
      }
    }
    const failed = query.outcome === "error" || query.tool === archived;
    const call = {
      ...mcpCalls[0].call,
      toolName: failed ? "archive_issue" : "get_issue",
      timestamp: observedAt,
      status: failed ? "error" : "returned",
    };
    const calls: typeof mcpCalls =
      query.service === used ? [{ ...mcpCalls[0], call, groupId: used }] : [];
    if (query.service === unverified) {
      calls.push({
        ...mcpCalls[0],
        groupId: unverified,
        call: {
          ...call,
          kind: "tool",
          name: "sample_project_read",
          server: null,
          toolName: null,
          agentId: "opencode",
          toolSource: {
            status: "unknown",
            toolName: null,
            toolNameQuality: "unknown",
            configuredEnabled: null,
            transport: null,
            sources: [],
            reason:
              "原项目目录已不存在。会话未记录服务名，现有配置也无法匹配，无法确认是否为 MCP 工具。",
          },
        },
      });
    }
    return {
      services,
      groups,
      usageSummary: issues,
      facets: {
        models: [],
        projects: [],
        tools: facets.filter(
          (t) => !query.service || query.service === t.groupId,
        ),
      },
      calls,
      totalCalls:
        query.service === configured
          ? 0
          : query.service === unverified
            ? 19
            : failed
              ? 1
              : issues.callCount!,
      nextCursor: null,
      selectedGroupId: query.service ?? null,
      selectedServiceId: null,
      sources,
      asOf: observedAt,
      historyAsOf: observedAt,
      coverage: "partial",
      warnings: [],
      appliedFilter: query,
    };
  };
}
