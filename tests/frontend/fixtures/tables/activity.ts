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
    timelineStep?: "complete" | "expire";
    holdDailyCost?: boolean;
    overviewFailure?: "busy" | "unauthorized" | "unavailable";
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
  if (params.has("holdDirectory")) {
    const load = appApi.snapshot;
    const gate = new Promise<void>((resolve) => {
      window.overviewRelease = () => resolve();
    });
    appApi.snapshot = async () => {
      await gate;
      return load();
    };
  }
  observationApi.overview = async (query) => {
    window.overviewReads.push(query);
    if (window.overviewFailure)
      throw new DesktopError({
        code: window.overviewFailure,
        message: "测试查询失败",
      });
    const data = activityOverview(query);
    if (params.has("dailyCost")) {
      const mode = params.get("dailyCost");
      const day = 86_400_000;
      const start =
        Math.floor((Date.now() + 28_800_000) / day) * day - 28_800_000;
      const unknown = mode === "unknown" ? 76 : mode === "mixed" ? 3 : 0;
      data.todayGatewayCost = {
        windowStart: new Date(
          start - (window.holdDailyCost ? day : 0),
        ).toISOString(),
        actualUsd: mode === "mixed" ? 0.1 : mode === "zero" ? 0 : null,
        estimatedUsd:
          mode === "mixed" ? 0.023456789 : mode === "tiny" ? 0.000000004 : null,
        unknownAttempts: unknown,
        unknownReasons: unknown ? { price_outside_period: unknown } : {},
        subscriptionAttempts: mode === "subscription" ? 4 : 0,
      };
      data.analysis.nativeSourceError = "原生来源暂不可用";
    }
    if (params.has("timeline") && window.activityCase === "parallel") {
      const now = Date.parse(data.asOf);
      const [live, old] = data.gatewayActivities;
      live.request.startedAt = new Date(now - 48_000).toISOString();
      live.phases = [
        { offsetMs: 0, phase: "waiting_first" },
        { offsetMs: 12_000, phase: "public_reasoning" },
        { offsetMs: 22_000, phase: "tool_arguments" },
        { offsetMs: 31_000, phase: "streaming" },
      ];
      old.request.startedAt = new Date(now - 150_000).toISOString();
      old.request.endedAt = new Date(now - 138_000).toISOString();
      old.request.status = "success";
      old.request.model = "archived-model";
      data.gatewayActivities = [live, old];
      const row = data.nativeActivities.find(
        (a) => a.sessionId === "opencode:a",
      )!;
      row.phase = "tool_requested";
      row.spans = [
        {
          startMs: now - 42_000,
          endMs: now - 33_000,
          phase: "tool_running",
          tool: "Read",
          returned: true,
        },
        {
          startMs: now - 25_000,
          endMs: null,
          phase: "tool_running",
          tool: "Grep",
          returned: false,
        },
        {
          startMs: now - 19_000,
          endMs: null,
          phase: "tool_requested",
          tool: "Read",
          returned: false,
        },
        {
          startMs: now - 12_000,
          endMs: null,
          phase: "waiting_approval",
          tool: "Bash",
          returned: false,
        },
      ];
      const linked = data.nativeActivities.find(
        (a) => a.sessionId === live.request.sessionId,
      )!;
      data.nativeActivities = [row, linked];
    }
    if (params.has("sessionLanes")) {
      const now = Date.parse(data.asOf);
      const [a, b] = data.nativeActivities.filter(
        (row) => row.agentProductId === "codex-desktop",
      );
      a.userInput = { text: "当前消息与会话名不同", at: a.eventAt };
      data.gatewayActivities = [];
      data.nativeActivities = [a, b];
      if (window.timelineStep) {
        a.phase = "reply_recorded";
        a.spans = [
          {
            startMs: now - 15_000,
            endMs: now - 5_000,
            phase: "processing",
            tool: null,
            returned: false,
          },
        ];
        const added = {
          ...b,
          id: "codex:0",
          sessionId: "codex:0",
          title: "刚加入的会话标题很长也应保持紧凑布局",
        };
        data.nativeActivities =
          window.timelineStep === "complete" ? [added, b, a] : [added, b];
      }
    }
    if (params.has("callCounts")) {
      const [sessions, models, mcp]: [number | null, number, number | null] =
        query.source === "gateway"
          ? [null, 7, null]
          : query.range === 6
            ? [1, 0, 3]
            : query.range === 720
              ? [10_103_456, 12_345_678, 11_111_111]
              : [32, 3874, 126];
      data.analysis.sessionCount = sessions;
      data.analysis.samples = models;
      data.analysis.mcpCalls = mcp;
      if (
        query.metric === "calls" &&
        query.range === 24 &&
        query.source !== "gateway"
      ) {
        const start = Date.parse(data.analysis.windowStart);
        const hour = (i: number) =>
          new Date(start + i * 3_600_000).toISOString();
        data.analysis.buckets = [
          24, 12, 6, 0, 0, 10, 30, 138, 310, 420, 362, 248, 128, 205, 426, 354,
          289, 317, 140, 109, 80, 68, 120, 78,
        ].map((value, i) => ({
          start: hour(i),
          end: hour(i + 1),
          value,
          missing: 0,
          groups: [],
        }));
      }
    }
    if (params.has("providerTrend")) {
      const [total, input, output, cached] =
        query.provider === "fixture-a"
          ? [10, 8, 2, 0]
          : query.provider === "fixture-b"
            ? [90, 80, 10, null]
            : [100, 88, 12, 0];
      data.analysis.knownTokens = total;
      data.analysis.samples = query.provider ? 1 : 2;
      data.analysis.modelTokens = [
        ...(query.provider !== "fixture-a"
          ? [{ id: "large-model", tokens: 90 }]
          : []),
        ...(query.provider !== "fixture-b"
          ? [{ id: "small-model", tokens: 10 }]
          : []),
      ];
      data.analysis.knownInputTokens = input;
      data.analysis.knownOutputTokens = output;
      data.analysis.knownCachedInputTokens = cached;
      data.analysis.cacheRatio = cached == null ? null : 0;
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
    if (params.has("largeTokens")) {
      data.analysis.samples = 231;
      data.analysis.modelTokens = [
        { id: "deepseek-flash", tokens: 1_000_000_000 },
        {
          id: "provider/a-very-long-model-identifier-that-must-truncate",
          tokens: 300_000_000,
        },
        { id: "deepseek-v4-pro", tokens: 150_000_000 },
        { id: "model-4", tokens: 49_900_000 },
        { id: "model-5", tokens: 100_000 },
      ];
      data.analysis.knownTokens = 1_500_000_000;
      data.analysis.knownInputTokens = 1_460_000_000;
      data.analysis.knownCachedInputTokens = 98_765_432;
      data.analysis.cacheRatio = 98_765_432 / 1_460_000_000;
      data.analysis.knownOutputTokens = 40_000_000;
    }
    if (params.has("shareCase")) {
      const mode = params.get("shareCase");
      data.analysis.samples = mode === "empty" ? 0 : 2;
      data.analysis.knownTokens =
        mode === "missing" ? null : mode === "tiny" ? 100_000 : 0;
      data.analysis.modelTokens =
        mode === "tiny"
          ? [
              { id: "large", tokens: 99_999 },
              { id: "small", tokens: 1 },
            ]
          : [];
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
    if (params.has("emptyFirst") && window.overviewReads.length === 1) {
      data.analysis.samples = 0;
      data.analysis.mcpCalls = 0;
    }
    if (params.has("lateHeartbeat")) {
      data.asOf = new Date(Date.now() - 12_000).toISOString();
      data.analysis.asOf = data.asOf;
    }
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
