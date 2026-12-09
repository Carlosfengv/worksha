import { ProbeUsage } from "./components/model-latency";
import type { Snapshot } from "@/app/types";
import {
  Alert,
  AlertAction,
  AlertDescription,
  AlertTitle,
} from "@/components/ui/alert";
import {
  Accordion,
  AccordionContent,
  AccordionItem,
  AccordionTrigger,
} from "@/components/ui/accordion";
import { Button } from "@/components/ui/button";
import { useIcon } from "@/lib/icon-context";
import { PageActions, PageHeader } from "@/components/ui/page-layout";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
} from "@/components/ui/select";
import { Tabs, TabsList, TabItem, TabPanel } from "@/components/ui/tabs";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import { providersApi } from "@/features/providers/api";
import { bundledDshAgent } from "@/features/agents/bundled-source";
import { NativeProviderImport } from "@/features/providers/components/native-provider-import";
import type { Provider } from "@/features/providers/types";
import { useSharedRead, useSharedQuery } from "@/shared/hooks/use-shared-read";
import { providerStatusResource, providerUsageResource } from "./queries";
import { ConnectionEmpty } from "@/shared/ui/connection-empty";
import { useEffect, useRef, useState } from "react";
import { useWorkspaceNavigation } from "@/shared/hooks/use-workspace-navigation";
import {
  modelServiceSetupReturn,
  resumeModelServiceSetup,
} from "@/features/model-services/navigation";
import { GatewayCostComparison } from "./components/gateway-cost-comparison";
import { AccountQuota } from "@/features/accounts/components/account-quota";
import { IamClientConnection } from "@/features/iam/client-connection";
import { AgentBindControl } from "./components/agent-bind-control";
import { ProviderDetail } from "./components/provider-detail";
import {
  ProviderEditor,
  providerWizardFormId,
} from "./components/provider-editor";
import { ProviderOperationRecovery } from "./components/provider-operation-recovery";
import { ProviderTable } from "./components/provider-table";
import { ProviderOverview } from "./components/provider-overview";
import { ProviderModelInventory } from "./components/provider-model-inventory";
import {
  modelDirectoryId,
  providerConnectionsHref,
  providerModelsHref,
} from "./navigation";
import { PluginEntries } from "@/features/plugins/entries";
import { message, protocolName } from "./display";
import {
  ProviderHistory,
  ProviderUsageNotes,
  ProviderUsageStatus,
  ProviderUsageSummary,
} from "./components/provider-history";
import {
  ProviderUsageFilters,
  providerHistoryHref,
  readUsageFilters,
  writeUsageFilters,
  type UsageFilters,
} from "./components/provider-usage-filters";

function newProviderDraft(): Provider {
  return {
    id: `custom-${crypto.randomUUID()}`,
    name: "",
    vendor: "custom",
    endpoint: "",
    protocol: "responses",
    model: "",
    models: [],
    credentialRef: null,
    credentialLabel: null,
    category: "custom",
    configured: false,
    revision: 0,
  };
}

export function ProvidersPage({
  data,
  refresh,
  selectedId,
  selectedTab,
  routeSearch = "",
  canCreateRoutingGroup = false,
}: {
  data: Snapshot | null;
  refresh: () => Promise<void>;
  selectedId?: string;
  selectedTab?: string;
  routeSearch?: string;
  canCreateRoutingGroup?: boolean;
}) {
  const Plus = useIcon("plus");
  const workspace = useWorkspaceNavigation();
  const status = useSharedRead(providerStatusResource, !!data);
  const listTab =
    selectedTab === "quotas"
      ? "quotas"
      : selectedTab === "connections" ||
          selectedTab === "sources" ||
          selectedTab === "iam-client"
        ? "connections"
        : "models";
  const listSearch = new URLSearchParams(routeSearch);
  const savedKind = listSearch.get("connectionKind");
  const connectionKind =
    savedKind === "api" || savedKind === "iam" || savedKind === "all"
      ? savedKind
      : selectedTab === "iam-client"
        ? "iam"
        : "all";
  const openList = (tab: string, kind = connectionKind) => {
    const params = new URLSearchParams(routeSearch);
    params.set("tab", tab);
    if (kind === "all") params.delete("connectionKind");
    else params.set("connectionKind", kind);
    workspace.open(`#/providers?${params}`);
  };

  const [usageSection, setUsageSection] = useState(() =>
    listSearch.has("source") ? "usage" : "",
  );
  const usageFilters = readUsageFilters(listSearch);
  const setUsageFilters = (filters: UsageFilters) => {
    const params = new URLSearchParams(routeSearch);
    writeUsageFilters(params, filters);
    const path = selectedId
      ? `/providers/${encodeURIComponent(selectedId)}`
      : "/providers";
    if (!selectedId && listTab === "quotas") params.set("tab", "quotas");
    workspace.open(`#${path}?${params}`);
  };
  const usage = useSharedQuery(
    providerUsageResource,
    usageFilters,
    !!data && !selectedId && listTab === "quotas" && usageSection === "usage",
  );
  const setupReturn =
    selectedId === "_new" ? modelServiceSetupReturn(routeSearch) : null;
  const [editing, setEditing] = useState(() => ({
    selectedId,
    routeSearch,
    draft: setupReturn ? newProviderDraft() : null,
  }));
  if (
    editing.selectedId !== selectedId ||
    editing.routeSearch !== routeSearch
  ) {
    setEditing({
      selectedId,
      routeSearch,
      draft: setupReturn ? newProviderDraft() : null,
    });
  }
  const draft = editing.draft;
  const setDraft = (value: Provider | null) =>
    setEditing({ selectedId, routeSearch, draft: value });
  const [verify, setVerify] = useState<{
    provider: Provider;
    model: string;
  } | null>(null);
  const [busy, setBusy] = useState(false);
  const [refreshing, setRefreshing] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [notice, setNotice] = useState<string | null>(null);
  const [savedProvider, setSavedProvider] = useState<Provider | null>(null);
  const active = useRef(false);
  useEffect(() => {
    active.current = true;
    return () => {
      active.current = false;
    };
  }, []);

  const updated = async () => {
    setNotice(null);
    await refresh();
    void status.invalidate();
  };
  const refreshConfiguration = async () => {
    if (refreshing) return;
    setRefreshing(true);
    setError(null);
    try {
      await Promise.all([refresh(), status.reload()]);
    } catch (reason) {
      setError(message(reason));
    } finally {
      setRefreshing(false);
    }
  };
  const verifyConnection = async () => {
    if (!verify || busy) return;
    setBusy(true);
    setError(null);
    setNotice(null);
    try {
      const result = await providersApi.verifyProvider(
        verify.provider.id,
        verify.provider.revision,
        verify.model,
      );
      if (result.state !== "verified") {
        setError(result.message);
        return;
      }
      setNotice(result.message);
      setVerify(null);
    } catch (reason) {
      setError(message(reason));
    } finally {
      setBusy(false);
      void status.invalidate();
    }
  };
  if (!data)
    return (
      <div className="min-w-0 space-y-4">
        <PageHeader className="px-0">
          <h2 className="text-title font-medium">模型与供应商</h2>
        </PageHeader>
        <ConnectionEmpty title="尚未连接服务商配置" icon="globe" />
      </div>
    );
  const freshStatus = status.error || status.loading ? null : status.data;
  const modelId = modelDirectoryId(selectedId);
  const selected = data.providers.find((p) => p.id === selectedId);
  const configured = data.providers.filter((p) => p.configured);
  const adding =
    !!draft &&
    (!selectedId || !!setupReturn) &&
    !draft.configured &&
    draft.revision === 0 &&
    draft.id.startsWith("custom-");
  const edit = (p: Provider) => {
    setDraft(p);
    setError(null);
    setNotice(null);
    setSavedProvider(null);
  };
  const addProvider = () => edit(newProviderDraft());
  const showAddInEmpty = listTab === "models" && configured.length === 0;
  const requestVerification = (provider: Provider, model = provider.model) => {
    setVerify({ provider, model });
    setError(null);
  };
  const inventoryProps = {
    storeId: data.providerWriteProtocol?.storeId,
    providers: data.providers,
    status: freshStatus,
    agents: data.agents,
    connections: data.agentConnections,
    canCreateService: canCreateRoutingGroup,
    onVerify: requestVerification,
  };
  const closeEditor = () => {
    setDraft(null);
    if (adding) workspace.setDirty(false);
    if (setupReturn) {
      workspace.open(setupReturn);
    }
  };
  return (
    <div className="min-w-0 space-y-3">
      {(!selectedId || setupReturn) && (
        <PageHeader className="items-center px-0">
          <h2 className="text-title font-medium">
            {setupReturn ? "路由与网关" : "模型与供应商"}
          </h2>
          {(adding || listTab === "models" || listTab === "connections") && (
            <PageActions>
              {!adding && listTab === "connections" && (
                <NativeProviderImport onImported={updated} />
              )}
              {adding ? (
                <Button
                  key="return"
                  type="reset"
                  form={providerWizardFormId}
                  variant="secondary"
                >
                  {setupReturn ? "返回路由与网关" : "返回列表"}
                </Button>
              ) : !showAddInEmpty ? (
                <Button
                  key="add"
                  type="button"
                  size="sm"
                  leadingIcon={Plus}
                  onClick={addProvider}
                >
                  添加供应商
                </Button>
              ) : null}
            </PageActions>
          )}
        </PageHeader>
      )}
      {notice && (
        <Alert>
          <AlertTitle>供应商配置</AlertTitle>
          <AlertDescription>{notice}</AlertDescription>
          {savedProvider && savedProvider.model && (
            <AlertAction>
              <AgentBindControl
                provider={savedProvider}
                model={savedProvider.model}
                providers={data.providers}
                status={status.error ? null : status.data}
                agents={data.agents}
                storeId={data.providerWriteProtocol?.storeId}
                triggerLabel="立即分配给 Agent"
              />
            </AlertAction>
          )}
        </Alert>
      )}
      {error && !verify && (
        <Alert status="danger">
          <AlertTitle>操作未完成</AlertTitle>
          <AlertDescription>{error}</AlertDescription>
        </Alert>
      )}
      {selectedId && !setupReturn ? (
        modelId ? (
          <ProviderModelInventory
            {...inventoryProps}
            modelId={modelId}
            modelSearch={routeSearch}
          />
        ) : selectedId === "_unknown" ? (
          <>
            <PageHeader className="px-0">
              <h2 className="text-title font-medium">未归属调用</h2>
              <PageActions>
                <Button variant="tertiary" asChild>
                  <a href="#/models?tab=quotas">返回额度与费用</a>
                </Button>
              </PageActions>
            </PageHeader>
            <ProviderHistory
              key="_unknown"
              providerId="_unknown"
              filters={usageFilters}
              onFiltersChange={setUsageFilters}
            />
          </>
        ) : selected ? (
          <ProviderDetail
            key={`${data.providerWriteProtocol?.storeId ?? "unknown"}:${selected.id}`}
            provider={selected}
            providers={data.providers}
            agents={data.agents}
            initialTab={selectedTab}
            initialModel={
              new URLSearchParams(routeSearch).get("model") ?? undefined
            }
            storeId={data.providerWriteProtocol?.storeId}
            status={status.error ? null : status.data}
            onEdit={edit}
            onVerify={requestVerification}
            onUpdated={updated}
            onRefresh={() => void refreshConfiguration()}
            refreshing={refreshing}
            historyFilters={usageFilters}
            onHistoryFiltersChange={setUsageFilters}
          />
        ) : (
          <ConnectionEmpty
            title="未找到供应商连接"
            description="该连接可能已移除，请返回供应商列表重新选择。"
            icon="globe"
            action="返回供应商列表"
            onAction={() => {
              window.location.hash = providerConnectionsHref;
            }}
          />
        )
      ) : !adding ? (
        <>
          <Tabs
            value={listTab}
            onValueChange={(tab) => {
              setNotice(null);
              openList(tab);
            }}
            variant="segment"
            color="default"
          >
            <TabsList aria-label="模型与供应商">
              <TabItem value="models" label="模型目录" />
              <TabItem value="connections" label="供应商连接" />
              <TabItem value="quotas" label="额度与费用" />
            </TabsList>
            <TabPanel value="models" keepMounted className="pt-3">
              <ProviderModelInventory
                {...inventoryProps}
                active={listTab === "models"}
                onAddProvider={addProvider}
                onConnections={() => openList("connections")}
              />
            </TabPanel>
            <TabPanel value="connections" className="space-y-4 pt-3">
              <section
                aria-label="官方订阅账户分区"
                className="space-y-3 rounded-xl border border-border bg-card p-4"
              >
                <div className="flex flex-wrap items-center justify-between gap-2">
                  <div className="min-w-0 space-y-0.5">
                    <h3 className="text-body font-medium text-fg-default">
                      官方订阅账户（Claude Max / Codex 等）
                    </h3>
                    <p className="text-label text-fg-muted">
                      官方订阅走本机原生登录直连，仅作只读额度与会话观测，与下方
                      API 供应商凭据及计费严格隔离、绝不混算。
                    </p>
                  </div>
                  <Button
                    variant="ghost"
                    size="xs"
                    onClick={() => openList("quotas")}
                  >
                    完整消费与用量对比 →
                  </Button>
                </div>
                {listTab === "connections" && <AccountQuota />}
              </section>
              <div className="flex flex-wrap items-center justify-between gap-2">
                <p className="text-body text-fg-muted">
                  管理上游
                  API、本机推理地址与团队网关连接，也可导入已有客户端配置。
                </p>
                <Select
                  size="sm"
                  value={connectionKind}
                  onValueChange={(kind) => openList("connections", kind)}
                >
                  <SelectTrigger aria-label="连接来源筛选" contentSized />
                  <SelectContent>
                    <SelectItem value="all">全部连接</SelectItem>
                    <SelectItem value="api">API 与本机推理</SelectItem>
                    <SelectItem value="iam">团队网关</SelectItem>
                  </SelectContent>
                </Select>
              </div>
              {connectionKind !== "iam" && (
                <section aria-label="API 与本机推理连接" className="space-y-2">
                  <ProviderTable
                    providers={configured}
                    status={freshStatus}
                    onEdit={edit}
                    onVerify={requestVerification}
                    connectionsOnly
                  />
                </section>
              )}
              {connectionKind !== "api" && (
                <section aria-label="团队网关连接" className="space-y-2">
                  <h3 className="text-body font-medium">团队网关</h3>
                  <p className="text-label text-fg-muted">
                    使用团队管理员提供的网关地址和成员账号登录，获取获授权的模型服务。
                  </p>
                  <IamClientConnection />
                </section>
              )}
            </TabPanel>
            <TabPanel value="quotas" className="space-y-4 pt-3">
              <AccountQuota />
              {listTab === "quotas" && <ProbeUsage />}
              <GatewayCostComparison />
              <ProviderOverview
                providers={data.providers}
                dshConnectionHref={`#/agents/${encodeURIComponent(bundledDshAgent.id)}?tab=connection`}
              />
              <Accordion
                className="w-full"
                value={usageSection}
                onValueChange={setUsageSection}
              >
                <AccordionItem value="usage">
                  <AccordionTrigger>供应商调用统计</AccordionTrigger>
                  <AccordionContent className="min-w-0 space-y-3">
                    <div className="flex flex-wrap items-center justify-between gap-3">
                      <ProviderUsageFilters
                        value={usageFilters}
                        onChange={setUsageFilters}
                      />
                      <Button
                        variant="tertiary"
                        size="sm"
                        loading={usage.loading}
                        onClick={usage.reload}
                      >
                        刷新调用统计
                      </Button>
                    </div>
                    <ProviderUsageStatus
                      data={usage.data}
                      error={usage.error}
                      reload={usage.reload}
                    />
                    <ProviderTable
                      providers={configured}
                      usageFilters={usageFilters}
                      status={freshStatus}
                      onEdit={edit}
                      onVerify={requestVerification}
                      usage={
                        usage.data?.sourceState === "disabled"
                          ? null
                          : usage.data
                      }
                    />
                    <ProviderUsageSummary
                      totals={
                        usage.data?.sourceState === "disabled"
                          ? null
                          : usage.data?.summary
                      }
                    />
                    {usage.data && usage.data.unattributed.calls > 0 && (
                      <Button variant="link" size="sm" asChild>
                        <a href={providerHistoryHref("_unknown", usageFilters)}>
                          未归属调用 ·{" "}
                          {usage.data.unattributed.calls.toLocaleString(
                            "zh-CN",
                          )}{" "}
                          次
                        </a>
                      </Button>
                    )}
                    <ProviderUsageNotes />
                  </AccordionContent>
                </AccordionItem>
              </Accordion>
            </TabPanel>
          </Tabs>
          <PluginEntries kind="providers" />
        </>
      ) : null}
      {status.error && (
        <Alert status="warning">
          <AlertTitle>暂时无法读取验证状态</AlertTitle>
          <AlertDescription>
            {message(status.error)}
            <Button variant="tertiary" size="sm" onClick={status.reload}>
              重新读取
            </Button>
          </AlertDescription>
        </Alert>
      )}
      {draft && (
        <ProviderEditor
          key={draft.id}
          provider={draft}
          storeId={data.providerWriteProtocol?.storeId}
          onClose={closeEditor}
          guidedCreation={adding}
          continueLabel={setupReturn ? "保存并继续配置路由组" : undefined}
          onSaved={async (saved) => {
            await updated();
            if (!active.current) return;
            setDraft(null);
            if (adding) workspace.setDirty(false);
            setSavedProvider(saved);
            setNotice(`供应商「${saved.name}」已保存。`);
            if (setupReturn) {
              workspace.open(resumeModelServiceSetup(setupReturn));
            } else if (adding) {
              workspace.open(providerModelsHref(saved.id));
            }
          }}
        />
      )}
      <ProviderOperationRecovery
        storeId={data.providerWriteProtocol?.storeId}
        compact
        hasPending={!!data.providerWriteProtocol?.pendingOperationIds.length}
        onUpdated={updated}
      />
      <Dialog
        open={!!verify}
        onOpenChange={(open) => {
          if (!open && !busy) setVerify(null);
        }}
      >
        <DialogContent
          size="lg"
          className="max-h-[calc(100dvh-2rem)] overflow-y-auto"
        >
          <DialogHeader>
            <DialogTitle>验证 {verify?.provider.name}</DialogTitle>
            <DialogDescription>
              将向以下地址发送 1 次模型请求，最多生成 16 个输出 Token，可能产生
              API 费用。
            </DialogDescription>
          </DialogHeader>
          <div className="space-y-3">
            <p className="break-all text-body">{verify?.provider.endpoint}</p>
            <p className="text-body text-fg-muted">
              {verify && protocolName(verify.provider.protocol)} ·{" "}
              {verify?.model || "未填写模型"} · 凭据：
              {verify?.provider.credentialLabel ?? "本地无鉴权"}
            </p>
            <p className="text-label text-fg-subtle">
              验证仅确认当前协议和模型可返回结果；完整工具循环及 MCP 能力需在
              Agent 中确认。
            </p>
            {error && (
              <Alert status="danger">
                <AlertTitle>未完成验证</AlertTitle>
                <AlertDescription>{error}</AlertDescription>
              </Alert>
            )}
          </div>
          <DialogFooter>
            <Button
              variant="tertiary"
              disabled={busy}
              onClick={() => setVerify(null)}
            >
              取消
            </Button>
            <Button
              variant="neutral"
              loading={busy}
              disabled={busy || !verify?.model}
              onClick={() => void verifyConnection()}
            >
              验证协议与模型
            </Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>
    </div>
  );
}
