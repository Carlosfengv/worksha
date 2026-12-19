import { connectionProfile } from "@/shared/types/agent-connection";
import { useEffect, useState } from "react";
import { Alert, AlertDescription, AlertTitle } from "@/components/ui/alert";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import {
  DetailList,
  DetailListItem,
  DetailListLabel,
  DetailListValue,
} from "@/components/ui/detail-list";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import { providersApi } from "@/features/providers/api";
import { LocalTokenRecovery } from "@/features/providers/components/local-token-recovery";
import { ConfigCleanupNotice } from "@/features/providers/components/provider-config-details";
import {
  captureLocalTokenSource,
  LocalTokenPreparationError,
  requireLocalTokenSource,
  type LocalTokenSource,
} from "@/features/providers/local-token-operation";
import { useLocalTokenError } from "@/features/providers/hooks/use-local-token-error";
import {
  dynamicBindingFor,
  type NativeConfig,
} from "@/features/providers/types";
import { DesktopError } from "@/shared/lib/desktop-command";
import type {
  Provider,
  ProviderStatus,
  ProviderTransaction,
} from "@/features/providers/types";
import { agentProducts, type AgentProductId } from "@/shared/types/agent";
import { modelServicesApi } from "../api";
import {
  serviceAvailabilityText,
  commonCapabilities,
  defaultContextWindow,
  type AgentConnectionPlan,
  type ConnectionInventory,
  type ModelService,
  type ModelServiceCatalog,
  type ModelServiceRebindResult,
} from "../types";
import { AgentConnectionPicker } from "./agent-connection-picker";

function serviceDestinations(service: ModelService) {
  const policy = service.routingPolicy;
  const targets = service.models.flatMap(({ id, provider, name, child }) => {
    if (policy?.enabled && policy.disabledModels?.includes(id)) return [];
    if (child) return [`子服务「${name}」（沿用已发布版本）`];
    const pool = policy?.accountPools?.find((entry) => entry.modelId === id);
    const account = pool?.accounts.length
      ? `已授权账号池 · ${pool.accounts.length} 个账号`
      : provider.credentialLabel;
    // Credentials, path fragments and query strings must not enter the confirmation.
    let host;
    try {
      host = new URL(provider.endpoint).host;
    } catch {
      host = "地址待核对";
    }
    return [[provider.name, host, account].filter(Boolean).join(" · ")];
  });
  return [...new Set(targets)].join("、");
}

export function AgentServiceControl({
  agentId,
  agentProductId = "",
  name,
  providers,
  status,
  catalog,
  unavailable,
  servicesUnavailable,
  checking,
  onProviderSelect,
  showRecovery = true,
  reload,
  compact = false,
  dialogOnly = false,
  initialService = null,
  onDialogClose,
}: {
  agentId: string;
  agentProductId?: AgentProductId;
  name: string;
  providers: Provider[];
  status: ProviderStatus | null;
  catalog: ModelServiceCatalog | null;
  unavailable?: boolean;
  servicesUnavailable?: boolean;
  checking?: boolean;
  onProviderSelect: (config: NativeConfig, providerId: string) => void;
  showRecovery?: boolean;
  reload: () => void;
  compact?: boolean;
  dialogOnly?: boolean;
  initialService?: ModelService | null;
  onDialogClose?: () => void;
}) {
  const [choice, setChoice] = useState<ModelService | null>(initialService);
  const [forceSync, setForceSync] = useState(false);
  const [hotSwitched, setHotSwitched] =
    useState<ModelServiceRebindResult | null>(null);
  const [syncFallbackNeeded, setSyncFallbackNeeded] = useState(false);
  const [plan, setPlan] = useState<AgentConnectionPlan | null>(null);
  const [reviewedAvailability, setReviewedAvailability] =
    useState<AgentConnectionPlan["availability"]>();
  const availability =
    reviewedAvailability ??
    plan?.availability ??
    (choice && catalog?.availability?.[choice.id]);
  const [history, setHistory] = useState<ConnectionInventory | null>(null);
  const [historyError, setHistoryError] = useState("");
  const [readingHistory, setReadingHistory] = useState(false);
  const [tokenSource, setTokenSource] = useState<LocalTokenSource | null>(null);
  useEffect(
    () => () => {
      if (tokenSource) tokenSource.active = false;
    },
    [tokenSource],
  );
  const [sourceConfig, setSourceConfig] = useState<NativeConfig | null>(null);
  const [transaction, setTransaction] = useState<ProviderTransaction | null>(
    null,
  );
  const [acting, setBusy] = useState(false);
  const [progress, setProgress] = useState("");
  const [error, setError] = useLocalTokenError();
  const config = status?.configs.find((c) => c.agentId === agentId);
  const desktopRestart = [
    "claude-code-desktop",
    "codex-desktop",
    "opencode",
    "opencode-desktop",
  ].includes(agentProductId);
  const canAutoRestart = desktopRestart;
  const attachment = catalog?.attachments.find(
    (a) => a.agentId === agentId && a.attached,
  );
  const current = catalog?.services.find((s) => s.id === attachment?.serviceId);
  const pending = status?.transactions.find(
    (t) =>
      t.agentId === agentId &&
      t.state === "pending" &&
      !(transaction?.id === t.id && transaction.state !== "pending"),
  );
  const pendingAttachment = catalog?.attachments.find(
    (a) => !pending?.restoreOf && a.bindingId === pending?.routing?.id,
  );
  const serviceSupported = (catalog?.connectionAgents ?? []).includes(agentId);
  const native = !!connectionProfile(agentId)?.nativeLogin;
  const activeRoute = config?.endpoint
    ? status?.transactions.find(
        (t) =>
          t.agentId === agentId &&
          t.before.path === config.path &&
          t.state === "applied" &&
          (t.routing?.localEndpoint === config.endpoint ||
            (connectionProfile(agentId)?.inline &&
              t.routing &&
              `${t.routing.localEndpoint}/v1` === config.endpoint)),
      )
    : undefined;
  const dynamic =
    status && config ? dynamicBindingFor(status, config) : undefined;
  const serviceRoute =
    !!config?.endpoint &&
    status?.dynamicBindings?.some(
      (b) =>
        b.modelService &&
        b.agentId === agentId &&
        b.scope === config.path &&
        b.localEndpoint === config.endpoint,
    );
  const providerName =
    dynamic?.target.provider.name ||
    activeRoute?.provider?.name ||
    config?.providerName;
  const currentLabel =
    unavailable || config?.error
      ? "当前连接待核对"
      : attachment
        ? `模型服务 · ${current?.name ?? attachment.installed.name}`
        : activeRoute?.provider?.id.startsWith("iam-client-")
          ? activeRoute.provider.name
          : serviceRoute
            ? "模型服务 · 目录未读取"
            : config?.mode === "native" && native
              ? "官方原生登录"
              : config?.endpoint && providerName
                ? `Provider · ${providerName}`
                : !config
                  ? "正在读取当前连接…"
                  : "尚未选择连接";
  const busy = acting;
  const archive =
    agentId === "opencode" &&
    !!transaction?.removedProviderGroups &&
    !transaction.routing &&
    !transaction.provider &&
    !transaction.restoreOf;
  const nativeBindings =
    history?.records.filter(
      (r) => r.agentId === agentId && ["service", "dynamic"].includes(r.source),
    ) ?? [];
  const countState = (...states: string[]) =>
    nativeBindings.filter((r) => states.includes(r.state)).length;
  const previewArchive = async () => {
    const storeId = catalog?.writeProtocol?.storeId;
    if (!storeId || !config?.revision || busy) return;
    setBusy(true);
    setError(null);
    try {
      setTransaction(
        await modelServicesApi.previewArchive(storeId, config.revision),
      );
      reload();
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e));
    } finally {
      setBusy(false);
    }
  };
  const showHistory = async () => {
    const storeId = catalog?.writeProtocol?.storeId;
    if (!storeId || readingHistory) return;
    setReadingHistory(true);
    setHistoryError("");
    setHistory(null);
    try {
      setHistory(await modelServicesApi.inventory(storeId));
    } catch {
      setHistoryError("接入记录暂时无法核查。");
    } finally {
      setReadingHistory(false);
    }
  };
  const closeDialog = () => {
    setTokenSource(null);
    setChoice(null);
    setTransaction(null);
    setHotSwitched(null);
    setForceSync(false);
    setSyncFallbackNeeded(false);
    setPlan(null);
    setReviewedAvailability(undefined);
    onDialogClose?.();
  };
  const open = (service: ModelService, sync = false) => {
    setSourceConfig(config ? { ...config } : null);
    setHotSwitched(null);
    setSyncFallbackNeeded(false);
    setPlan(null);
    setReviewedAvailability(undefined);
    try {
      setTokenSource(
        captureLocalTokenSource(
          status?.localTokenProtocol,
          catalog?.writeProtocol?.storeId ?? "",
        ),
      );
    } catch {
      setTokenSource(null);
    }
    if (pending && pendingAttachment?.serviceId === service.id) {
      setForceSync(true);
      setChoice(pendingAttachment.installed);
      setTransaction(pending);
      setError(null);
      return;
    }
    setForceSync(sync);
    setChoice(service);
    setTransaction(null);
    setError(null);
  };
  useEffect(() => {
    if (!dialogOnly || !initialService) return;
    setSourceConfig(config ? { ...config } : null);
    setHotSwitched(null);
    setSyncFallbackNeeded(false);
    try {
      setTokenSource(
        captureLocalTokenSource(
          status?.localTokenProtocol,
          catalog?.writeProtocol?.storeId ?? "",
        ),
      );
    } catch {
      setTokenSource(null);
    }
    if (pending && pendingAttachment?.serviceId === initialService.id) {
      setForceSync(true);
      setChoice(pendingAttachment.installed);
      setTransaction(pending);
      return;
    }
    setForceSync(false);
    setChoice(initialService);
    setTransaction(null);
    // Initialize dialogOnly modal once per mounted instance.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [dialogOnly, initialService?.id]);
  useEffect(() => {
    setPlan(null);
    if (!choice || !sourceConfig || transaction || hotSwitched) return;
    let current = true;
    const read = async () => {
      const origin = requireLocalTokenSource(tokenSource);
      if (!sourceConfig.revision || sourceConfig.error)
        throw Error("无法核对配置，请重新读取。");
      const result = await modelServicesApi.plan({
        agentId,
        storeId: origin.identity.storeId,
        expectedRevision: sourceConfig.revision,
        serviceId: choice.id,
        expectedServiceRevision: choice.revision,
        sync: forceSync,
      });
      if (!current) return;
      requireLocalTokenSource(origin);
      setPlan(result);
    };
    void read().catch((e) => {
      if (current) setError(e instanceof Error ? e.message : String(e));
    });
    return () => {
      current = false;
    };
  }, [
    choice,
    sourceConfig,
    transaction,
    hotSwitched,
    agentId,
    tokenSource,
    forceSync,
    setError,
  ]);
  const canHotSwitch = plan?.effect === "route";
  const unchanged = plan?.effect === "unchanged";
  const changed = () => {
    setHistory(null);
    reload();
    window.dispatchEvent(new Event("provider-status-changed"));
    window.dispatchEvent(new Event("model-services-changed"));
  };
  async function connect(previewOnly = false) {
    if (!choice || !plan || busy || plan.effect === "unchanged") return;
    setBusy(true);
    setError(null);
    try {
      const source = requireLocalTokenSource(tokenSource);
      const { approval } = plan;
      if (approval.expiresAt * 1000 <= Date.now())
        throw Error("接入计划已过期，请关闭后重新选择。");
      setReviewedAvailability(undefined);
      let reviewed = plan;
      for (const [index, request] of plan.verification.entries()) {
        requireLocalTokenSource(source);
        setProgress(`正在验证模型 ${index + 1}/${plan.verification.length}…`);
        const result = await modelServicesApi.verifyMember(request);
        if (result.state === "verified") continue;
        requireLocalTokenSource(source);
        // Only the host may waive a temporarily unavailable member. Never
        // enlarge the approved probe list or replace the initial consent.
        if (plan.availability)
          reviewed = await modelServicesApi.plan(approval.intent);
        if (
          !reviewed.availability ||
          reviewed.effect !== plan.effect ||
          reviewed.bindingId !== plan.bindingId ||
          reviewed.generation !== plan.generation ||
          reviewed.verification.some(
            (v) =>
              v.providerId === request.providerId &&
              v.model === request.model &&
              v.upstreamAccount?.id === request.upstreamAccount?.id,
          )
        )
          throw Error(
            `模型 ${request.model} 验证失败，已保留原连接。${result.message || "请核对服务后重试。"}`,
          );
      }
      requireLocalTokenSource(source);
      if (reviewed !== plan) {
        const checked = reviewed.verification.length
          ? await modelServicesApi.plan(approval.intent)
          : reviewed;
        if (
          !checked.availability?.effectiveModelId ||
          checked.verification.length
        )
          throw Error("当前没有通过验证的可用模型，已保留原连接。");
        requireLocalTokenSource(source);
        setReviewedAvailability(checked.availability);
      }
      const target = {
        serviceId: choice.id,
        expectedServiceRevision: choice.revision,
        approval,
      };
      if (plan.effect === "route") {
        if (!plan.bindingId || !plan.generation)
          throw Error("入口已变化，请重新选择。");
        setProgress("正在切换下一轮的服务…");
        const result = await modelServicesApi.rebind({
          ...target,
          bindingId: plan.bindingId,
          expectedGeneration: plan.generation,
        });
        requireLocalTokenSource(source, true);
        setHotSwitched(result);
      } else {
        const provider = choice.models.find(
          (m) => m.id === choice.defaultModelId,
        )?.provider;
        setProgress("正在备份配置…");
        const preview = await modelServicesApi.prepareConnection(
          {
            ...target,
            agentId,
            expectedRevision: approval.intent.expectedRevision,
          },
          source,
          provider,
        );
        setTransaction(preview);
        if (!previewOnly && preview.state === "pending") {
          requireLocalTokenSource(source, true);
          setProgress("正在应用配置…");
          setTransaction(await modelServicesApi.control(preview.id, "apply"));
        }
      }
    } catch (e) {
      if (e instanceof DesktopError && e.code === "catalog_sync_required")
        setSyncFallbackNeeded(true);
      setError(
        e instanceof Error ? e.message : String(e),
        e instanceof LocalTokenPreparationError ? e.identity : undefined,
      );
    } finally {
      setBusy(false);
      setProgress("");
      changed();
    }
  }
  const action = async (
    kind: "apply" | "cancel" | "restart",
    target = transaction,
  ) => {
    if (!target || busy) return;
    setBusy(true);
    setError(null);
    if (kind === "restart") setProgress("正在安全退出客户端、写入配置并重启…");
    try {
      const result =
        kind === "restart"
          ? await providersApi.restartAgentProvider(target.id, agentProductId)
          : await modelServicesApi.control(target.id, kind);
      setTransaction(result);
      changed();
      if (kind === "cancel") {
        closeDialog();
      }
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e));
    } finally {
      setBusy(false);
      setProgress("");
    }
  };
  if (
    !config &&
    !connectionProfile(agentId) &&
    !serviceSupported &&
    !checking &&
    !unavailable
  )
    return dialogOnly ? null : (
      <span className="text-label text-fg-muted">暂不支持切换</span>
    );
  // WKWebView may keep a closing portal alive after its plan has been cleared.
  // End the dialog's lifetime together with its connection target.
  const dialog =
    choice || transaction || hotSwitched ? (
      <Dialog
        open
        onOpenChange={(open) => {
          if (!open && !busy) closeDialog();
        }}
      >
        <DialogContent size="lg" className="flex max-h-[85dvh] flex-col">
          <DialogHeader>
            <DialogTitle>
              {archive
                ? transaction?.state === "applied"
                  ? "旧入口已归档"
                  : "归档旧入口"
                : unchanged
                  ? "当前配置已匹配"
                  : hotSwitched
                    ? "已热切换模型服务（无需重启）"
                    : canHotSwitch
                      ? "热切换模型服务（免重启）"
                      : transaction?.state === "applied"
                        ? "模型服务配置已写入"
                        : "接入模型服务"}
            </DialogTitle>
            <DialogDescription>
              {name} →{" "}
              {archive
                ? transaction?.targetName
                : (choice?.name ?? transaction?.targetName)}
              。
              {hotSwitched
                ? "下一轮新消息将使用该服务，实际调用结果待核对。"
                : unchanged
                  ? "无需改写配置、重新验证或重启。"
                  : canHotSwitch
                    ? "保留当前配置和进行中的对话，新一轮使用所选服务。"
                    : transaction
                      ? "查看本次配置和备份。"
                      : plan
                        ? "应用时会加密备份原配置，保留现有 MCP 与权限。请先结束该客户端正在运行的任务。"
                        : "正在核对接入范围。"}
            </DialogDescription>
          </DialogHeader>
          <div className="min-h-0 space-y-4 overflow-y-auto px-1">
            {!canHotSwitch && !hotSwitched && !busy && !unchanged && (
              <LocalTokenRecovery
                protocol={status?.localTokenProtocol}
                agentId={agentId}
                onPreview={(preview) => {
                  setTransaction(preview);
                  reload();
                }}
              />
            )}
            {error && (
              <Alert status="danger" role="alert">
                <AlertTitle>操作未完成</AlertTitle>
                <AlertDescription className="space-y-2">
                  <p>{error}</p>
                  {syncFallbackNeeded && (
                    <Button
                      size="sm"
                      variant="secondary"
                      disabled={busy}
                      onClick={() => {
                        setForceSync(true);
                        setSyncFallbackNeeded(false);
                        setError(null);
                      }}
                    >
                      改用目录同步（需重启）
                    </Button>
                  )}
                </AlertDescription>
              </Alert>
            )}
            {choice && availability?.state === "degraded" && (
              <Alert status="warning" role="status">
                <AlertDescription>
                  {serviceAvailabilityText(choice, availability)}
                </AlertDescription>
              </Alert>
            )}
            {plan && !transaction && !hotSwitched && (
              <div className="space-y-2 text-body">
                <p>
                  默认入口最多{" "}
                  {plan.capabilities.contextWindow.toLocaleString("zh-CN")}{" "}
                  tokens 上下文 · 最大输出{" "}
                  {plan.capabilities.maxOutputTokens.toLocaleString("zh-CN")}{" "}
                  tokens
                </p>
                {choice && !unchanged && (
                  <p className="break-words">
                    服务可用的上游和账号包括 {serviceDestinations(choice)}。
                  </p>
                )}
                {plan.products.length > 1 && (
                  <p>
                    这项变更同时影响共用配置的客户端（
                    {plan.products
                      .map(
                        (id) =>
                          agentProducts.find((p) => p.id === id)?.name ?? id,
                      )
                      .join("、")}
                    ）。
                  </p>
                )}
                {plan.limitedCatalog && (
                  <p>仅为本次连接保留大窗口成员。共享模型服务保持原样。</p>
                )}
                {plan.warnings.map((w) => (
                  <Alert key={w} status="warning">
                    <AlertDescription>{w}</AlertDescription>
                  </Alert>
                ))}
                {plan.verification.length > 0 && (
                  <p>
                    确认后最多会向所选服务发送 {plan.verification.length}{" "}
                    次短验证请求，可能计费。验证目标为{" "}
                    {plan.verification.map((v) => v.model).join("、")}。
                  </p>
                )}
              </div>
            )}
            {hotSwitched && (
              <Alert status="default" role="status">
                <AlertTitle>固定入口已热更新</AlertTitle>
                <AlertDescription className="space-y-2">
                  <p>
                    当前工具调用沿用原服务版本，下一条新用户消息将路由到「
                    {choice?.name}」。
                  </p>
                  {hotSwitched.directorySyncRequired && choice && (
                    <div className="flex flex-wrap items-center gap-2">
                      <span>
                        默认入口已生效；如需更新客户端下拉菜单中的多模型列表，可按需同步目录。
                      </span>
                      <Button
                        size="sm"
                        variant="tertiary"
                        disabled={busy}
                        onClick={() => {
                          setHotSwitched(null);
                          setForceSync(true);
                        }}
                      >
                        同步模型目录
                      </Button>
                    </div>
                  )}
                </AlertDescription>
              </Alert>
            )}
            {transaction && (
              <DetailList>
                <DetailListItem>
                  <DetailListLabel>配置备份状态</DetailListLabel>
                  <DetailListValue>
                    原配置加密备份已保存。
                    {archive
                      ? "默认模型和会话记录保持原样。旧分组可在配置备份中恢复，续聊前可能需要重新选择可用模型。"
                      : transaction.state === "applied"
                        ? "配置已写入，实际调用待验证。请按原方式重新打开客户端，使用时保持 Worksha 运行。"
                        : "可稍后继续或撤销。请先自行结束占用配置的进程。"}
                  </DetailListValue>
                </DetailListItem>
                {transaction.routing && (
                  <DetailListItem>
                    <DetailListLabel>本机入口</DetailListLabel>
                    <DetailListValue className="break-all font-mono text-label">
                      {transaction.routing.localEndpoint}
                    </DetailListValue>
                  </DetailListItem>
                )}
                {agentId === "codex" && transaction.state === "applied" && (
                  <DetailListItem>
                    <DetailListLabel>系统代理提示</DetailListLabel>
                    <DetailListValue>
                      如果启用了系统代理或代理工具，请将 127.0.0.1 设为直连。
                    </DetailListValue>
                  </DetailListItem>
                )}
              </DetailList>
            )}
            {transaction && !archive && (
              <ConfigCleanupNotice transaction={transaction} />
            )}
            {!hotSwitched && (
              <p role="status" className="text-label text-fg-muted">
                {progress ||
                  (!transaction && !plan && !error ? "正在读取接入计划…" : "")}
              </p>
            )}
          </div>
          <DialogFooter>
            {unchanged || hotSwitched || transaction?.state === "applied" ? (
              <Button onClick={closeDialog}>完成</Button>
            ) : (
              <>
                <Button
                  variant="tertiary"
                  disabled={busy}
                  onClick={() => {
                    if (transaction) void action("cancel");
                    else closeDialog();
                  }}
                >
                  取消
                </Button>
                {transaction ? (
                  <>
                    <Button
                      variant={canAutoRestart ? "neutral" : "primary"}
                      loading={busy}
                      onClick={() => void action("apply")}
                    >
                      {archive ? "确认归档" : "写入配置"}
                    </Button>
                    {canAutoRestart && (
                      <Button
                        loading={busy}
                        onClick={() => void action("restart")}
                      >
                        确认重启并生效
                      </Button>
                    )}
                  </>
                ) : plan && !syncFallbackNeeded ? (
                  <>
                    {!canHotSwitch && (
                      <Button
                        variant="secondary"
                        disabled={busy}
                        onClick={() => void connect(true)}
                      >
                        验证并生成预览
                      </Button>
                    )}
                    <Button loading={busy} onClick={() => void connect()}>
                      {canHotSwitch ? "验证并热切换" : "接入并应用"}
                    </Button>
                  </>
                ) : null}
              </>
            )}
          </DialogFooter>
        </DialogContent>
      </Dialog>
    ) : null;
  if (dialogOnly) return dialog;
  return (
    <div className={compact ? "min-w-48 max-w-72 space-y-1" : "space-y-4"}>
      {showRecovery && !compact && !choice && !transaction && (
        <LocalTokenRecovery
          protocol={status?.localTokenProtocol}
          agentId={agentId}
          onPreview={(preview) => {
            setTransaction(preview);
            reload();
          }}
        />
      )}
      {!compact && (
        <div className="space-y-2">
          <h3 className="text-heading-sm font-semibold">模型连接</h3>
          <p className="text-body text-fg-muted">
            选择已发布的模型服务，或单独选择 Provider。
          </p>
          {catalog?.writeProtocol && (
            <Button
              variant="tertiary"
              size="sm"
              loading={readingHistory}
              onClick={() => void showHistory()}
            >
              核查接入记录
            </Button>
          )}
          {historyError && <p role="alert">{historyError}</p>}
          {history && history.storeId === catalog?.writeProtocol?.storeId && (
            <p className="text-label text-fg-muted" role="status">
              当前绑定 {countState("managed")} 条
              {countState("referenced") > 0 &&
                ` · 目录引用 ${countState("referenced")} 条`}
              {countState("archived") > 0 &&
                ` · 已归档 ${countState("archived")} 条`}
              {countState("retired") > 0 &&
                ` · 已回收 ${countState("retired")} 条`}
              {countState("cleanupPending") > 0 &&
                ` · 待安全回收 ${countState("cleanupPending")} 条`}
              {countState("pending") > 0 &&
                ` · 待应用 ${countState("pending")} 条`}
              {" · 待核查记录 "}
              {
                history.records.filter(
                  (r) =>
                    r.agentId === agentId &&
                    ["needsReview", "needsAuthorization"].includes(r.state),
                ).length
              }{" "}
              条。
              {history.incompleteSources.length > 0 && "部分来源暂时无法读取。"}
            </p>
          )}
        </div>
      )}
      {agentId === "opencode" &&
        catalog?.writeProtocol &&
        config?.revision &&
        !pending &&
        (config.warnings?.some((w) => w.includes("旧网关")) ||
          (!compact && history)) && (
          <Button
            size="sm"
            variant="tertiary"
            disabled={busy || unavailable || !!config.error}
            onClick={() => void previewArchive()}
          >
            预览归档旧入口
          </Button>
        )}
      {error && !choice && (
        <Alert status="danger" role="alert">
          <AlertTitle>操作未完成</AlertTitle>
          <AlertDescription className="whitespace-normal break-words">
            {error}
          </AlertDescription>
        </Alert>
      )}
      {pending && (
        <Alert status="warning" role="status">
          <AlertTitle>有未完成的切换</AlertTitle>
          <AlertDescription className="whitespace-normal break-words">
            {pending.targetName}。继续完成，或撤销后选择其他服务。
            {!pendingAttachment && " 该预览可在配置备份与恢复中查看。"}
            <div className="mt-2 flex flex-wrap gap-2">
              {pending.agentId === "opencode" &&
                pending.removedProviderGroups &&
                !pending.provider &&
                !pending.routing &&
                !pending.restoreOf && (
                  <Button
                    variant="primary"
                    size="sm"
                    disabled={busy || unavailable}
                    onClick={() => setTransaction(pending)}
                  >
                    继续归档
                  </Button>
                )}
              {pendingAttachment && (
                <Button
                  size="sm"
                  variant="primary"
                  disabled={busy || unavailable}
                  onClick={() => open(pendingAttachment.installed)}
                >
                  继续处理
                </Button>
              )}
              <Button
                variant="tertiary"
                size="sm"
                disabled={busy || unavailable}
                onClick={() => void action("cancel", pending)}
              >
                撤销待应用切换
              </Button>
            </div>
          </AlertDescription>
        </Alert>
      )}
      <p
        role="status"
        aria-label={`${name} 当前连接`}
        className="text-label text-fg-muted break-words"
      >
        {currentLabel}
      </p>
      <AgentConnectionPicker
        name={name}
        providers={providers}
        services={
          serviceSupported && !servicesUnavailable
            ? catalog?.services
            : undefined
        }
        emptyServices={
          servicesUnavailable
            ? "模型服务读取未完成"
            : !catalog
              ? "正在读取模型服务…"
              : !serviceSupported
                ? "当前后台尚未适配"
                : "暂无已发布模型服务"
        }
        native={native}
        disabled={!config || checking || unavailable || busy || !!pending}
        onSelect={(selection) => {
          if (!config) return;
          if (selection.kind === "service") {
            const service = catalog?.services.find(
              (s) => s.id === selection.id,
            );
            if (service && serviceSupported && !servicesUnavailable)
              open(service);
          } else {
            onProviderSelect(
              config,
              selection.kind === "native" ? "native" : selection.id,
            );
          }
        }}
      />
      {current ? (
        <p className="text-label text-fg-muted">
          默认：
          {current.models.find((m) => m.id === current.defaultModelId)?.name ??
            "未知"}
          {attachment?.directorySyncRequired ? " · 目录待同步" : ""}
          {catalog?.availability?.[current.id] && (
            <>
              {" "}
              ·{" "}
              {serviceAvailabilityText(
                current,
                catalog.availability[current.id],
              )}
            </>
          )}
        </p>
      ) : (
        !compact &&
        !config?.endpoint && (
          <p className="text-label text-fg-muted">尚未接入模型服务</p>
        )
      )}
      {!compact && (
        <>
          {current && (
            <div className="space-y-2">
              <Badge status="neutral">
                {attachment?.catalogMode === "single_alias"
                  ? "固定免重启入口 · 默认单别名"
                  : `固定服务入口 · 目录版本 ${attachment?.installed.revision}`}
              </Badge>
              <p className="text-body">
                {(attachment?.installed.models ?? current.models)
                  .map((m) => m.name)
                  .join(" · ")}
              </p>
              <p className="text-label text-fg-muted">
                默认入口最多{" "}
                {defaultContextWindow(current).toLocaleString("zh-CN")} tokens
                上下文 /{" "}
                {commonCapabilities(
                  attachment?.installed ?? current,
                ).maxOutputTokens.toLocaleString("zh-CN")}{" "}
                tokens 最大输出。
                {current.routingPolicy?.enabled
                  ? "默认入口按请求大小选模。工具结果完整时，可按原服务策略回退。"
                  : "同轮工具续调和重试保持原路由。"}
              </p>
              <Button
                variant="secondary"
                disabled={busy || unavailable || !!pending}
                onClick={() => open(current, true)}
              >
                {attachment?.catalogMode === "single_alias" &&
                !attachment.directorySyncRequired
                  ? "同步多模型菜单（可选）"
                  : "同步模型目录"}
              </Button>
            </div>
          )}
          {!catalog?.services.length && (
            <Button variant="link" asChild>
              <a href="#/model-services">创建模型服务</a>
            </Button>
          )}
          {connectionProfile(agentId)?.member && (
            <Button size="sm" variant="link" asChild>
              <a href="#/providers?tab=iam-client">绑定 IAM 远端服务</a>
            </Button>
          )}
          {agentId === "claude" && (
            <details className="rounded-lg border border-border-subtle px-3 py-2">
              <summary className="cursor-pointer text-label font-medium text-fg-muted">
                查看客户端能力声明说明
              </summary>
              <p className="mt-2 text-label text-fg-muted">
                Claude Code
                使用默认入口的窗口和共同输出上限。启用自动路由后，网关按输入大小和预留输出选择模型。手动指定模型时使用该模型的上限。请保持思考选项关闭。
              </p>
            </details>
          )}
        </>
      )}
      {dialog}
    </div>
  );
}
