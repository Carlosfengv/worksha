import { observationApi } from "@/features/observation/api";
import { appApi } from "@/app/api";
import { bundledDshAgent } from "@/features/agents/bundled-source";
import { domainApi } from "@/features/domain/api";
import { sessionsApi } from "@/features/sessions/api";
import { agentsApi, localConnectionsApi } from "@/features/agents/api";
import { modelServicesApi } from "@/features/model-services/api";
import {
  defaultCapabilities,
  defaultRoutingPolicy,
  type ModelService,
} from "@/features/model-services/types";
import { DesktopError } from "@/shared/lib/desktop-command";
import {
  activityOverview,
  activityQuery,
  activitySessions,
  activityConversation,
} from "../../activity-fixture";
import { requestRecord, requestDashboard } from "../../request-fixture";
import { memoryFixture, contextFixture } from "../../memory-context-fixture";
import { visualizationAnalysis } from "../../visualization-fixture";
import type { TableFixtureContext } from "./context";
import { fixtureProvider } from "./data";
declare global {
  interface Window {
    dshActivity?: "running" | "idle" | "expired" | "revoked";
    removeReportedSource?: boolean;
    codexTelemetryMode?: "disabled" | "custom" | "waiting";
    codexManagedCalls?: { enabled: boolean; expectedRevision: number }[];
  }
}

export function installTableActivity({
  sourceState,
  params,
}: TableFixtureContext) {
  if (params.has("configuredTopology"))
    installConfiguredTopology(params.get("configuredTopology") === "unknown");
  const reportedAgent =
    params.get("reportedSource") === "other"
      ? {
          ...bundledDshAgent,
          id: "test.full-history:desktop",
          pluginId: "test.full-history",
          sourceId: "test.full-history:desktop",
          name: "历史记录来源",
        }
      : bundledDshAgent;
  observationApi.requestDetail = async (id) => ({
    request:
      activityOverview(activityQuery)
        .gatewayActivities.map((a) => requestRecord(a.request))
        .find((r) => r.id === id) ?? null,
    asOf: new Date().toISOString(),
    sourceError: null,
  });
  observationApi.requestDashboard = async (query) => {
    const dashboard = requestDashboard(
      query,
      activityOverview(activityQuery).gatewayActivities.map((a) =>
        requestRecord(a.request),
      ),
    );
    if (!query.clientProfiles || !params.has("profileUsage")) return dashboard;
    if (query.agent !== "codex" || query.source !== "unified") {
      throw Error("The profile must read one unified family snapshot");
    }
    const separate = params.get("profileUsage") === "separate";
    const desktop = {
      ...dashboard.summary,
      requests: 1,
      attempts: 1,
      usage: { ...dashboard.summary.usage, totalTokens: 12 },
    };
    dashboard.summary = {
      ...desktop,
      requests: separate ? 2 : 1,
      usage: { ...desktop.usage, totalTokens: separate ? 32 : 12 },
    };
    dashboard.clientProfiles = [
      {
        id: "codex-desktop",
        summary: desktop,
        meanTtftMs: 150,
        nativeResponses: 0,
        models: [
          {
            id: "fixture-gateway-model",
            label: "fixture-gateway-model",
            value: 12,
          },
        ],
      },
    ];
    if (separate)
      dashboard.clientProfiles.push({
        id: "codex-unknown",
        meanTtftMs: null,
        nativeResponses: 1,
        summary: {
          ...desktop,
          attempts: 0,
          usage: { ...desktop.usage, totalTokens: 20 },
        },
        models: [
          {
            id: "fixture-shared-model",
            label: "fixture-shared-model",
            value: 20,
          },
        ],
      });
    dashboard.sourceReport = {
      gateway: desktop,
      native: dashboard.summary,
      linked: desktop,
      matchedNative: separate ? 0 : 1,
      unlinkedNative: separate ? 1 : 0,
      ambiguousNative: 0,
      usageConflicts: 0,
      nativeMissingTime: 0,
      sourceAsOf: dashboard.asOf,
      scope: "fixture",
      collectors: [
        {
          agentId: "codex",
          enabled: true,
          status: "ready",
          asOf: dashboard.asOf,
          error: null,
          skippedFiles: 0,
        },
      ],
    };
    return dashboard;
  };
  agentsApi.memory = memoryFixture;
  let codexTelemetryRevision = 0;
  let codexTelemetryEnabled = false;
  window.codexManagedCalls = [];
  agentsApi.nativeTelemetry = async (agentId) => {
    if (agentId !== "codex") {
      return {
        revision: 0,
        enabled: false,
        state: "disabled",
        lastReceivedMs: null,
      };
    }
    const mode = window.codexTelemetryMode;
    const enabled = mode === "waiting" ? true : codexTelemetryEnabled;
    const configState =
      mode === "custom" ? "custom" : enabled ? "installed" : "disabled";
    return {
      revision: codexTelemetryRevision,
      enabled,
      state: enabled ? "waiting" : "disabled",
      lastReceivedMs: null,
      config: {
        configPath: "/Users/fixture/.codex/config.toml",
        revision: "codex-rev-1",
        state: configState,
        hasExistingOtel: configState !== "disabled",
      },
    };
  };
  agentsApi.setCodexManagedTelemetry = async (enabled, expectedRevision) => {
    window.codexManagedCalls?.push({ enabled, expectedRevision });
    codexTelemetryEnabled = enabled;
    codexTelemetryRevision += 1;
    return {
      revision: codexTelemetryRevision,
      enabled,
      state: enabled ? "waiting" : "disabled",
      lastReceivedMs: null,
      configUpdated: enabled,
      configRemoved: !enabled,
      needsRestart: true,
      config: {
        configPath: "/Users/fixture/.codex/config.toml",
        revision: "codex-rev-2",
        state: enabled ? "installed" : "disabled",
        hasExistingOtel: enabled,
      },
    };
  };
  observationApi.overview = async (query) => {
    window.overviewReads.push(query);
    const data = activityOverview(query);
    if (params.has("providerTrend")) {
      data.analysis.knownTokens = query.provider === "fixture-a" ? 10 : 100;
      data.analysis.providerOptions = [
        { id: "fixture-a", label: "供应商 A" },
        { id: "fixture-b", label: "供应商 B" },
      ];
      data.analysis.providers = [
        {
          id: "fixture-a",
          label: "供应商 A",
          value: 10,
          missing: 0,
          samples: 1,
        },
      ];
    }
    if (params.has("dshActivity")) {
      if (query.agent === reportedAgent.id) throw Error("调用分析筛选无效");
      data.nativeActivities = [];
      data.gatewayActivities = [];
      data.sessionContexts = [];
    }
    if (sourceState === "disabled") {
      data.nativeActivities = [];
      data.sessionContexts = [];
    }
    if (new URLSearchParams(location.search).has("visuals"))
      data.analysis = visualizationAnalysis(query);
    if (window.overviewHeldAgent && window.overviewHeldAgent === query.agent) {
      await new Promise<void>((resolve) => {
        window.overviewRelease = () => resolve();
      });
      window.overviewHeldDone = true;
    }
    if (window.overviewDelay)
      await new Promise((resolve) => setTimeout(resolve, window.overviewDelay));
    return data;
  };
  if (params.get("dshActivity") === "connected") {
    const messageStartedAt = new Date(Date.now() - 10000).toISOString();
    const snapshot = appApi.snapshot;
    appApi.snapshot = async () => {
      const data = await snapshot();
      return {
        ...data,
        sessionSources: [],
        agents: window.removeReportedSource
          ? data.agents
          : [
              ...data.agents,
              { ...reportedAgent, found: true, connected: true },
            ],
      };
    };
    domainApi.activity = async (query) => {
      const sourceId = reportedAgent.sourceId!;
      window.scopeQueries.push({ feature: "dsh-activity", query });
      if (
        query.scope.kind !== "external" ||
        query.scope.sourceIds.join() !== sourceId ||
        query.includeGateway ||
        !query.includeHistorical
      )
        throw Error("Unexpected source activity scope");
      const now = new Date().toISOString();
      const state = window.dshActivity ?? "running";
      return {
        asOf: now,
        appliedQuery: query,
        limited: false,
        overlapUnknown: true,
        sourceSummaries: [],
        sourceStates: [
          {
            kind: "source-event",
            state: {
              sourceId,
              authorization: state === "revoked" ? "revoked" : "authorized",
              coverage: state === "revoked" ? "unavailable" : "partial",
              freshness: state === "expired" ? "stale" : "current",
              problem: state === "expired" ? "source_stalled" : null,
            },
          },
        ],
        items:
          state === "revoked"
            ? []
            : [
                {
                  id: "dsh-activity",
                  kind: "source-event",
                  providerKey: "dsh-fixture",
                  sourceRevision: "1",
                  sourceId,
                  sessionId: "dsh-fixture-session",
                  productIds: [reportedAgent.id],
                  title: `${reportedAgent.name}任务`,
                  phase: state === "idle" ? "idle" : "running",
                  occurredAt: now,
                  messageStartedAt,
                  historicalDurationMs: state === "idle" ? "12000" : null,
                  observedAt: now,
                  state:
                    state === "running"
                      ? "current"
                      : state === "idle"
                        ? "historical"
                        : "expired",
                  toolNames: [],
                  unknownClient: false,
                  measurements: null,
                  ...(params.has("dshMetrics")
                    ? {
                        model: "deepseek-flash",
                        reportedMeasurements: {
                          firstTokenMs: 850,
                          runningTokensPerSecond:
                            state === "running" ? 24 : null,
                          completedTokensPerSecond:
                            state === "idle" ? 30 : null,
                          outputTokens: state === "idle" ? "120" : null,
                        },
                      }
                    : {}),
                },
              ],
      };
    };
  }
  observationApi.requests = async (_agent, _offset, id) => {
    const items = activityOverview(activityQuery)
      .gatewayActivities.map((a) => a.request)
      .filter((r) => !id || r.id === id);
    return {
      items,
      total: items.length,
      nextOffset: null,
      asOf: new Date().toISOString(),
    };
  };
  sessionsApi.sessions = async () => {
    const items = activitySessions();
    return {
      items,
      total: items.length,
      nextCursor: null,
      summary: null,
      asOf: new Date().toISOString(),
      coverage: "native_history",
      missingCounts: 0,
    };
  };
  sessionsApi.refreshSessions = async () => {
    window.conversationRefreshes++;
  };
  sessionsApi.conversation = async (id) => {
    window.conversationReads.push(id);
    const params = new URLSearchParams(location.search);
    const failures = Number(params.get("conversationFailures") ?? 0);
    if (
      id === (params.get("lateConversation") ?? "claude:b") &&
      window.conversationReads.filter((value) => value === id).length <=
        failures
    )
      throw new DesktopError({
        code: params.get("conversationFailureCode") ?? "not_found",
        message: "会话尚未就绪",
      });
    return {
      ...activityConversation(id),
      context: {
        ...contextFixture(),
        ...(!window.contextMissing
          ? activityOverview(activityQuery).sessionContexts?.find(
              (s) => s.sessionId === id,
            )?.context
          : {}),
      },
    };
  };
}

function installConfiguredTopology(unknown: boolean) {
  Object.defineProperty(globalThis, "isTauri", {
    value: true,
    configurable: true,
  });
  const endpoint = "http://127.0.0.1:10080/gateway/configured";
  const bindingId = "fixture-claude-binding";
  const snapshot = appApi.snapshot;
  appApi.snapshot = async () => {
    const data = await snapshot();
    if (!data.agentConnections) return data;
    return {
      ...data,
      agents: data.agents.map((agent) =>
        agent.id === "claude-code-cli" ? { ...agent, found: true } : agent,
      ),
      agentConnections: {
        ...data.agentConnections,
        items: data.agentConnections.items.map((connection) =>
          connection.agentId === "claude"
            ? { ...connection, endpoint }
            : connection,
        ),
      },
    };
  };
  const service: ModelService = {
    id: "00000000-0000-4000-8000-0000000000a1",
    versionId: "version-2",
    revision: 2,
    name: "日常模型服务",
    defaultModelId: "primary",
    publishedAt: "2026-11-28T00:00:00Z",
    models: [
      {
        id: "primary",
        name: "默认模型",
        provider: { ...fixtureProvider(0), name: "默认上游" },
        capabilities: defaultCapabilities(),
      },
      {
        id: "backup",
        name: "备用模型",
        provider: { ...fixtureProvider(1), name: "备用上游" },
        capabilities: defaultCapabilities(),
      },
    ],
    routingPolicy: {
      ...defaultRoutingPolicy(),
      enabled: true,
      rules: [
        { id: "tool-rule", name: "工具请求", modelId: "backup", tools: true },
      ],
    },
  };
  modelServicesApi.catalog = async () => ({
    services: [service],
    attachments: [
      {
        bindingId,
        serviceId: service.id,
        installed: {
          ...service,
          versionId: "version-1",
          revision: 1,
          routingPolicy: defaultRoutingPolicy(),
        },
        agentId: "claude",
        localEndpoint: endpoint,
        attached: true,
        referenced: true,
        configurationUnknown: unknown,
        directorySyncRequired: false,
      },
    ],
    routingHealth: [
      {
        serviceId: service.id,
        modelId: "primary",
        status: { state: "ready", untilMs: null },
      },
      {
        serviceId: service.id,
        modelId: "backup",
        status: { state: "cooling", untilMs: Date.now() + 60000 },
      },
    ],
  });
  const limit = { tokens: 10000, usdMicros: null };
  localConnectionsApi.budget = async (id) => {
    if (id !== bindingId) throw Error("测试读取的绑定不匹配");
    return {
      storeId: "fixture-store",
      policy: {
        revision: 1,
        timezone: "UTC",
        fallbackServiceId: null,
        warnPercent: 80,
        windows: [
          {
            kind: "daily",
            primary: limit,
            fallback: { tokens: null, usdMicros: null },
          },
        ],
      },
      attempts: [],
      windows: [
        {
          kind: "daily",
          key: "2026-11-29",
          tier: "primary",
          limit,
          ledger: {
            tokens: { committed: 1200, reserved: 50, uncertain: 25 },
            usdMicros: { committed: 0, reserved: 0, uncertain: 0 },
          },
          warned: false,
        },
      ],
    };
  };
}
