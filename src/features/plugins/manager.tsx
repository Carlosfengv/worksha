import { useEffect, useMemo, useRef, useState } from "react";
import {
  Accordion,
  AccordionContent,
  AccordionItem,
  AccordionTrigger,
} from "@/components/ui/accordion";
import { Alert, AlertDescription, AlertTitle } from "@/components/ui/alert";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Checkbox } from "@/components/ui/checkbox";
import {
  PageActions,
  PageAside,
  PageBody,
  PageColumns,
  PageContentHeader,
  PagePrimary,
  PageTitle,
} from "@/components/ui/page-layout";
import { useIcon } from "@/lib/icon-context";
import { TabItem, Tabs, TabsList } from "@/components/ui/tabs";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import type { Provider } from "@/features/providers/types";
import { ProviderOperationRecovery } from "@/features/providers/components/provider-operation-recovery";
import { useSharedRead, useSharedQuery } from "@/shared/hooks/use-shared-read";
import {
  modelServicesResource,
  routingPoliciesResource,
} from "@/features/model-services/queries";
import { routingPolicyApi } from "@/features/model-services/api";
import {
  pluginDirectoryResource,
  fullPluginDirectoryResource,
  builtinPluginResource,
} from "./queries";
import { agentOnboardingApi, pluginsApi, fullPluginsApi } from "./api";
import { useOnboardingPreview } from "./agent-onboarding-dialog";
import { OnboardingPathList } from "./onboarding-paths";
import type { OnboardingApplyResult } from "./onboarding-types";
import { PluginControls } from "./controls";
import { PluginOptionalDependencies } from "./optional-dependencies";
import { PluginOperationHistory } from "./advanced-controls";
import { PluginDiagnosticsPanel } from "./diagnostics-panel";
import { FullPluginManager } from "./full-manager";
import { BuiltinPluginManager, BuiltinSupportTable } from "./builtin-manager";
import {
  PluginCenterCatalog,
  type CenterSelection,
  type CenterUserState,
} from "./center-catalog";
import {
  PluginAdmissionRules,
  PluginUpload,
  type UploadedPluginIdentity,
} from "./upload";
import { PluginAuthoringDialog } from "./authoring-dialog";
import { systemPluginPresentation } from "./scenarios";
import { systemAgentPlugins, type SystemFeature } from "./system-features";
import { PackageFacts, PluginFacts } from "./plugin-facts";
import type { StateAction } from "./types";
import { backendReadEpoch } from "@/shared/lib/backend-recovery";
import {
  ANTIGRAVITY_PLUGIN_ID,
  sourceCatalogEntries,
  nativeHistoryKind,
  historyScope,
} from "./bundled-sources";
import { domainApi } from "@/features/domain/api";
import { pluginViewHref } from "./navigation";

type ConfirmationInput = CenterUserState & { action?: StateAction };
type Confirmation = ConfirmationInput & {
  name: string;
  epoch: symbol;
  storeId?: string;
};
const actionNames: Record<StateAction, string> = {
  enable: "启用",
  disable: "停用",
  remove: "卸载此版本",
  rollback: "回退上一版本",
  "revoke-grants": "撤销资源授权",
  "revoke-publisher": "撤销发布者信任",
};
export function PluginManager({
  providers,
  initialScene,
  systemFeatures = [],
  refreshSnapshot,
}: {
  providers: Provider[];
  initialScene?: string;
  systemFeatures?: SystemFeature[];
  refreshSnapshot?: () => Promise<void>;
}) {
  const Close = useIcon("x");
  const Refresh = useIcon("rotate-ccw");
  const general = useSharedRead(pluginDirectoryResource);
  const platform = usePlatformDirectory(general.data);
  const source = useSharedRead(fullPluginDirectoryResource);
  const sourceEntries = useMemo(
    () => sourceCatalogEntries(source.data?.items ?? []),
    [source.data],
  );
  const builtinState = useSharedRead(builtinPluginResource);
  const features = [
    ...systemFeatures,
    ...systemAgentPlugins(builtinState.data?.host.plugins ?? []),
  ];
  const models = useSharedRead(
    modelServicesResource,
    !builtinState.data ||
      !!builtinState.data.host.plugins.find(
        (p) => p.id === "builtin.model-services",
      )?.runtimeActive,
  );
  const storeId =
    builtinState.data?.storeId ??
    (models.error ? undefined : models.data?.writeProtocol?.storeId);
  const providersActive =
    !builtinState.error &&
    !!builtinState.data?.host.plugins.find(
      (plugin) => plugin.id === "builtin.providers",
    )?.runtimeActive;
  const policy = useSharedQuery(
    routingPoliciesResource,
    storeId ?? "",
    !!storeId,
  );
  const [catalogReset, setCatalogReset] = useState(0);
  const [category, setCategory] = useState("all");
  const [origin, setOrigin] = useState("all");
  const [selected, setSelected] = useState<CenterSelection | null>(null);
  const [confirmation, setConfirmation] = useState<Confirmation | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const gate = useRef(false);
  const confirm = (input: ConfirmationInput) => {
    const packages =
      input.kind === "plugin"
        ? general.data?.items
        : input.kind === "source"
          ? sourceEntries
          : policy.data?.packages;
    const source = packages?.find(({ digest }) => digest === input.digest);
    const name =
      source && ("name" in source ? source.name : source.manifest.displayName);
    setConfirmation({
      ...input,
      name: name ?? input.pluginId,
      epoch: backendReadEpoch(),
      storeId,
    });
  };
  const confirmationAction =
    confirmation &&
    (confirmation.action ?? (confirmation.enabled ? "enable" : "disable"));
  const bundledOnboardingKind: "antigravity" | "dsh" | null =
    confirmation?.kind === "source" && confirmationAction === "enable"
      ? confirmation.pluginId === ANTIGRAVITY_PLUGIN_ID
        ? "antigravity"
        : confirmation.pluginId === "net.worksha.dsh-desktop"
          ? "dsh"
          : null
      : null;
  const onboardingPreview = useOnboardingPreview(
    bundledOnboardingKind ? { kind: bundledOnboardingKind } : null,
    !!bundledOnboardingKind,
  );
  const nativeKind =
    bundledOnboardingKind &&
    confirmation &&
    nativeHistoryKind(confirmation.pluginId, confirmation.digest);
  const [optNative, setOptNative] = useState(false);
  const [optInstallBridge, setOptInstallBridge] = useState(false);
  const [optAuthorizeDefault, setOptAuthorizeDefault] = useState(false);
  const [optEnableUnified, setOptEnableUnified] = useState(true);
  const [optPersistWatch, setOptPersistWatch] = useState(true);
  const [optPersistMetadata, setOptPersistMetadata] = useState(false);
  const [onboardingResult, setOnboardingResult] =
    useState<OnboardingApplyResult | null>(null);
  useEffect(() => {
    if (!bundledOnboardingKind) {
      setOptNative(false);
      setOptInstallBridge(false);
      setOptAuthorizeDefault(false);
      setOptEnableUnified(true);
      setOptPersistWatch(true);
      setOptPersistMetadata(false);
      setOnboardingResult(null);
      return;
    }
    const preview = onboardingPreview.preview;
    if (!preview) {
      setOptInstallBridge(false);
      setOptAuthorizeDefault(false);
      return;
    }
    setOptInstallBridge(false);
    setOptAuthorizeDefault(false);
    setOptEnableUnified(preview.canAuthorizeDefaultSource);
    setOptPersistWatch(preview.canPersistWatch);
  }, [bundledOnboardingKind, onboardingPreview.preview]);
  const refresh = async () => {
    await Promise.all([
      builtinPluginResource.invalidate(),
      models.invalidate(),
      general.invalidate(),
      source.invalidate(),
      ...(storeId ? [policy.invalidate()] : []),
    ]);
  };
  const uploaded = async (identity: UploadedPluginIdentity) => {
    await refresh();
    setCategory("all");
    setOrigin("all");
    setSelected({ kind: identity.kind, id: identity.digest });
    setCatalogReset((value) => value + 1);
  };
  const change = async () => {
    if (!confirmation || gate.current) return;
    gate.current = true;
    setBusy(true);
    setError(null);
    const action =
      confirmation.action ?? (confirmation.enabled ? "enable" : "disable");
    const pkg = {
      pluginId: confirmation.pluginId,
      digest: confirmation.digest,
    };
    try {
      if (confirmation.epoch !== backendReadEpoch())
        throw Error("后台连接或功能状态已变化，请重新读取插件并核对操作。");
      if (confirmation.kind === "plugin")
        await pluginsApi.change({ ...pkg, action });
      else if (confirmation.kind === "source") {
        if (nativeKind && optNative) {
          await domainApi.connectNativeHistory(pkg);
        } else if (
          bundledOnboardingKind &&
          (optInstallBridge || optAuthorizeDefault)
        ) {
          const outcome = await agentOnboardingApi.apply({
            pluginId: pkg.pluginId,
            digest: pkg.digest,
            installBridge:
              bundledOnboardingKind === "antigravity" && optInstallBridge,
            authorizeDefaultSource: optAuthorizeDefault,
            enableUnifiedDisplay: optAuthorizeDefault && optEnableUnified,
            persistWatch:
              optAuthorizeDefault && optEnableUnified && optPersistWatch,
            persistMetadata:
              optAuthorizeDefault && optEnableUnified && optPersistMetadata,
          });
          setOnboardingResult(outcome);
          if (!outcome.completed) {
            return;
          }
        } else {
          await fullPluginsApi.change({ package: pkg, action });
        }
      } else {
        if (!storeId || storeId !== confirmation.storeId)
          throw Error("后台插件配置尚未读取，请刷新后重试。");
        await routingPolicyApi.perform({
          kind: "state",
          storeId,
          package: pkg,
          action,
        });
      }
      setConfirmation(null);
    } catch (reason) {
      setError(reason instanceof Error ? reason.message : String(reason));
      setConfirmation(null);
    } finally {
      await refresh();
      setBusy(false);
      gate.current = false;
    }
  };
  const current =
    selected?.kind === "plugin"
      ? general.data?.items.find((p) => p.digest === selected.id)
      : undefined;
  const currentPolicy =
    selected?.kind === "policy"
      ? policy.data?.packages.find((p) => p.digest === selected.id)
      : undefined;
  const confirmationUnavailable =
    !!confirmation &&
    (confirmation.epoch !== backendReadEpoch() ||
      (confirmation.kind === "plugin" && !!general.error) ||
      (confirmation.kind === "source" && !!source.error) ||
      (confirmation.kind === "policy" &&
        (!!policy.error || !storeId || storeId !== confirmation.storeId)));
  const problems = [
    !models.error &&
      !models.loading &&
      !storeId &&
      "当前后台未提供完整的插件目录兼容信息",
    general.error && `上传插件目录：${general.error}`,
    source.error && `数据插件目录：${source.error}`,
    (models.error || policy.error) &&
      `策略插件目录：${models.error ?? policy.error}`,
  ].filter(Boolean);
  return (
    <>
      <PageContentHeader className="justify-start gap-x-3 px-3.5 py-1.5">
        <PageTitle>插件中心</PageTitle>
        <div className="order-last min-w-0 basis-full lg:order-none lg:basis-auto">
          <Tabs
            value={category}
            onValueChange={(value) => {
              setCategory(value);
              setOrigin("all");
            }}
            variant="segment"
            color="default"
            className="min-w-0"
          >
            <TabsList
              aria-label="插件类别"
              className="m-0 max-w-full rounded-lg bg-surface-raised p-0.5"
            >
              <TabItem value="all" label="全部" />
              <TabItem value="system" label="系统模块" />
              <TabItem value="policy" label="路由策略" />
              <TabItem value="extensions" label="数据源与槽位" />
            </TabsList>
          </Tabs>
        </div>
        <PageActions>
          <PluginUpload
            storeId={storeId}
            installedPackage={(kind, id) => {
              const packages =
                kind === "plugin"
                  ? general.data?.items
                  : kind === "source"
                    ? source.data?.items
                    : policy.data?.packages;
              return packages?.find((item) => item.manifest.id === id);
            }}
            onUploaded={uploaded}
            disabled={busy || !!confirmation}
            onBusyChange={setBusy}
          />
          <PluginAuthoringDialog disabled={busy || !!confirmation} />
          <Button
            variant="tertiary"
            size="sm"
            leadingIcon={Refresh}
            disabled={busy}
            onClick={() => void refresh()}
          >
            重新读取插件
          </Button>
        </PageActions>
      </PageContentHeader>
      <PageBody className="relative max-w-none space-y-3">
        <div className="space-y-2 px-3.5 pt-2 empty:hidden">
          {general.data?.diagnostics?.archivedDatabases && (
            <Alert>
              <AlertTitle>旧插件数据库已保留备查</AlertTitle>
              <AlertDescription>
                如需继续使用原扩展，请在当前插件中心重新安装并核对授权。
              </AlertDescription>
            </Alert>
          )}
          {general.data?.developmentMode && (
            <p className="text-label text-warning-fg">
              当前为显式插件开发模式，允许未签名开发包。
            </p>
          )}
          {problems.length > 0 && (
            <Alert>
              <AlertTitle>部分插件目录暂不可用</AlertTitle>
              <AlertDescription>
                {problems.join("；")}。保留已读取条目，不能视为完整列表。
              </AlertDescription>
            </Alert>
          )}
          {error && (
            <Alert>
              <AlertTitle>插件操作未完成</AlertTitle>
              <AlertDescription>{error}</AlertDescription>
            </Alert>
          )}
          {!!builtinState.data && !providersActive && (
            <ProviderOperationRecovery
              storeId={builtinState.error ? undefined : storeId}
              onUpdated={refreshSnapshot ?? refresh}
              allowRetry={false}
            />
          )}
        </div>
        <BuiltinPluginManager
          refreshSnapshot={refreshSnapshot}
          externalBusy={busy}
          describePlugin={(plugin) =>
            features.find((feature) => feature.id === plugin.id)?.name ??
            systemPluginPresentation(plugin).title
          }
          renderCatalog={(system, loading) => (
            <PageColumns
              asideWidth={393}
              columnsAt="xl"
              className="items-stretch gap-0"
            >
              <PagePrimary>
                <PluginCenterCatalog
                  key={catalogReset}
                  features={features}
                  systemRows={system}
                  initialScene={catalogReset ? undefined : initialScene}
                  category={category}
                  origin={origin}
                  onOriginChange={setOrigin}
                  plugins={general.data?.items ?? []}
                  sources={sourceEntries}
                  policies={policy.data?.packages ?? []}
                  loading={
                    loading ||
                    general.loading ||
                    source.loading ||
                    models.loading ||
                    policy.loading
                  }
                  uploadsUnavailable={!!general.error || general.loading}
                  sourceUnavailable={!!source.error || source.loading}
                  policyUnavailable={
                    !!policy.error || !storeId || policy.loading
                  }
                  busy={busy || !!confirmation}
                  selected={selected}
                  onSelect={setSelected}
                  onUserToggle={confirm}
                />
              </PagePrimary>
              {(selected?.kind === "system" ||
                Boolean(current) ||
                selected?.kind === "source" ||
                Boolean(currentPolicy)) && (
                <PageAside
                  aria-label="插件详情"
                  className="relative space-y-3 border-t border-border px-3.5 py-3 xl:border-s xl:border-t-0"
                >
                  <Button
                    variant="ghost"
                    size="xs"
                    iconOnly
                    className="absolute end-2 top-2"
                    aria-label="收起插件详情"
                    onClick={() => setSelected(null)}
                  >
                    <Close aria-hidden="true" />
                  </Button>
                  {selected?.kind === "system" &&
                    features
                      .filter((feature) => feature.id === selected.id)
                      .map((feature) => (
                        <article
                          key={feature.id}
                          className="space-y-3"
                          aria-label="功能详情"
                        >
                          <h3
                            className="truncate pe-8 text-body font-medium"
                            title={feature.name}
                          >
                            {feature.name}
                          </h3>
                          <p className="text-label text-fg-muted">
                            {feature.purpose}
                          </p>
                          {system
                            .filter(({ plugin }) => plugin.id === feature.id)
                            .map(({ plugin }) => (
                              <PluginFacts
                                key={plugin.id}
                                id={plugin.id}
                                capabilities={plugin.capabilities.map(
                                  ({ address }) =>
                                    `${address.name}@${address.version}`,
                                )}
                                runtime={`${plugin.executionKind} · 随应用分发`}
                                requires={plugin.requires.map(
                                  ({ name, version }) => `${name}@${version}`,
                                )}
                                sandbox={feature.conditions}
                              />
                            ))}
                          {!system.some(
                            ({ plugin }) => plugin.id === feature.id,
                          ) && (
                            <p className="text-label text-fg-muted">
                              使用条件：{feature.conditions}
                            </p>
                          )}
                          <p className="text-label font-medium">
                            进入「{feature.name}」页面后可使用的操作
                          </p>
                          <ul className="list-disc space-y-1 pl-5 text-label">
                            {feature.operations.map((operation) => (
                              <li key={operation}>{operation}</li>
                            ))}
                          </ul>
                          {system
                            .filter((row) => row.plugin.id === feature.id)
                            .map((row) => (
                              <div
                                className="flex flex-wrap gap-2"
                                key={row.plugin.id}
                              >
                                {row.plugin.runtimeActive && (
                                  <Button variant="secondary" asChild>
                                    <a href={feature.href}>
                                      打开{feature.name}
                                    </a>
                                  </Button>
                                )}
                                {row.locked ? (
                                  <p className="text-label text-fg-muted">
                                    登录保护已开启，无法关闭或卸载。
                                  </p>
                                ) : (
                                  <Button
                                    variant="tertiary"
                                    disabled={row.disabled || busy}
                                    onClick={() =>
                                      row.installed
                                        ? row.toggle(!row.plugin.runtimeActive)
                                        : row.install()
                                    }
                                  >
                                    {row.installed
                                      ? row.plugin.runtimeActive
                                        ? "停用"
                                        : "启用"
                                      : "安装并启用"}
                                  </Button>
                                )}
                                {row.installed && !row.locked && (
                                  <Button
                                    variant="tertiary"
                                    disabled={row.disabled || busy}
                                    onClick={row.remove}
                                  >
                                    卸载
                                  </Button>
                                )}
                              </div>
                            ))}
                          <p className="text-label text-fg-muted">
                            启停和卸载会先检查依赖。卸载保留历史数据与配置，系统自带版本可重新安装；不会改动原始文件或终止外部
                            Agent。
                          </p>
                          {feature.supportScenes.length > 0 && (
                            <details className="space-y-3 text-label">
                              <summary className="cursor-pointer">
                                内部支撑（开发者信息）
                              </summary>
                              <p className="text-fg-muted">
                                以下为当前功能相关的只读支撑。停用业务功能会回收归属它的支撑；共享数据与其他功能按依赖分别处理。
                              </p>
                              <BuiltinSupportTable
                                rows={system.filter((row) =>
                                  systemPluginPresentation(
                                    row.plugin,
                                  ).scenes.some((scene) =>
                                    feature.supportScenes.includes(scene),
                                  ),
                                )}
                              />
                            </details>
                          )}
                        </article>
                      ))}
                  {current && (
                    <article className="space-y-3" aria-label="插件详情">
                      <h3
                        className="truncate pe-8 text-body font-medium"
                        title={`${current.manifest.displayName} · ${current.manifest.version}`}
                      >
                        {current.manifest.displayName} ·{" "}
                        {current.manifest.version}
                      </h3>
                      <p className="text-label text-fg-muted">
                        用户上传 · 发布者：{current.manifest.publisher}
                      </p>
                      <PackageFacts
                        manifest={current.manifest}
                        signingKey={current.signingKey}
                      />
                      <fieldset disabled={!!general.error}>
                        <PluginControls
                          key={current.digest}
                          status={current}
                          providers={providers}
                          onChanged={() => void refresh()}
                        />
                      </fieldset>
                      <PluginOptionalDependencies
                        status={current}
                        catalog={general.data?.contributions}
                        error={general.data?.contributionsError}
                      />
                      <PluginDiagnosticsPanel
                        status={current}
                        diagnostics={general.data?.diagnostics}
                        unavailable={
                          !!general.error || !!general.data?.diagnosticsError
                        }
                      />
                      {platform.data?.items
                        .filter((item) => item.digest === current.digest)
                        .map((item) => (
                          <PlatformControls key={item.digest} plugin={item} />
                        ))}
                      <div className="flex flex-wrap gap-3">
                        {current.manifest.views?.map((view) => (
                          <Button key={view.id} variant="link" asChild>
                            <a
                              href={pluginViewHref(
                                current.manifest.id,
                                view.id,
                              )}
                            >
                              打开{view.title}
                            </a>
                          </Button>
                        ))}
                      </div>
                      <details className="text-label">
                        <summary className="cursor-pointer">开发者信息</summary>
                        <p className="break-all text-fg-muted">
                          {current.manifest.id}
                          <br />
                          摘要：{current.digest}
                          <br />
                          公钥：{current.signingKey ?? "未签名开发包"}
                        </p>
                      </details>
                    </article>
                  )}
                  {selected?.kind === "source" && (
                    <FullPluginManager
                      key={selected.id}
                      selectedDigest={selected.id}
                      detailsOnly
                    />
                  )}
                  {currentPolicy && (
                    <article className="space-y-3" aria-label="插件详情">
                      <h3
                        className="truncate pe-8 text-body font-medium"
                        title={`${currentPolicy.manifest.displayName} · ${currentPolicy.manifest.version}`}
                      >
                        {currentPolicy.manifest.displayName} ·{" "}
                        {currentPolicy.manifest.version}
                      </h3>
                      <p className="text-label text-fg-muted">
                        用户上传 · 发布者：{currentPolicy.manifest.publisher}
                        。仅对有限模型候选排序；启用后需在模型服务中绑定。
                      </p>
                      <PackageFacts
                        manifest={currentPolicy.manifest}
                        signingKey={currentPolicy.signingKey}
                      />
                      <div className="flex flex-wrap gap-2">
                        {(Object.keys(actionNames) as StateAction[]).map(
                          (action) => (
                            <Button
                              key={action}
                              variant="tertiary"
                              disabled={busy || !storeId || !!policy.error}
                              onClick={() =>
                                confirm({
                                  kind: "policy",
                                  pluginId: currentPolicy.manifest.id,
                                  digest: currentPolicy.digest,
                                  enabled: action === "enable",
                                  action,
                                })
                              }
                            >
                              {actionNames[action]}
                            </Button>
                          ),
                        )}
                        <Button variant="link" asChild>
                          <a href="#/model-services">配置模型服务绑定</a>
                        </Button>
                      </div>
                    </article>
                  )}
                </PageAside>
              )}
            </PageColumns>
          )}
        />
        <div className="space-y-3 px-3.5 pb-3.5">
          <PluginOperationHistory />
          <Accordion type="multiple" className="w-full">
            <AccordionItem value="admission-rules">
              <AccordionTrigger>插件安全边界与准入说明</AccordionTrigger>
              <AccordionContent>
                <p className="mb-3 text-label text-fg-muted">
                  开关显示最近读取的实际运行状态，确认成功后才会切换。插件启用、来源授权和模型连接分别管理。停用本机来源会撤销读取授权，再次启用后需重新授权。
                </p>
                <PluginAdmissionRules />
              </AccordionContent>
            </AccordionItem>
          </Accordion>
        </div>
      </PageBody>
      <Dialog
        open={!!confirmation}
        onOpenChange={(open) => !open && !busy && setConfirmation(null)}
      >
        <DialogContent size={bundledOnboardingKind ? "lg" : undefined}>
          <DialogHeader>
            <DialogTitle>
              {confirmation && confirmationAction
                ? `确认${actionNames[confirmationAction]}「${confirmation.name}」`
                : "确认插件操作"}
            </DialogTitle>
            <DialogDescription>
              {bundledOnboardingKind
                ? "确认后将启用随附来源。可选原生历史或桥接快照，也可以稍后在 Agent 详情中授权。"
                : "启用时检查兼容性并初始化。停用或卸载后，此插件的入口和数据会从业务页面隐藏，原文件和账户保留。停用、卸载或撤权会撤销相关资源授权。撤销发布者信任也会影响该发布者的其他插件。"}
            </DialogDescription>
          </DialogHeader>
          {bundledOnboardingKind && (
            <div className="max-h-[55vh] space-y-3 overflow-y-auto pr-1">
              {nativeKind && (
                <label className="flex items-start gap-2 rounded-lg border border-border p-3 text-label">
                  <Checkbox
                    checked={optNative}
                    disabled={busy}
                    onCheckedChange={(v) => {
                      setOptNative(v === true);
                      setOptInstallBridge(false);
                      setOptAuthorizeDefault(false);
                    }}
                  />
                  <span>
                    授权直接读取{historyScope(nativeKind)}
                    ，在本机统一展示并在重启后继续同步。无需桥接，替换原有快照授权，可随时撤权。
                  </span>
                </label>
              )}
              {!optNative && (
                <OnboardingPathList
                  preview={onboardingPreview.preview}
                  loading={onboardingPreview.loading}
                  error={onboardingPreview.error}
                  onRecheck={() => void onboardingPreview.reload()}
                />
              )}
              {!optNative && onboardingPreview.preview && (
                <div className="space-y-2 rounded-lg border border-border p-3">
                  <p className="text-label font-medium text-fg-default">
                    可选桥接与快照授权
                  </p>
                  {bundledOnboardingKind === "antigravity" && (
                    <label className="flex items-start gap-2 text-label">
                      <Checkbox
                        checked={optInstallBridge}
                        disabled={
                          busy || !onboardingPreview.preview.canInstallBridge
                        }
                        onCheckedChange={(v) => setOptInstallBridge(v === true)}
                      />
                      <span>
                        {onboardingPreview.preview.bridgeAlreadyInstalled
                          ? "同步最新随附的 Antigravity 只读桥接插件"
                          : "自动安装随附的 Antigravity 只读桥接插件"}
                      </span>
                    </label>
                  )}
                  <label className="flex items-start gap-2 text-label">
                    <Checkbox
                      checked={optAuthorizeDefault}
                      disabled={
                        busy ||
                        !onboardingPreview.preview.canAuthorizeDefaultSource
                      }
                      onCheckedChange={(v) =>
                        setOptAuthorizeDefault(v === true)
                      }
                    />
                    <span>
                      {bundledOnboardingKind === "antigravity"
                        ? "初始化并授权读取默认只读快照（facts.jsonl）"
                        : onboardingPreview.preview.defaultSourceReady
                          ? "直接授权读取默认只读快照（facts.jsonl）"
                          : "默认快照尚未生成（启用后可按指引安装桥接或手动选择文件）"}
                    </span>
                  </label>
                  {optAuthorizeDefault && (
                    <div className="space-y-2 pl-6">
                      <label className="flex items-start gap-2 text-label">
                        <Checkbox
                          checked={optEnableUnified}
                          disabled={busy}
                          onCheckedChange={(v) =>
                            setOptEnableUnified(v === true)
                          }
                        />
                        <span>同时加入统一会话展示</span>
                      </label>
                      {optEnableUnified &&
                        onboardingPreview.preview.canPersistWatch && (
                          <label className="flex items-start gap-2 text-label">
                            <Checkbox
                              checked={optPersistWatch}
                              disabled={busy}
                              onCheckedChange={(v) =>
                                setOptPersistWatch(v === true)
                              }
                            />
                            <span>允许应用重启后继续自动读取并监听此文件</span>
                          </label>
                        )}
                      {optEnableUnified && (
                        <label className="flex items-start gap-2 text-label">
                          <Checkbox
                            checked={optPersistMetadata}
                            disabled={busy}
                            onCheckedChange={(v) =>
                              setOptPersistMetadata(v === true)
                            }
                          />
                          <span>保存会话元数据</span>
                        </label>
                      )}
                    </div>
                  )}
                </div>
              )}
              {onboardingResult && !onboardingResult.completed && (
                <Alert>
                  <AlertTitle>部分步骤未能完成</AlertTitle>
                  <AlertDescription>
                    <ul className="mt-1 space-y-1">
                      {onboardingResult.steps.map((step) => (
                        <li
                          key={step.id}
                          className="flex flex-wrap items-center gap-1.5 text-label"
                        >
                          <Badge
                            size="sm"
                            status={
                              step.status === "done" ? "success" : "warning"
                            }
                          >
                            {step.status === "done" ? "已完成" : "失败"}
                          </Badge>
                          <span>{step.label}</span>
                          {step.detail && (
                            <span className="text-fg-muted">
                              · {step.detail}
                            </span>
                          )}
                        </li>
                      ))}
                    </ul>
                  </AlertDescription>
                </Alert>
              )}
            </div>
          )}
          {confirmation?.kind === "policy" &&
            (confirmationAction === "disable" ||
              confirmationAction === "remove") && (
              <p className="text-body">已绑定服务将停止调用此策略。</p>
            )}
          {confirmationUnavailable && (
            <p role="alert" className="text-label text-warning-fg">
              插件目录或后台已变化，请关闭弹层并重新读取后核对。
            </p>
          )}
          <DialogFooter className="flex-wrap gap-2">
            {bundledOnboardingKind && (
              <Button
                variant="tertiary"
                size="sm"
                disabled={busy}
                onClick={() =>
                  void (
                    bundledOnboardingKind === "antigravity"
                      ? fullPluginsApi.openAntigravityBridge()
                      : fullPluginsApi.openDshBridges()
                  ).catch((reason) =>
                    setError(
                      reason instanceof Error ? reason.message : String(reason),
                    ),
                  )
                }
              >
                打开桥接文件夹
              </Button>
            )}
            <Button
              variant="ghost"
              disabled={busy}
              onClick={() => setConfirmation(null)}
            >
              取消
            </Button>
            <Button
              loading={busy}
              disabled={confirmationUnavailable}
              onClick={() => void change()}
            >
              确认操作
            </Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>
    </>
  );
}
import { PlatformControls } from "./platform-controls";
import { usePlatformDirectory } from "./platform-directory";
