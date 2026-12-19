import { ModelLatencyButton } from "@/features/providers/components/model-latency";
import { ExternalRoutingPolicy } from "./components/external-routing-policy";
import { useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { useServiceWrite } from "./hooks/use-service-write";
import { ServiceWriteFeedback } from "./components/service-write-feedback";
import { ModelServiceOperationRecovery } from "./components/operation-recovery";
import {
  Alert,
  AlertAction,
  AlertDescription,
  AlertTitle,
} from "@/components/ui/alert";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import {
  PageActions,
  PageBody,
  PageContentHeader,
  PageTitle,
} from "@/components/ui/page-layout";
import { useIcon } from "@/lib/icon-context";
import { TabItem, TabPanel, Tabs, TabsList } from "@/components/ui/tabs";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import type { Provider } from "@/features/providers/types";
import {
  selectedProviderModel,
  type ProviderModelSelection,
} from "@/features/providers/navigation";
import { availableProviderModelIds } from "@/features/providers/catalog";
import { useSharedRead } from "@/shared/hooks/use-shared-read";
import { modelServicesResource } from "./queries";
import { useWorkspaceNavigation } from "@/shared/hooks/use-workspace-navigation";
import { useIam } from "@/features/iam/context";
import { IamResourceDetail } from "@/features/iam/resource-detail";
import { GatewayMembers } from "@/features/iam/gateway-members";
import { RoutingWorkbench } from "./components/routing-workbench";
import { ServiceBindControl } from "./components/service-bind-control";
import { ConnectionEmpty } from "@/shared/ui/connection-empty";
import { modelServiceHref } from "./navigation";
import { ProviderEditor } from "@/features/providers/components/provider-editor";
import {
  ServiceEditor,
  type ServiceEditorDraftState,
} from "./components/service-editor";
import {
  serviceDraft,
  serviceAvailabilityText,
  defaultCapabilities,
  defaultRoutingPolicy,
  type ModelServiceDraft,
  type ModelService,
  type ModelServiceCatalog,
} from "./types";

function routingStatus(
  service: ModelService,
  health: ModelServiceCatalog["routingHealth"],
) {
  const counts = {
    ready: 0,
    cooling: 0,
    unknown: 0,
    waitingForProbe: 0,
    probing: 0,
  };
  const entries =
    health?.filter((entry) => entry.serviceId === service.id) ?? [];
  for (const entry of entries) counts[entry.status.state]++;
  return [
    counts.cooling ? `${counts.cooling} 个模型冷却中` : "",
    counts.waitingForProbe ? `${counts.waitingForProbe} 个待恢复探测` : "",
    counts.probing ? `${counts.probing} 个恢复探测中` : "",
  ].filter(Boolean);
}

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

export function ModelServicesPage({
  providers,
  selectedId,
  selectedTab,
  cloneFrom,
  canUseIam,
  canConfigureProviders = true,
  providersLoaded = true,
  providerStoreId,
  modelSelection,
  lanGateway,
  refreshSnapshot,
}: {
  providers: Provider[];
  selectedId?: string;
  selectedTab?: string;
  cloneFrom?: string;
  canUseIam?: boolean;
  canConfigureProviders?: boolean;
  providersLoaded?: boolean;
  providerStoreId?: string;
  modelSelection?: ProviderModelSelection;
  lanGateway?: ReactNode;
  refreshSnapshot?: () => Promise<void>;
}) {
  const Plus = useIcon("plus");
  const Refresh = useIcon("rotate-ccw");
  const catalog = useSharedRead(modelServicesResource);
  const iam = useIam();
  const member = iam.status?.account?.role === "member";
  const showIamTab = canUseIam ?? Boolean(iam.status?.enabled);
  const workspace = useWorkspaceNavigation();
  const draftState = useRef<ServiceEditorDraftState | null>(null);
  const view =
    selectedTab === "lan" && lanGateway
      ? "lan"
      : selectedTab === "iam" && showIamTab
        ? "iam"
        : selectedTab === "routing"
          ? "routing"
          : "services";
  const [providerDraft, setProviderDraft] = useState<Provider | null>(null);
  const services = catalog.data?.services;
  const hasCandidates =
    Boolean(services?.length) ||
    providers.some(
      (provider) =>
        provider.configured && availableProviderModelIds(provider).length > 0,
    );
  const needsProvider = providersLoaded && !!catalog.data && !hasCandidates;
  const selected = services?.find((service) => service.id === selectedId);
  const draftId = selectedId?.startsWith("draft-")
    ? selectedId.slice(6)
    : undefined;
  const clone = services?.find((service) => service.id === cloneFrom);
  const selectedProvider = selectedProviderModel(
    providers,
    providerStoreId,
    modelSelection,
  );
  const [initialModelId] = useState(() => crypto.randomUUID());
  const initialModel = selectedProvider &&
    modelSelection && {
      id: initialModelId,
      name: modelSelection.model,
      model: modelSelection.model,
      providerId: selectedProvider.id,
      capabilities: defaultCapabilities(),
    };
  const initialDraft: ModelServiceDraft | undefined = draftId
    ? {
        ...(clone
          ? serviceDraft(clone)
          : {
              models: initialModel ? [initialModel] : [],
              defaultModelId: initialModel?.id ?? "",
              routingPolicy: defaultRoutingPolicy(),
            }),
        id: draftId,
        revision: 0,
        name: clone ? `${clone.name} 副本` : (initialModel?.name ?? ""),
      }
    : undefined;
  const title = selected?.name ?? (draftId ? "新建模型服务" : undefined);
  const { setTitle } = workspace;
  useEffect(() => {
    if (title) setTitle(title);
  }, [setTitle, title]);
  useEffect(() => {
    if (!selectedId) draftState.current = null;
  }, [selectedId]);
  const [removing, setRemoving] = useState<ModelService | null>(null);
  const [justSavedId, setJustSavedId] = useState<string | null>(null);
  const removingStore = useRef<string | undefined>(undefined);
  const deletion = useServiceWrite(() => {
    setRemoving(null);
    workspace.close();
  });
  const { busy, reset: resetDeletion } = deletion;
  const serviceList = useMemo(
    () => catalog.data?.services ?? [],
    [catalog.data],
  );
  const attachments =
    catalog.data?.attachments.filter(
      (item) => item.serviceId === selectedId && item.referenced,
    ) ?? [];
  const parents =
    services?.filter((service) =>
      service.models.some((model) => model.child?.serviceId === selectedId),
    ) ?? [];
  const referenced = attachments.length > 0 || parents.length > 0;
  const remove = async () => {
    if (!removing || referenced || busy || deletion.uncertain) return;
    await deletion.start(
      {
        kind: "delete",
        serviceId: removing.id,
        expectedRevision: removing.revision,
      },
      removingStore.current,
    );
  };
  const policyStore = catalog.error
    ? undefined
    : catalog.data?.writeProtocol?.storeId;
  const list =
    !catalog.data && !catalog.error ? (
      <p role="status" className="text-body text-fg-muted">
        正在读取模型服务…
      </p>
    ) : catalog.data && (!catalog.error || serviceList.length > 0) ? (
      serviceList.length > 0 ? (
        <RoutingWorkbench
          services={serviceList}
          health={catalog.error ? undefined : catalog.data?.routingHealth}
          providers={providers}
          catalog={catalog.data}
          onReload={() => void catalog.invalidate()}
          onClone={(serviceId) => openDraft(serviceId)}
        />
      ) : (
        <div
          className="min-w-0 space-y-3"
          role="region"
          aria-label="模型服务列表"
        >
          <ConnectionEmpty
            compact
            icon="list-checks"
            title="尚未创建路由组"
            description={
              needsProvider
                ? "添加一个供应商并启用模型后，即可创建主备路由组。"
                : "点击右上角「新建路由组」，勾选模型即可组成主备自动切换链。"
            }
          />
        </div>
      )
    ) : null;
  const openDraft = (from?: string) =>
    workspace.open(
      `${modelServiceHref(`draft-${crypto.randomUUID()}`)}${from ? `?from=${encodeURIComponent(from)}` : ""}`,
      { pin: true, title: "新建模型服务" },
    );

  const activeView =
    (view === "routing" && !policyStore) ||
    (view === "iam" && !showIamTab) ||
    (view === "lan" && !lanGateway)
      ? "services"
      : view;

  return (
    <Tabs
      value={activeView}
      onValueChange={(value) => workspace.open(`#/model-services?tab=${value}`)}
      variant="segment"
      color="default"
      className="flex min-h-0 min-w-0 flex-1 flex-col"
    >
      {!selectedId && (
        <PageContentHeader className="justify-start gap-x-3 px-3.5 py-1.5">
          <PageTitle>路由与网关</PageTitle>
          <div className="order-last min-w-0 basis-full lg:order-none lg:basis-auto">
            <TabsList
              aria-label="路由与网关工作区"
              className="m-0 max-w-full rounded-lg bg-surface-raised p-0.5"
            >
              <TabItem value="services" label="路由组" />
              {lanGateway && <TabItem value="lan" label="常驻与局域网" />}
              {showIamTab && <TabItem value="iam" label="团队授权" />}
              {policyStore && <TabItem value="routing" label="外部路由策略" />}
            </TabsList>
          </div>
          {activeView !== "lan" && (
            <PageActions>
              <Button
                variant="tertiary"
                size="sm"
                iconOnly
                aria-label="重新读取"
                title="重新读取"
                loading={catalog.loading}
                onClick={catalog.reload}
              >
                <Refresh aria-hidden="true" />
              </Button>
              {needsProvider ? (
                <Button
                  size="sm"
                  leadingIcon={Plus}
                  disabled={!!catalog.error}
                  onClick={() => {
                    if (canConfigureProviders) {
                      setProviderDraft(newProviderDraft());
                    } else {
                      workspace.open("#/plugins?scene=connections");
                    }
                  }}
                >
                  {canConfigureProviders
                    ? "添加供应商"
                    : "在插件中心启用模型与供应商"}
                </Button>
              ) : (
                <Button
                  size="sm"
                  leadingIcon={Plus}
                  onClick={() => openDraft()}
                  disabled={!!catalog.error || !catalog.data || !hasCandidates}
                >
                  新建路由组
                </Button>
              )}
            </PageActions>
          )}
        </PageContentHeader>
      )}
      <PageBody className="relative max-w-none space-y-3.5 p-3.5">
        {activeView !== "lan" && <ModelServiceOperationRecovery />}
        {activeView !== "lan" && catalog.error && (
          <Alert status="danger" role="alert">
            <AlertTitle>模型服务读取失败</AlertTitle>
            <AlertDescription>
              {catalog.error}
              {catalog.data && " 正显示上次读取的服务，刷新后可修改。"}
            </AlertDescription>
          </Alert>
        )}
        {!selectedId && (
          <>
            <TabPanel value="services" className="space-y-3">
              {list}
            </TabPanel>
            {lanGateway && (
              <TabPanel value="lan" className="space-y-3">
                {lanGateway}
              </TabPanel>
            )}
            {showIamTab && (
              <TabPanel value="iam">
                <GatewayMembers />
              </TabPanel>
            )}
            <TabPanel value="routing" keepMounted>
              {policyStore && catalog.data && (
                <ExternalRoutingPolicy
                  key={policyStore}
                  storeId={policyStore}
                  services={catalog.data.services}
                />
              )}
            </TabPanel>
          </>
        )}
        {selectedId &&
          (member ? (
            <IamResourceDetail id={selectedId} onClose={workspace.dismiss} />
          ) : (selected || initialDraft) && services && catalog.data ? (
            <>
              {selected && (
                <div className="flex flex-wrap items-center justify-between gap-2">
                  <div className="flex flex-wrap items-center gap-2">
                    <Badge status="neutral">rev#{selected.revision}</Badge>
                    {catalog.data.availability?.[selected.id] && (
                      <p className="text-label text-fg-muted">
                        {serviceAvailabilityText(
                          selected,
                          catalog.data.availability[selected.id],
                        )}
                      </p>
                    )}
                    {routingStatus(selected, catalog.data?.routingHealth)
                      .length > 0 && (
                      <Badge status="warning">
                        {routingStatus(
                          selected,
                          catalog.data?.routingHealth,
                        ).join(" · ")}
                      </Badge>
                    )}
                  </div>
                  <div className="flex flex-wrap items-center gap-2">
                    <ServiceBindControl
                      service={selected}
                      providers={providers}
                      catalog={catalog.data}
                      triggerVariant="primary"
                      onReload={() => void catalog.invalidate()}
                    />
                    <ModelLatencyButton
                      name={selected.name}
                      scope={{ kind: "service", id: selected.id }}
                    />
                    <Button
                      size="sm"
                      variant="secondary"
                      onClick={() => openDraft(selected.id)}
                    >
                      克隆为新服务
                    </Button>
                    <Button
                      size="sm"
                      variant="tertiary"
                      onClick={() => {
                        resetDeletion();
                        removingStore.current = policyStore;
                        setRemoving(selected);
                      }}
                    >
                      删除服务
                    </Button>
                  </div>
                </div>
              )}
              {selected &&
                justSavedId === selected.id &&
                attachments.length === 0 && (
                  <Alert>
                    <AlertTitle>路由组已保存</AlertTitle>
                    <AlertDescription>
                      现在可以直接将「{selected.name}」分配给本机
                      Agent，固定入口支持免重启秒切。
                    </AlertDescription>
                    <AlertAction>
                      <ServiceBindControl
                        service={selected}
                        providers={providers}
                        catalog={catalog.data}
                        triggerVariant="primary"
                        triggerLabel="立即分配给 Agent"
                        onReload={() => void catalog.invalidate()}
                      />
                    </AlertAction>
                  </Alert>
                )}
              {draftId && modelSelection && !initialModel && (
                <Alert status="warning">
                  <AlertTitle>需要重新选择来源</AlertTitle>
                  <AlertDescription>
                    原所选模型或连接配置已变化，请在服务中重新选择。
                  </AlertDescription>
                </Alert>
              )}
              <ServiceEditor
                key={selectedId}
                tabId={selectedId}
                draftState={draftState}
                service={selected ?? null}
                initialDraft={initialDraft}
                providers={providers}
                services={services}
                onConfigureProvider={
                  canConfigureProviders
                    ? () => setProviderDraft(newProviderDraft())
                    : undefined
                }
                originStoreId={policyStore}
                onClose={() => workspace.dismiss(!!draftId && !cloneFrom)}
                onDirtyChange={workspace.setDirty}
                onSaved={(receipt) => {
                  setJustSavedId(receipt.serviceId);
                  if (draftId) {
                    workspace.open(modelServiceHref(receipt.serviceId), {
                      pin: true,
                      title: receipt.service?.name,
                    });
                    workspace.close(false);
                  }
                }}
              />
            </>
          ) : (
            <p role="status">
              {catalog.loading ? "正在读取模型服务…" : "找不到此模型服务"}
            </p>
          ))}
      </PageBody>
      <Dialog
        open={!!removing}
        onOpenChange={(open) => {
          if (!open && !busy) setRemoving(null);
        }}
      >
        <DialogContent>
          <DialogHeader>
            <DialogTitle>删除模型服务</DialogTitle>
            <DialogDescription>
              删除“{removing?.name}
              ”后不再接受新接入。已有调用版本与加密备份保留；正在被 Agent
              使用的服务会拒绝删除。
            </DialogDescription>
          </DialogHeader>
          {referenced && (
            <Alert status="warning">
              <AlertTitle>服务仍被引用</AlertTitle>
              <AlertDescription>
                <ul className="space-y-1">
                  {attachments.map((item) => (
                    <li key={item.bindingId}>
                      <a
                        className="underline"
                        href={`#/agents/${encodeURIComponent(item.agentId)}?tab=connection`}
                      >
                        {item.agentId} · 前往解绑
                      </a>
                    </li>
                  ))}
                  {parents.map((parent) => (
                    <li key={parent.id}>
                      <a
                        className="underline"
                        href={modelServiceHref(parent.id)}
                      >
                        {parent.name} · 父服务
                      </a>
                    </li>
                  ))}
                </ul>
              </AlertDescription>
            </Alert>
          )}
          <ServiceWriteFeedback operation={deletion} />
          <DialogFooter>
            <Button
              variant="tertiary"
              disabled={busy}
              onClick={() => setRemoving(null)}
            >
              取消
            </Button>
            <Button
              loading={busy}
              disabled={deletion.uncertain || referenced}
              onClick={() => void remove()}
            >
              删除服务
            </Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>
      {providerDraft && (
        <ProviderEditor
          key={providerDraft.id}
          provider={providerDraft}
          storeId={providerStoreId}
          onClose={() => setProviderDraft(null)}
          onSaved={async () => {
            await Promise.all([refreshSnapshot?.(), catalog.invalidate()]);
            setProviderDraft(null);
          }}
        />
      )}
    </Tabs>
  );
}
