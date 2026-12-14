import { useRef, useState } from "react";
import type { Snapshot } from "@/app/types";
import { Alert, AlertDescription, AlertTitle } from "@/components/ui/alert";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { TabPanel } from "@/components/ui/tabs";
import {
  PublishedSources,
  sourceProvides,
  type SourceView,
} from "@/features/domain/published-sources";
import { domainDirectoryResource } from "@/features/domain/queries";
import { fullPluginsApi } from "@/features/plugins/api";
import { BundledOnboardingDialog } from "@/features/plugins/agent-onboarding-dialog";
import { domainApi } from "@/features/domain/api";
import {
  ANTIGRAVITY_PLUGIN_ID,
  GROK_PLUGIN_ID,
  isGrokSource,
  matchesBundledSource,
  sourceCatalogEntries,
} from "@/features/plugins/bundled-sources";
import { fullPluginDirectoryResource } from "@/features/plugins/queries";
import { SourceAccessControls } from "@/features/plugins/source-access-controls";
import type { ProviderModelSelection } from "@/features/providers/navigation";
import { useSharedRead } from "@/shared/hooks/use-shared-read";
import type { AgentDiscovery } from "@/shared/types/agent";
import { bundledDshAgent } from "../bundled-source";
import { connectionView } from "../connection-display";
import { sourceStatus } from "../source-status";
import {
  AgentDetailLayout,
  agentDetailHref,
  agentDetailTabs,
  Stat,
} from "./agent-detail-layout";
import { PluginAgentConnection } from "./plugin-agent-connection";
import { AntigravityOverview } from "./antigravity-overview";

const views = [
  { ...agentDetailTabs.calls, mode: "requests" },
  { ...agentDetailTabs.sessions, mode: "sessions" },
  { id: "activity", label: "活动", mode: "activity" },
  { id: "projects", label: "项目", mode: "projects" },
  { id: "mcp", label: "MCP", mode: "mcp" },
] satisfies { id: string; label: string; mode: SourceView }[];

const displayCount = (value: string | null | undefined) =>
  value == null ? "未知" : BigInt(value).toLocaleString("zh-CN");

export function SourceAgentDetail({
  agent,
  tab,
  data,
  modelSelection,
  refresh,
}: {
  agent: AgentDiscovery;
  tab?: string;
  data: Snapshot;
  modelSelection?: ProviderModelSelection;
  refresh: () => Promise<void>;
}) {
  const available = views.filter(({ mode }) => sourceProvides(agent, mode));
  const tabs = [
    agentDetailTabs.overview,
    ...available,
    agentDetailTabs.connection,
  ];
  const value =
    tabs.find(({ id }) => id === (tab === "requests" ? "calls" : tab))?.id ??
    "overview";
  const connectionHref = agentDetailHref(agent.id, "connection");
  const bundledDsh = agent.pluginId === bundledDshAgent.pluginId;
  const bundledAntigravity = agent.pluginId === ANTIGRAVITY_PLUGIN_ID;
  const catalog = useSharedRead(fullPluginDirectoryResource, !!agent.pluginId);
  const packages =
    catalog.error || !catalog.data
      ? []
      : sourceCatalogEntries(catalog.data.items).filter(
          (item) => item.manifest.id === agent.pluginId,
        );
  const current =
    packages.find((item) => item.enabled) ??
    (packages.length === 1 ? packages[0] : undefined);
  const versionChoiceRequired = !current && packages.length > 1;
  const antigravitySourceId =
    bundledAntigravity &&
    current?.runtimeActive &&
    current.publisherTrusted &&
    matchesBundledSource(current) &&
    current.sourceAuthorized &&
    agent.sourceId;
  const summary =
    current?.sourceAuthorized &&
    current.freshness === "current" &&
    current.manifest.source?.products.length === 1 &&
    current.factSummary?.sourceId === agent.sourceId
      ? current.factSummary
      : null;
  const description = versionChoiceRequired
    ? "多个已安装版本待选择"
    : !agent.found && current
      ? current.runtimeActive
        ? "接入状态待更新"
        : "来源待启用"
      : sourceStatus(agent, current);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [onboardingOpen, setOnboardingOpen] = useState(false);
  const gate = useRef(false);
  const reload = async () => {
    await Promise.all([
      catalog.invalidate(),
      domainDirectoryResource.invalidate(),
      refresh(),
    ]);
  };
  const run = async (operation: () => Promise<unknown>) => {
    if (gate.current) return;
    gate.current = true;
    setBusy(true);
    setError(null);
    try {
      await operation();
    } catch (reason) {
      setError(reason instanceof Error ? reason.message : String(reason));
    } finally {
      try {
        await reload();
      } finally {
        gate.current = false;
        setBusy(false);
      }
    }
  };
  const canConfigure = !!agent.connectionAdapter;
  const connection = connectionView({
    agentId: agent.configId,
    productId: agent.id,
    connections: data.agentConnections,
  });
  return (
    <AgentDetailLayout
      agent={agent}
      description={description}
      tabs={tabs}
      value={value}
      canConfigure={canConfigure}
      refresh={reload}
      status={
        <div className="flex flex-wrap gap-2" aria-label="连接方式与采集范围">
          {canConfigure && connection.mode !== "unknown" && (
            <Badge size="sm" status={connection.status}>
              {connection.label}
            </Badge>
          )}
          {canConfigure && connection.confirmed && (
            <Badge size="sm" status="success">
              {connection.title}
            </Badge>
          )}
          <Badge
            size="sm"
            status={
              (current?.sourceAuthorized ?? agent.connected)
                ? "success"
                : "neutral"
            }
          >
            {description}
          </Badge>
          {agent.found && (
            <Badge size="sm" variant="plain">
              来源报告
            </Badge>
          )}
        </div>
      }
    >
      <TabPanel value="overview" className="space-y-4 pt-4">
        {value === "overview" && antigravitySourceId && (
          <AntigravityOverview
            sourceId={antigravitySourceId}
            productId={agent.id}
            unified={current.unifiedAuthorized}
            fresh={current.freshness === "current"}
            key={[
              agent.id,
              current.digest,
              current.activationEpoch,
              current.grantRevision,
            ].join(":")}
          />
        )}
        {summary && summary.coverage !== "unavailable" ? (
          <>
            <dl className="grid gap-3 sm:grid-cols-2 lg:grid-cols-4">
              <Stat
                label="已读取会话"
                value={displayCount(summary.sessions.records)}
              />
              <Stat
                label="已报告 Token"
                value={displayCount(summary.sessions.usage.totalTokens)}
              />
              {sourceProvides(agent, "requests") && (
                <Stat
                  label="模型响应"
                  value={displayCount(summary.responses.records)}
                />
              )}
              {sourceProvides(agent, "mcp") && (
                <Stat
                  label="MCP 执行"
                  value={displayCount(summary.mcpExecutions)}
                />
              )}
            </dl>
            <p className="text-label text-fg-muted">
              数据由 {agent.name} 报告
              {summary.coverage === "partial" ? "，当前覆盖范围不完整" : ""}。
            </p>
          </>
        ) : antigravitySourceId ? null : (
          <Alert>
            <AlertTitle>
              {catalog.error ? "来源状态暂不可读取" : description}
            </AlertTitle>
            <AlertDescription>
              {catalog.error ??
                ((current?.sourceAuthorized ?? agent.connected)
                  ? "会话摘要尚未就绪。可在连接与观测核对来源或读取数据。"
                  : "在连接与观测完成接入和授权后，可查看会话与调用。")}
            </AlertDescription>
          </Alert>
        )}
      </TabPanel>
      {available.map(({ id, mode }) => (
        <TabPanel key={id} value={id} className="pt-4">
          {value === id &&
            (agent.found ? (
              <PublishedSources
                mode={mode}
                sourceId={agent.sourceId}
                productId={agent.id}
                manageHref={connectionHref}
              />
            ) : (
              <Alert>
                <AlertTitle>来源尚未接入</AlertTitle>
                <AlertDescription>
                  <a className="underline" href={connectionHref}>
                    前往连接与观测
                  </a>
                </AlertDescription>
              </Alert>
            ))}
        </TabPanel>
      ))}
      <TabPanel value="connection" className="space-y-4 pt-4">
        {value === "connection" && (
          <>
            {canConfigure &&
              (agent.pluginId !== GROK_PLUGIN_ID
                ? !current || !isGrokSource(current) || current.grokConnected
                : !!current &&
                  (!isGrokSource(current) || current.grokConnected)) && (
                <PluginAgentConnection
                  agent={agent}
                  providers={data.providers}
                  modelSelection={modelSelection}
                  providerStoreId={data.providerWriteProtocol?.storeId}
                  refresh={refresh}
                />
              )}
            <section className="space-y-3" aria-label="会话来源">
              <h3 className="text-title font-medium">会话来源</h3>
              {bundledDsh && (
                <>
                  <p className="text-label text-fg-muted">
                    要在首页查看直连任务，请在 DeepSeek Harness
                    的桌面配置中安装并启用只读桥接（bridge
                    文件夹）。可直接通过接入向导核对默认快照路径并一键授权，也可手动选择其他
                    facts.jsonl。
                  </p>
                  <div className="flex flex-wrap gap-2">
                    {current && (
                      <Button
                        size="sm"
                        disabled={busy}
                        onClick={() => setOnboardingOpen(true)}
                      >
                        一键配置与接入
                      </Button>
                    )}
                    <Button
                      size="sm"
                      variant="tertiary"
                      disabled={busy}
                      onClick={() => void run(fullPluginsApi.openDshBridges)}
                    >
                      打开 DeepSeek Harness 桥接文件夹
                    </Button>
                  </div>
                </>
              )}
              {bundledAntigravity && (
                <>
                  <p className="text-label text-fg-muted">
                    点击「一键配置与接入」可在确认路径后自动安装只读桥接插件、初始化默认快照并加入统一展示；也可打开文件夹手动安装。此接入严格只读，不修改
                    Antigravity 模型配置或凭据。
                  </p>
                  <div className="flex flex-wrap gap-2">
                    {current && (
                      <Button
                        size="sm"
                        disabled={busy}
                        onClick={() => setOnboardingOpen(true)}
                      >
                        一键配置与接入
                      </Button>
                    )}
                    <Button
                      size="sm"
                      variant="tertiary"
                      disabled={busy}
                      onClick={() =>
                        void run(fullPluginsApi.openAntigravityBridge)
                      }
                    >
                      打开 Antigravity 桥接插件文件夹
                    </Button>
                  </div>
                </>
              )}
              {(error || catalog.error) && (
                <p role="alert" className="text-label text-fg-muted">
                  {error ?? catalog.error}
                </p>
              )}
              {catalog.loading && !catalog.data && (
                <p role="status" className="text-label text-fg-muted">
                  正在读取来源配置…
                </p>
              )}
              {versionChoiceRequired && (
                <Alert>
                  <AlertTitle>选择要启用的版本</AlertTitle>
                  <AlertDescription>
                    此来源已安装多个版本。请在插件中心选择要启用的版本。
                  </AlertDescription>
                </Alert>
              )}
              {current && (
                <>
                  {current.runtimeActive ? (
                    <p className="break-words text-label text-fg-muted">
                      会话来源：{current.sourceLabel ?? "未授权"}
                    </p>
                  ) : (
                    !isGrokSource(current) && (
                      <Button
                        variant="tertiary"
                        disabled={
                          busy ||
                          (current.installed && !current.publisherTrusted)
                        }
                        onClick={() =>
                          void run(() =>
                            fullPluginsApi.change({
                              package: {
                                pluginId: current.manifest.id,
                                digest: current.digest,
                              },
                              action: "enable",
                            }),
                          )
                        }
                      >
                        启用会话来源
                      </Button>
                    )
                  )}
                  <SourceAccessControls
                    status={current}
                    busy={busy}
                    run={(operation) => void run(operation)}
                    onConsentChanged={() => void reload()}
                    readLabel="读取会话数据"
                  />
                </>
              )}
              <Button asChild variant="tertiary" size="sm">
                <a href="#/plugins?scene=agents">管理来源插件</a>
              </Button>
            </section>
            {current && (bundledAntigravity || bundledDsh) && (
              <BundledOnboardingDialog
                open={onboardingOpen}
                onOpenChange={setOnboardingOpen}
                kind={bundledAntigravity ? "antigravity" : "dsh"}
                pluginId={current.manifest.id}
                digest={current.digest}
                displayName={agent.name}
                onCompleted={reload}
                onOpenManualPicker={
                  current.runtimeActive
                    ? () =>
                        run(() =>
                          domainApi.authorizeSource({
                            pluginId: current.manifest.id,
                            digest: current.digest,
                          }),
                        )
                    : undefined
                }
              />
            )}
          </>
        )}
      </TabPanel>
    </AgentDetailLayout>
  );
}
