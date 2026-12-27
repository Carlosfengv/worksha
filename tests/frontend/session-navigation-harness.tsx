import { useEffect, useState } from "react";
import { createRoot } from "react-dom/client";
import { mockIPC } from "@tauri-apps/api/mocks";
import { IconProvider } from "@/lib/icon-context";
import { AgentDirectoryProvider } from "@/shared/hooks/use-agent-directory";
import { SessionsPage } from "@/features/sessions/page";
import { sessionProjects } from "./session-project-fixture";
import { AgentDetail } from "@/features/agents/components/agent-detail";
import { createUiRegistry } from "@/app/plugin-registry";
import type { Snapshot } from "@/app/types";
import type {
  Conversation,
  NativePage,
  NativeSession,
  SessionProjectQuery,
  SessionQuery,
} from "@/features/sessions/types";
import { notifyBackendRecovery } from "@/shared/lib/backend-recovery";
import {
  activityOverview,
  activityQuery,
  activitySessions,
} from "./activity-fixture";
import { requestDashboard, requestRecord } from "./request-fixture";
import type { RequestQuery } from "@/features/observation/request-types";
import "@/styles/globals.css";
import "@/styles/app.css";

declare global {
  interface Window {
    sessionNav: {
      queries: SessionQuery[];
      conversations: string[];
      anchors: (string | null)[];
      hold: boolean;
      releases: (() => void)[];
      error: string | null;
      version: number;
      empty: boolean;
      partial: boolean;
      connected: boolean;
      recover: () => void;
    };
  }
}
Object.defineProperty(globalThis, "isTauri", {
  value: true,
  configurable: true,
});
window.sessionNav = {
  queries: [],
  conversations: [],
  anchors: [],
  hold: false,
  releases: [],
  error: null,
  version: 0,
  empty: false,
  partial: false,
  connected: true,
  recover: () => {
    window.sessionNav.version++;
    notifyBackendRecovery();
  },
};
const fixture = window.sessionNav;
const params = new URLSearchParams(location.search);
const registry = createUiRegistry([
  {
    id: "fixture",
    version: 1,
    pages: (["sessions", "plugins", "settings"] as const).map((id) => ({
      id,
      label: id,
      icon: "message-circle",
      render: () => null,
    })),
  },
]);
const observedId = "codex:00000000-0000-4000-8000-000000000001";
function session(index: number): NativeSession {
  return {
    ...activitySessions()[0],
    id: `claude:session-${index}`,
    nativeId: `session-${index}`,
    agentId: "claude",
    agentProductId: "claude-code-cli",
    agentProducts: ["claude-code-cli"],
    title: `Session ${index}${fixture.version ? ` revision-${fixture.version}` : ""}`,
    projectPath: `/fixture/project-${index % 3}`,
    projectName: `Project ${index % 3}`,
    projectId: null,
    projectHidden: index % 17 === 16,
    modelErrorCount: 0,
    latestFailureId: null,
  };
}
function page(query: SessionQuery): NativePage<NativeSession> {
  if (params.has("externalSources") && query.includeGateway)
    return {
      items: [
        session(0),
        {
          ...session(1),
          id: "net.worksha.antigravity.source:conv-1",
          nativeId: "conv-1",
          agentId: "net.worksha.antigravity.source",
          agentProductId: "net.worksha.antigravity.source:app",
          agentProducts: ["net.worksha.antigravity.source:app"],
          title: "Antigravity 测试对话",
          primaryModel: "gemini-4-neon-high",
          modelCalls: 2,
          mcpCalls: 1,
          toolCalls: 0,
          messageCount: 0,
          externalSourceId: "net.worksha.antigravity.source:antigravity",
        },
        {
          ...session(2),
          id: "dev.grok-build.cli:grok-1",
          nativeId: "grok-1",
          agentId: "dev.grok-build.cli",
          agentProductId: "dev.grok-build.cli:cli",
          agentProducts: ["dev.grok-build.cli:cli"],
          title: "Grok CLI 测试对话",
          primaryModel: "grok-4",
          modelCalls: 1,
          mcpCalls: 0,
          toolCalls: 0,
          messageCount: 0,
          externalSourceId: "dev.grok-build.cli:source",
        },
      ],
      total: 3,
      nextCursor: null,
      summary: null,
      asOf: "2026-10-28T01:00:00Z",
      coverage: "native_history",
      missingCounts: 0,
    };
  if (params.has("gateway") && query.includeGateway)
    return {
      items: [
        session(0),
        {
          ...session(1),
          id: observedId,
          agentId: "codex",
          agentProductId: "codex-desktop",
          agentProducts: ["codex-desktop"],
          title: "Codex 测试会话",
          status: "observed",
          projectPath: null,
          projectName: null,
          modelCalls: 1,
        },
      ],
      total: 2,
      nextCursor: null,
      summary: null,
      asOf: "2026-10-28T01:00:00Z",
      coverage: "native_history",
      missingCounts: 0,
    };
  const offset = query.cursor ? Number(query.cursor.split(":")[1]) : 0;
  if (query.cursor && !query.cursor.startsWith(`revision-${fixture.version}:`))
    throw { code: "stale_snapshot", message: "synthetic stale cursor" };
  const total =
    query.query === "none" || fixture.empty || !fixture.connected
      ? 0
      : Number(params.get("total") ?? 10000);
  const start = query.query ? 5000 : 0;
  return {
    items: Array.from({ length: Math.min(40, total - offset) }, (_, n) =>
      session(start + offset + n),
    ),
    total,
    nextCursor:
      offset + 40 < total ? `revision-${fixture.version}:${offset + 40}` : null,
    summary: null,
    asOf: "2026-10-28T01:00:00Z",
    coverage: !fixture.connected
      ? "not_connected"
      : fixture.partial
        ? "partial"
        : "native_history",
    missingCounts: 0,
  };
}
function conversation(id: string, cursor: unknown): Conversation {
  const index = Number(id.split("session-")[1]);
  const data: Conversation = {
    session: session(index),
    total: 4,
    nextCursor: null,
    asOf: "2026-10-28T01:00:00Z",
    coverage: "native_history",
    warnings: [],
    items: Array.from({ length: 4 }, (_, n) => ({
      id: `${id}:event-${n}`,
      nativeId: `event-${n}`,
      turnId: "fixture",
      kind: params.has("trace") && n === 2 ? "model" : "message",
      role: "user",
      name: params.has("trace") && n === 2 ? "关联模型响应" : "message",
      timestamp: null,
      endTime: null,
      status: "recorded",
      text: "synthetic conversation ".repeat(150),
      input: null,
      output: null,
      model: null,
      modelResponseId: null,
      provider: null,
      usage: null,
      rawUsage: null,
      callId: null,
      server: null,
      toolSource: null,
      durationMs: null,
      truncated: false,
      sourceLine: n,
      failure: null,
      agentProductId: null,
    })),
  };
  if (!params.has("readerPages")) return data;
  const start = cursor === "reader-page-2" ? 32 : 0;
  return {
    ...data,
    total: 40,
    nextCursor: start === 0 ? "reader-page-2" : null,
    items: Array.from({ length: start === 0 ? 32 : 8 }, (_, offset) => {
      const n = start + offset;
      return {
        ...data.items[0],
        id: `${id}:event-${n}`,
        nativeId: `event-${n}`,
        kind: n === 0 ? "message" : n === 1 ? "model" : "tool",
        role: n === 0 ? "user" : n === 1 ? "assistant" : null,
        name: n === 0 ? "用户" : n === 1 ? "Claude 回复" : `Call ${n}`,
        status: n < 2 ? "recorded" : "returned",
        text:
          n === 0
            ? "Fixture prompt"
            : n === 1
              ? "Fixture assistant reply"
              : null,
        model: n === 1 ? "fixture-model" : null,
        input: n < 2 ? null : `input ${n}`,
        output: n < 2 ? null : `result ${n}`,
        sourceLine: n,
      };
    }),
  };
}
let prepared: Record<string, unknown> = {};
const sends: string[] = [];
mockIPC(async (name, args) => {
  const input = (args ?? {}) as Record<string, unknown>;
  if (name === "prepare_agent_conversation" && params.has("dialogue")) {
    if ("directory" in input || "command" in input)
      throw Error("unsafe arguments");
    prepared = {
      agent: input.agent,
      project: "/fixture/demo",
      gateway: !!input.choice,
      model: input.choice ? "deepseek-flash" : "local-demo",
      destination: input.choice ? "https://api.deepseek.com" : "offline",
      version: "2.4.5",
      sessionId: input.handoff
        ? "opencode:ses_handoff"
        : (input.sessionId ?? "opencode:ses_demo"),
      revision: 0,
      permit: "fixture",
      phase: "ready",
      operationId: "",
      error: null,
      answer: "",
    };
    return prepared;
  }
  if (name === "operate_agent_conversation" && params.has("dialogue")) {
    const action = input.action as {
      kind: string;
      operationId: string;
      permit: string;
      revision: number;
      text: string;
    };
    if (action.kind === "models") {
      if (!params.has("gateway")) return [];
      if ((input.action as { agent: string }).agent === "claude")
        throw Error("Claude Code 仅支持通过网关使用 Claude 模型。");
      return [
        {
          key: "local",
          model: "fixture-local",
          destination: "http://127.0.0.1:1001",
          selected: false,
        },
        {
          key: "cloud",
          model: "deepseek-flash",
          destination: "https://api.deepseek.com",
          selected: false,
        },
      ];
    }
    if (action.permit !== "fixture") throw Error("invalid permit");
    if (action.kind === "close") return null;
    if (action.kind === "send") {
      if (
        prepared.revision !== action.revision ||
        sends.includes(action.operationId)
      )
        throw Error("duplicate send");
      sends.push(action.operationId);
      prepared = {
        ...prepared,
        operationId: action.operationId,
        phase: "running",
        answer: "",
      };
      if (params.has("lost")) throw Error("回执丢失");
      return prepared;
    }
    if (action.operationId !== prepared.operationId)
      throw Error("unmatched message");
    const stopped = action.kind === "stop";
    prepared = {
      ...prepared,
      phase: stopped ? "stopped" : "completed",
      revision: sends.length,
      error: stopped ? "已停止本轮对话" : null,
      answer: stopped ? "" : `${prepared.sessionId} 第 ${sends.length} 轮`,
    };
    return prepared;
  }
  if (name === "query_session_projects")
    return sessionProjects(input.query as SessionProjectQuery);
  if (name === "query_sessions") {
    const query = input.query as SessionQuery;
    fixture.queries.push(query);
    const result = page(query);
    if (fixture.hold)
      await new Promise<void>((resolve) => fixture.releases.push(resolve));
    if (fixture.error)
      throw { code: fixture.error, message: "synthetic list unavailable" };
    return result;
  }
  if (name === "get_conversation") {
    const id = String(input.sessionId);
    fixture.conversations.push(id);
    fixture.anchors.push(
      typeof input.anchor === "string" ? input.anchor : null,
    );
    return conversation(id, input.cursor);
  }
  if (name === "query_request_dashboard" && params.has("gateway")) {
    const query = input.query as RequestQuery;
    const row = activityOverview(activityQuery).gatewayActivities[0].request;
    return requestDashboard(
      query,
      query.session === observedId
        ? [
            requestRecord({
              ...row,
              sessionId: observedId,
              model: "fixture-gateway-model",
            }),
          ]
        : [],
    );
  }
  if (name === "refresh_sessions") return;
  if (name === "list_plugins")
    return {
      items: [],
      developmentMode: false,
      apiVersion: "1.0.0",
      runtime: "fixture",
    };
  throw Error(`unexpected fixture command: ${name}`);
});
const snapshot: Snapshot = {
  version: "fixture",
  databasePath: "/fixture/data",
  gatewayStatus: "ready",
  agents: params.has("externalSources")
    ? [
        {
          id: "net.worksha.antigravity.source:app",
          family: "net.worksha.antigravity.source",
          name: "Antigravity App",
          configId: "",
          found: true,
          location: null,
          connected: true,
          readonly: true,
          pluginId: "net.worksha.antigravity.source",
          sourceId: "net.worksha.antigravity.source:antigravity",
        },
        {
          id: "dev.grok-build.cli:cli",
          family: "dev.grok-build.cli",
          name: "Grok CLI",
          configId: "",
          found: true,
          location: null,
          connected: true,
          readonly: true,
          pluginId: "dev.grok-build.cli",
          sourceId: "dev.grok-build.cli:source",
        },
      ]
    : [],
  providers: [],
  settings: { captureContent: false, retentionDays: 30 },
  settingsRevision: 0,
  observationBindings: [],
  sessionSources: [
    {
      agentId: "claude",
      enabled: true,
      locations: ["/fixture"],
      status: "ready",
      sessionCount: 10000,
      scannedFiles: 1,
      totalFiles: 1,
      skippedFiles: 0,
      lastScan: null,
      error: null,
      versions: [],
      capabilities: [],
    },
  ],
};
function Harness() {
  const [route, setRoute] = useState(location.hash);
  useEffect(() => {
    const change = () => setRoute(location.hash);
    window.addEventListener("hashchange", change);
    return () => window.removeEventListener("hashchange", change);
  }, []);
  const sessionRoute = registry.readRoute(route);
  return (
    <IconProvider>
      <AgentDirectoryProvider products={snapshot.agents}>
        <main className="flex h-screen flex-col">
          {params.has("agent") ? (
            <AgentDetail
              agent={{
                id: "claude-code-cli",
                family: "claude",
                name: "Fixture Agent",
                configId: "fixture",
                found: true,
                location: null,
                connected: false,
              }}
              source={snapshot.sessionSources[0]}
              data={snapshot}
              tab={
                new URLSearchParams(route.split("?")[1]).get("tab") ??
                "sessions"
              }
              refresh={async () => {}}
            />
          ) : (
            <SessionsPage
              conversationAvailable={params.has("dialogue")}
              data={snapshot}
              navigate={() => {}}
              selectedId={sessionRoute.objectId}
              initialAgent={sessionRoute.agent}
              initialView={sessionRoute.view}
              anchor={sessionRoute.anchor}
              returnTo={sessionRoute.returnTo}
            />
          )}
        </main>
      </AgentDirectoryProvider>
    </IconProvider>
  );
}
createRoot(document.getElementById("root")!).render(<Harness />);
