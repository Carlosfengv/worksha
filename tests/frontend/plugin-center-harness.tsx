import { createRoot } from "react-dom/client";
import { useEffect, useState } from "react";
import { IconProvider } from "@/lib/icon-context";
import type { Snapshot } from "@/app/types";
import { AgentsPage } from "@/features/agents/page";
import { bundledDshAgent } from "@/features/agents/bundled-source";
import { agentConnectionApi } from "@/features/agents/api";
import { domainApi } from "@/features/domain/api";
import { sessionsApi } from "@/features/sessions/api";
import type { SessionSource } from "@/features/sessions/types";
import { AgentDirectoryProvider } from "@/shared/hooks/use-agent-directory";
import { agentProducts, type AgentDiscovery } from "@/shared/types/agent";
import { systemFeatureCatalog } from "@/features/plugins/system-features";
import { PluginManager } from "@/features/plugins/manager";
import { createProjectsPlugin } from "@/features/projects/plugin";
import { createMemoryPlugin } from "@/features/task-memory/plugin";
import { providersApi } from "@/features/providers/api";
import type { ProviderOperation } from "@/features/providers/operation-receipt";
import {
  agentOnboardingApi,
  builtinPluginsApi,
  fullPluginsApi,
  pluginAuthoringApi,
  pluginsApi,
  pluginUploadsApi,
} from "@/features/plugins/api";
import {
  modelServicesApi,
  routingPolicyApi,
} from "@/features/model-services/api";
import {
  builtinBusinessPlugins,
  emptyBuiltinCatalog,
} from "./plugin-center-peers";
import { compositionSelection } from "@/features/plugins/builtin-plan";
import type { CompositionCatalog } from "../../contracts/plugins/builtin/types";
import raw from "../../sdk/plugins/examples/aurora-agent/package/manifest.json";
import rawSource from "../../sdk/plugins/examples/full-history/package/manifest.json";
import rawPolicy from "../../sdk/plugins/examples/pure-policy/package/manifest.json";
import dshSource from "../../sdk/plugins/examples/dsh-desktop/package/manifest.json";
import bundledPackages from "../../sdk/plugins/bundled-sources.json";
import type { Manifest, PluginStatus } from "@/features/plugins/types";
import type { Status as SourceStatus } from "../../contracts/plugins/sources/types";
import type {
  PackageStatus as PolicyStatus,
  Reply,
} from "../../contracts/plugins/routing/types";
import "@/styles/globals.css";
import { notifyBackendRecovery } from "@/shared/lib/backend-recovery";
const mode = new URLSearchParams(location.search).get("mode") ?? "plugin";
const agentParity = mode.startsWith("agent-parity");
const hermesParity = mode === "agent-parity-hermes";
const hermesSource: SessionSource = {
  agentId: "hermes",
  enabled: false,
  runtimeActive: true,
  locations: [
    "/fixture/.hermes/state.db",
    "/fixture/.hermes/profiles/*/state.db",
  ],
  status: "disabled",
  sessionCount: 0,
  scannedFiles: 0,
  totalFiles: 0,
  skippedFiles: 0,
  lastScan: null,
  error: null,
  versions: [],
  capabilities: [],
};
const optionalPlugin =
  mode === "memory"
    ? createMemoryPlugin(() => null)
    : createProjectsPlugin(() => null);
const storeId = emptyBuiltinCatalog.storeId;
const calls: string[] = [];
declare global {
  interface Window {
    centerCalls: string[];
    changeCenterBackend: () => void;
  }
}
window.centerCalls = calls;
window.changeCenterBackend = notifyBackendRecovery;
const manifest = raw as Manifest;
let plugin: PluginStatus = {
  manifest,
  digest: "a".repeat(64),
  signingKey: "b".repeat(64),
  enabled: false,
  runtimeStatus: "installed",
  activationEpoch: "1",
  grantRevision: "0",
  sourceAuthorized: false,
  connectionAuthorized: false,
  reportAuthorized: false,
  settings: {},
};
const sourceManifest =
  mode === "agent-peers" || mode === "bundled-dsh" || agentParity
    ? dshSource
    : rawSource;
const bundledSource =
  sourceManifest === dshSource
    ? bundledPackages["net.worksha.dsh-desktop"]
    : undefined;
let source: SourceStatus = {
  manifest: sourceManifest as Manifest,
  digest: bundledSource?.digest ?? "c".repeat(64),
  signingKey: bundledSource?.signingKey ?? "b".repeat(64),
  enabled: mode === "agent-parity-source",
  runtimeActive: mode === "agent-parity-source",
  publisherTrusted: true,
  activationEpoch: "0",
  grantRevision: "0",
  sourceAuthorized: false,
  unifiedAuthorized: false,
  persistMetadata: false,
  freshness: "unread",
};
let sourceInstalled =
  !hermesParity && mode !== "bundled-dsh" && mode !== "agent-parity";
let policy: PolicyStatus = {
  manifest: rawPolicy as Manifest,
  digest: "d".repeat(64),
  signingKey: "b".repeat(64),
  enabled: false,
  active: false,
  publisherTrusted: true,
  epoch: "0",
};
const builtinCatalog: CompositionCatalog = {
  ...structuredClone(emptyBuiltinCatalog),
  impact: {
    activeTasks: mode === "active-task",
    modelServices: ["开发服务", "团队服务"],
  },
  host: {
    ...emptyBuiltinCatalog.host,
    plugins: [
      ...builtinBusinessPlugins({
        id: optionalPlugin.id,
        name: optionalPlugin.pages[0].label,
      }),
      {
        id: "io.localagent.builtin.source.hermes",
        displayName: "Hermes Agent",
        version: "1.0.0",
        executionKind: "builtin",
        optIn: false,
        desiredEnabled: false,
        runtimeActive: false,
        activationEpoch: "0",
        capabilities: [
          {
            address: { name: "session.source", version: 1, instance: "hermes" },
            metadata: { kind: "query", resourceScope: "application" },
          },
        ],
        requires: [],
        optionalRequires: [],
        resources: [],
      },
      ...(mode === "agent-peers"
        ? [
            ...["claude", "codex", "opencode"].map((instance) => ({
              id: "io.localagent.builtin.source." + instance,
              displayName: instance,
              name: "session.source",
              instance,
            })),
            ...["CLI", "Desktop"].map((client) => ({
              id: "opencode-" + client.toLowerCase(),
              displayName: "OpenCode " + client,
              name: "agent.client-profile",
              instance: "opencode-" + client.toLowerCase(),
            })),
          ].map(({ id, displayName, name, instance }) => ({
            id,
            displayName,
            version: "1.0.0",
            executionKind: "builtin" as const,
            desiredEnabled: true,
            runtimeActive: true,
            activationEpoch: "1",
            capabilities: [
              {
                address: { name, version: 1, instance },
                metadata: {
                  kind: "query" as const,
                  resourceScope: "application" as const,
                },
              },
            ],
            requires: [],
            optionalRequires: [],
            resources: [],
          }))
        : []),
    ],
  },
};
if (mode === "recovery") {
  builtinCatalog.effectiveProfile = "recovery";
  builtinCatalog.composition = {
    profile: "recovery",
    disabledPluginIds: [
      "builtin.agents",
      "builtin.model-services",
      "builtin.providers",
    ],
  };
  builtinCatalog.host.plugins.push({
    id: "project.source",
    displayName: "项目目录",
    version: "1.0.0",
    executionKind: "builtin",
    desiredEnabled: false,
    runtimeActive: false,
    activationEpoch: "1",
    capabilities: [
      {
        address: { name: "project.source", version: 1, instance: "native" },
        metadata: { kind: "query", resourceScope: "project" },
      },
    ],
    requires: [
      { name: "business.feature", version: 1, instance: "builtin.projects" },
    ],
    optionalRequires: [],
    resources: [],
  });
  for (const plugin of builtinCatalog.host.plugins)
    plugin.runtimeActive = plugin.desiredEnabled = false;
  const operation: ProviderOperation = {
    apiVersion: 1,
    sequence: 1,
    status: "pending",
    request: {
      storeId,
      operationId: "10000000-0000-4000-8000-000000000021",
      expectedSequence: 0,
      kind: "save",
      provider: {
        id: "custom-10000000-0000-4000-8000-000000000022",
        name: "待核查服务商",
        endpoint: "https://example.invalid/v1",
        protocol: "responses",
        model: "fixture",
        models: ["fixture"],
        configured: false,
        credentialRef: null,
        credentialLabel: null,
        revision: 0,
        category: "cloud",
      },
    },
    provider: null,
    verification: null,
    error: null,
  };
  providersApi.writeProtocol = async () => ({
    version: 1,
    storeId,
    sequence: 1,
    receiptLimit: 256,
    receiptBytes: 1048576,
    pendingLimit: 4,
    pendingOperationIds: [operation.request.operationId],
  });
  providersApi.pendingOperation = async () => operation;
  providersApi.cancelOperation = async () => ({
    ...operation,
    status: "cancelled",
  });
}
builtinPluginsApi.catalog = async () => structuredClone(builtinCatalog);
builtinPluginsApi.change = async (input) => {
  calls.push("builtin:change");
  builtinCatalog.composition = structuredClone(input.composition);
  builtinCatalog.effectiveProfile = input.composition.profile;
  builtinCatalog.revision = String(BigInt(builtinCatalog.revision) + 1n);
  builtinCatalog.host.generation = crypto.randomUUID();
  const selected = compositionSelection(
    builtinCatalog.host.plugins,
    input.composition,
  );
  for (const plugin of builtinCatalog.host.plugins)
    plugin.runtimeActive = plugin.desiredEnabled = selected.has(plugin.id);
  return {
    receipt: {
      operationId: input.operationId,
      storeId,
      revision: builtinCatalog.revision,
      composition: structuredClone(input.composition),
    },
    catalog: structuredClone(builtinCatalog),
  };
};
pluginsApi.list = async () => ({
  apiVersion: "1.0.0",
  runtime: "fixture",
  developmentMode: false,
  items: [structuredClone(plugin)],
});
pluginAuthoringApi.kit = async () => {
  calls.push("authoring:kit");
  if (mode === "authoring-error")
    throw Error("当前应用缺少随附的插件开发文档与契约文件，请重新安装应用。");
  return {
    appVersion: "0.1.2612101326",
    hostApiVersion: "1.0.0",
    witAbi: "local-agent:plugin@1.0.0",
    docsDir: "/Applications/Worksha.app/Contents/Resources/plugin-sdk",
    playbookPath:
      "/Applications/Worksha.app/Contents/Resources/plugin-sdk/docs/agent-playbook.md",
    contractsDir:
      "/Applications/Worksha.app/Contents/Resources/plugin-sdk/contracts/plugins",
    templatesDir:
      "/Applications/Worksha.app/Contents/Resources/plugin-sdk/templates",
    serviceBinaryPath:
      "/Applications/Worksha.app/Contents/MacOS/local-agent-service",
  };
};
fullPluginsApi.list = async () => {
  if (mode === "partial") throw Error("此目录读取失败");
  return {
    apiVersion: "1.0.0",
    items: sourceInstalled
      ? [
          structuredClone(source),
          ...(mode === "agent-parity-versions"
            ? [
                {
                  ...structuredClone(source),
                  digest: "e".repeat(64),
                  manifest: { ...source.manifest, version: "1.1.0" },
                },
              ]
            : []),
        ]
      : [],
  };
};
agentOnboardingApi.inspect = async (input) => {
  if (
    input.kind === "antigravity" &&
    (mode === "bundled-antigravity" || agentParity)
  ) {
    return {
      agentKind: "antigravity",
      detectedSurfaces: [
        {
          id: "app",
          name: "Antigravity App",
          found: true,
          path: "/fixture/.gemini/antigravity",
        },
      ],
      paths: [
        {
          id: "antigravity-bridge",
          label: "Antigravity 只读桥接插件目录",
          path: "/fixture/.gemini/config/plugins/worksha-readonly-bridge",
          kind: "bridge-install",
          status: "missing",
          detail: "尚未安装，可勾选安装随附的只读桥接插件",
        },
        {
          id: "antigravity-snapshot",
          label: "只读快照文件（facts.jsonl）",
          path: "/fixture/.local/share/local-agent/antigravity/facts.jsonl",
          kind: "export-file",
          status: "missing",
          detail: "尚未生成，勾选快照授权后才会创建受保护的空快照（0600）",
        },
      ],
      canInstallBridge: true,
      bridgeAlreadyInstalled: false,
      canAuthorizeDefaultSource: true,
      defaultSourceReady: false,
      canPersistWatch: true,
      notes: ["仅写入官方插件发现目录，不修改 Antigravity 配置与凭据。"],
    };
  }
  if (input.kind === "native" && input.agentId === "hermes") {
    return {
      agentKind: "native",
      detectedSurfaces: [],
      paths: [
        {
          id: "hermes-main-db",
          label: "Hermes 主会话库",
          path: "/fixture/.hermes/state.db",
          kind: "read-file",
          status: "present",
          detail: "已发现主会话库",
        },
        {
          id: "hermes-profiles",
          label: "Hermes Profile 会话库",
          path: "/fixture/.hermes/profiles/*/state.db",
          kind: "read-dir",
          status: "missing",
          detail: "未找到（可选）",
        },
      ],
      canInstallBridge: false,
      bridgeAlreadyInstalled: false,
      canAuthorizeDefaultSource: true,
      defaultSourceReady: true,
      canPersistWatch: false,
      notes: [],
    };
  }
  return {
    agentKind: input.kind,
    detectedSurfaces: [],
    paths: [],
    canInstallBridge: false,
    bridgeAlreadyInstalled: false,
    canAuthorizeDefaultSource: false,
    defaultSourceReady: false,
    canPersistWatch: false,
    notes: [],
  };
};
domainApi.connectNativeHistory = async ({ pluginId }) => {
  calls.push("native-history:" + pluginId);
};
agentOnboardingApi.apply = async (input) => {
  calls.push(
    `onboarding:apply:${input.pluginId}:${Number(!!input.installBridge)}:${Number(!!input.authorizeDefaultSource)}:${Number(!!input.enableUnifiedDisplay)}:${Number(!!input.persistWatch)}`,
  );
  return {
    completed: true,
    steps: [
      {
        id: "enable-plugin",
        label: "安装并启用随附来源插件",
        status: "done",
        detail: "已完成",
      },
    ],
    error: null,
  };
};
modelServicesApi.catalog = async () => ({
  services: [],
  attachments: [],
  writeProtocol: { version: 1, storeId, receiptLimit: 100 },
});
routingPolicyApi.inventory = async () => ({
  kind: "inventory",
  storeId,
  packages: [structuredClone(policy)],
  bindings: [],
  scopes: [],
  unavailableServiceIds: [],
  publishes: [],
});
pluginUploadsApi.inspect = async () => {
  calls.push("inspect");
  if (mode === "cancel") return null;
  if (mode === "invalid") throw Error("插件能力不受支持，准入检查未通过");
  const p = mode === "source" ? source : mode === "policy" ? policy : plugin;
  const review = {
    packageRef: "fixture-review",
    digest: mode === "upgrade" ? "e".repeat(64) : p.digest,
    manifest:
      mode === "upgrade" ? { ...p.manifest, version: "1.1.0" } : p.manifest,
    signingKey: p.signingKey!,
    trustedPublisher: false,
  };
  if (mode === "source")
    return {
      kind: "source",
      review: { ...review, compressedBytes: "100", expandedBytes: "200" },
    };
  if (mode === "policy")
    return {
      kind: "policy",
      review: { ...review, compressedBytes: "100", expandedBytes: "200" },
    };
  return {
    kind: "plugin",
    review: {
      ...review,
      compressedBytes: 100,
      expandedBytes: 200,
      development: false,
    },
  };
};
pluginsApi.install = async () => {
  calls.push("plugin:install");
  if (mode === "context-changed") notifyBackendRecovery();
  return structuredClone(plugin);
};
pluginsApi.change = async (input) => {
  calls.push("plugin:" + input.action);
  if (mode === "enable-failed") throw Error("初始化失败");
  plugin = {
    ...plugin,
    ...(mode === "upgrade"
      ? {
          digest: input.digest,
          previousDigest: plugin.digest,
          manifest: { ...plugin.manifest, version: "1.1.0" },
        }
      : {}),
    enabled: input.action === "enable",
    runtimeStatus: input.action === "enable" ? "active" : "disabled",
  };
  return structuredClone(plugin);
};
fullPluginsApi.install = async () => {
  calls.push("source:install");
  sourceInstalled = true;
  return structuredClone(source);
};
fullPluginsApi.change = async (input) => {
  calls.push("source:" + input.action);
  if (input.action === "enable") sourceInstalled = true;
  source = {
    ...source,
    enabled: input.action === "enable",
    runtimeActive: input.action === "enable",
  };
  return structuredClone(source);
};
routingPolicyApi.perform = async (input): Promise<Reply> => {
  calls.push("policy:" + input.kind);
  if (input.kind === "state") {
    policy = {
      ...policy,
      enabled: input.action === "enable",
      active: input.action === "enable",
    };
  }
  return { kind: "package", status: structuredClone(policy) };
};
pluginsApi.extensionHistory = async () => ({ plans: [], unknownPlanIds: [] });
sessionsApi.setSessionSource = async (agentId, enabled) => {
  if (agentId !== hermesSource.agentId) throw Error("错误的来源授权目标");
  calls.push(`native:hermes:${enabled ? "authorize" : "revoke"}`);
  hermesSource.enabled = enabled;
  hermesSource.status = enabled ? "pending" : "disabled";
};
if (agentParity) {
  providersApi.providerStatus = async () => ({
    configs: [],
    transactions: [],
    backupProtection: "fixture",
    verifications: [],
    runtimes: [],
  });
  agentConnectionApi.status = async () => ({ state: "authorization-required" });
  sessionsApi.sessions = async () => ({
    items: [],
    total: 0,
    nextCursor: null,
    summary: null,
    asOf: "2026-11-08T00:00:00Z",
    coverage: "not_connected",
    missingCounts: 0,
  });
  domainApi.authorizeSource = async ({ pluginId, digest }) => {
    if (
      pluginId !== source.manifest.id ||
      digest !== source.digest ||
      !source.runtimeActive
    )
      throw Error("错误的来源授权目标");
    calls.push("source:authorize-file");
    source = {
      ...source,
      sourceAuthorized: true,
      sourceLabel: "fixture.jsonl",
    };
  };
}

function AgentParity() {
  const [hash, setHash] = useState(location.hash);
  const [revision, setRevision] = useState(0);
  useEffect(() => {
    const update = () => setHash(location.hash);
    window.addEventListener("hashchange", update);
    return () => window.removeEventListener("hashchange", update);
  }, []);
  const [path, search] = hash.split("?");
  const encodedId = path.split("/")[2];
  const agents: AgentDiscovery[] = agentProducts
    .filter(({ id }) => id === (hermesParity ? "hermes" : "opencode-desktop"))
    .map((agent) => ({
      ...agent,
      found: true,
      connected: false,
      location: null,
    }));
  if (
    !hermesParity &&
    (revision || mode === "agent-parity-source") &&
    source.runtimeActive
  )
    agents.push({
      ...bundledDshAgent,
      found: true,
      connected: source.unifiedAuthorized,
    });
  const data: Snapshot = {
    agents,
    providers: [],
    sessionSources: hermesParity ? [{ ...hermesSource }] : [],
    observationBindings: [],
    version: "fixture",
    databasePath: "/fixture/data",
    gatewayStatus: "not_configured",
    settings: { captureContent: false, retentionDays: 30 },
  };
  return (
    <AgentDirectoryProvider products={agents}>
      <AgentsPage
        data={data}
        selectedId={encodedId ? decodeURIComponent(encodedId) : undefined}
        selectedTab={new URLSearchParams(search).get("tab") ?? undefined}
        refresh={async () => setRevision((value) => value + 1)}
      />
    </AgentDirectoryProvider>
  );
}

createRoot(document.getElementById("root")!).render(
  <IconProvider>
    <main className="p-4">
      {agentParity ? (
        <AgentParity />
      ) : (
        <PluginManager
          providers={[]}
          systemFeatures={systemFeatureCatalog(
            [
              ...optionalPlugin.pages.map((page) => ({
                id: optionalPlugin.id,
                page: page.id,
                name: page.label,
                details: page.systemFeature,
              })),
              {
                id: "builtin.model-services",
                page: "model-services",
                name: "模型服务",
              },
              ...(mode === "dependencies" ||
              mode === "active-task" ||
              mode === "recovery"
                ? [
                    {
                      id: "builtin.providers",
                      page: "providers",
                      name: "Providers",
                    },
                    { id: "builtin.agents", page: "agents", name: "Agents" },
                    {
                      id: "builtin.sessions",
                      page: "sessions",
                      name: "Sessions",
                    },
                  ]
                : []),
            ],
            "1.0.0",
          )}
        />
      )}
    </main>
  </IconProvider>,
);
