import { ModelLatencyButton } from "@/features/providers/components/model-latency";
import { ExternalRoutingPolicy } from "./components/external-routing-policy";
import { useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { useServiceWrite } from "./hooks/use-service-write";
import { ServiceWriteFeedback } from "./components/service-write-feedback";
import { ModelServiceOperationRecovery } from "./components/operation-recovery";
import type { ColumnDef } from "@tanstack/react-table";
import { Alert, AlertDescription, AlertTitle } from "@/components/ui/alert";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { DataTable, useDataTable } from "@/shared/ui/data-table";
import {
  InfoItem,
  InfoItemContent,
  InfoItemDescription,
  InfoItemLeading,
  InfoItemTitle,
} from "@/components/ui/info-item";
import { EntityMark } from "@/shared/ui/entity-mark";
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
import { ServiceCandidates } from "./components/service-candidates";
import { ConnectionEmpty } from "@/shared/ui/connection-empty";
import { modelServiceHref } from "./navigation";
import { ProviderEditor } from "@/features/providers/components/provider-editor";
import {
  ServiceEditor,
  type ServiceEditorDraftState,
} from "./components/service-editor";
import {
  commonCapabilities,
  serviceDraft,
  defaultCapabilities,
  defaultRoutingPolicy,
  type ModelServiceDraft,
  type ModelService,
  type ModelServiceCatalog,
} from "./types";

type Row = {
  service: ModelService;
  connections: number;
  routingStatus: string[];
  configurationUnknown: boolean;
};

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
    counts.cooling ? `${counts.cooling} 个模型来源冷却中` : "",
    counts.waitingForProbe
      ? `${counts.waitingForProbe} 个模型来源待恢复探测`
      : "",
    counts.probing ? `${counts.probing} 个模型来源恢复探测中` : "",
    counts.unknown || entries.length < service.models.length
      ? "冷却状态未知"
      : "",
  ].filter(Boolean);
}

const columns: ColumnDef<Row>[] = [
  {
    id: "service",
    header: "模型服务",
    size: 206,
    cell: ({ row }) => {
      const { service } = row.original;
      const providers = new Set(
        service.models.filter((m) => !m.child).map((m) => m.provider.id),
      ).size;
      const children = service.models.filter((m) => m.child).length;
      const leadModel =
        service.models.find((m) => m.id === service.defaultModelId)?.name ??
        service.models[0]?.name ??
        service.name;
      return (
        <InfoItem className="px-0 py-0">
          <InfoItemLeading className="size-6 rounded-md bg-surface-raised">
            <EntityMark kind="model" name={leadModel} size={16} />
          </InfoItemLeading>
          <InfoItemContent>
            <InfoItemTitle>
              <a
                href={modelServiceHref(service.id)}
                data-workspace-resource
                data-workspace-title={service.name}
                className="block max-w-56 truncate font-medium hover:underline"
                title={service.name}
              >
                {service.name}
              </a>
            </InfoItemTitle>
            <InfoItemDescription>
              {[
                `版本 ${service.revision}`,
                providers ? `${providers} 个 Provider` : "",
                children ? `${children} 个子服务` : "",
              ]
                .filter(Boolean)
                .join(" · ")}
            </InfoItemDescription>
          </InfoItemContent>
        </InfoItem>
      );
    },
  },
  {
    id: "models",
    header: "可选模型",
    size: 220,
    cell: ({ row }) => {
      const names = row.original.service.models.map((m) => m.name).join(" · ");
      return (
        <span className="block max-w-52 truncate text-label" title={names}>
          默认 · {names}
        </span>
      );
    },
  },
  {
    id: "default",
    header: "默认目标",
    size: 140,
    cell: ({ row }) => {
      const model =
        row.original.service.models.find(
          (m) => m.id === row.original.service.defaultModelId,
        )?.name ?? "未知";
      return (
        <span className="block max-w-32 truncate text-body" title={model}>
          {model}
        </span>
      );
    },
  },
  {
    id: "capabilities",
    header: "默认入口能力",
    size: 154,
    cell: ({ row }) => {
      const c = commonCapabilities(row.original.service);
      return (
        <div className="space-y-1 text-label">
          <p>{c.contextWindow.toLocaleString()} Token 上下文</p>
          <p className="text-fg-muted">
            文本{c.tools ? " / 标准工具" : ""} · 思考控制关闭
          </p>
        </div>
      );
    },
  },
  {
    id: "policy",
    header: "路由策略",
    size: 168,
    cell: ({ row }) => {
      const status = row.original.routingStatus.join(" · ") || "来源无冷却记录";
      return (
        <div className="max-w-40 space-y-0.5 text-label">
          <Badge
            size="sm"
            status={row.original.routingStatus.length ? "warning" : "neutral"}
          >
            {row.original.service.routingPolicy?.enabled
              ? "优先级与回退"
              : "仅首选目标"}
          </Badge>
          <p className="truncate text-fg-muted" title={status}>
            {status}
          </p>
        </div>
      );
    },
  },
  {
    id: "connections",
    header: "Agent 目录",
    size: 130,
    cell: ({ row }) => (
      <Badge status={row.original.configurationUnknown ? "warning" : "neutral"}>
        {row.original.connections} 个目录引用
        {row.original.configurationUnknown ? " · 有配置未知" : ""}
      </Badge>
    ),
  },
];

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
  const removingStore = useRef<string | undefined>(undefined);
  const deletion = useServiceWrite(() => {
    setRemoving(null);
    workspace.close();
  });
  const { busy, reset: resetDeletion } = deletion;
  const rows = useMemo(
    () =>
      (catalog.data?.services ?? []).map((service) => ({
        service,
        routingStatus: routingStatus(service, catalog.data?.routingHealth),
        connections:
          catalog.data?.attachments.filter(
            (a) => a.serviceId === service.id && a.referenced,
          ).length ?? 0,
        configurationUnknown:
          catalog.data?.attachments.some(
            (a) => a.serviceId === service.id && a.configurationUnknown,
          ) ?? false,
      })),
    [catalog.data],
  );
  const { table } = useDataTable({
    data: rows,
    columns,
    getRowId: (row) => row.service.id,
    manualPagination: true,
    enableRowSelection: false,
    enableSorting: false,
    enableHiding: false,
  });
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
    ) : catalog.data && (!catalog.error || rows.length > 0) ? (
      <div
        className="min-w-0 space-y-3"
        role="region"
        aria-label="模型服务列表"
      >
        {rows.map(({ service }) => (
          <ServiceCandidates
            key={service.id}
            service={service}
            health={catalog.error ? undefined : catalog.data?.routingHealth}
          />
        ))}
        {rows.length > 0 ? (
          <details className="space-y-2">
            <summary className="cursor-pointer text-label text-fg-muted">
              服务配置摘要
            </summary>
            <DataTable
              table={table}
              aria-label="服务配置摘要"
              role="region"
              showPagination={false}
            />
          </details>
        ) : (
          <ConnectionEmpty
            compact
            icon="list-checks"
            title="尚未创建模型服务"
            description={
              needsProvider
                ? "添加一个供应商并启用模型后，即可创建服务。"
                : undefined
            }
          />
        )}
      </div>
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
                  <Badge>rev#{selected.revision}</Badge>
                  <span className="text-label text-fg-muted">
                    {routingStatus(selected, catalog.data?.routingHealth).join(
                      " · ",
                    )}
                  </span>
                  <div className="flex flex-wrap items-center gap-2">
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
