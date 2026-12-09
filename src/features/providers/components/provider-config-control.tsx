import { Alert, AlertDescription, AlertTitle } from "@/components/ui/alert";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { providersApi } from "@/features/providers/api";
import { availableProviderModelIds } from "@/features/providers/catalog";
import { NativeProviderImport } from "@/features/providers/components/native-provider-import";
import { ConfigDetails, stateName } from "./provider-config-details";
import { ConfigDiffPreview } from "./config-diff-preview";
import { DynamicRouteControl } from "./dynamic-route-control";
import { LocalTokenRecovery } from "./local-token-recovery";
import { ProviderRestartDialog } from "./provider-restart-dialog";
import { ProviderSwitchDialog } from "./provider-switch-dialog";
import {
  captureLocalTokenSource,
  LocalTokenPreparationError,
  requireLocalTokenSource,
  type LocalTokenSource,
} from "../local-token-operation";
import { useLocalTokenError } from "../hooks/use-local-token-error";
import { providerConnectionsHref } from "../navigation";
import { activeGatewaySlotFor, type DynamicChange } from "../types";
import type {
  NativeConfig,
  Provider,
  ProviderStatus,
  ProviderTransaction,
} from "@/features/providers/types";
import type { AgentProductId } from "@/shared/types/agent";
import { date } from "@/features/sessions/display";
import { useSharedRead } from "@/shared/hooks/use-shared-read";
import { providerStatusResource } from "../queries";
import { useEffect, useState, type ReactNode } from "react";
import { useAgentDirectory } from "@/shared/hooks/use-agent-directory";
import { useWorkspaceNavigation } from "@/shared/hooks/use-workspace-navigation";

export function AgentProviderSettings({
  agentId,
  agentProductId,
  providers,
  refresh,
}: {
  agentId: string;
  agentProductId: AgentProductId;
  providers: Provider[];
  refresh: () => Promise<void>;
}) {
  const status = useSharedRead(providerStatusResource);
  return (
    <section className="space-y-3" aria-label="本机 Agent 配置">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <h3 className="text-title font-medium">Provider 与配置切换</h3>
        <Button
          variant="tertiary"
          size="sm"
          loading={status.loading}
          onClick={status.reload}
        >
          重新读取配置
        </Button>
      </div>
      <p className="text-body text-fg-muted">
        选择已配置的供应商连接，自动匹配 Agent 协议，并保留切换前备份。
      </p>
      {agentId === "codex" && (
        <Alert>
          <AlertTitle>CLI 与桌面共用配置</AlertTitle>
          <AlertDescription>
            切换和恢复会影响 Codex CLI 与 Codex 桌面端。预览将备份同一份
            config.toml；应用前需要退出两端。自动重启只请求桌面端正常退出，CLI
            需在原终端退出。来源无法区分的网关调用保留未知。
          </AlertDescription>
        </Alert>
      )}
      {["claude", "codex"].includes(agentId) && (
        <NativeProviderImport
          agentId={agentId}
          onImported={async () => {
            await refresh();
            void status.invalidate();
          }}
        />
      )}
      {status.error ? (
        <Alert status="danger">
          <AlertTitle>配置读取未完成</AlertTitle>
          <AlertDescription>
            {status.error}。重新读取后再切换。
          </AlertDescription>
        </Alert>
      ) : status.data ? (
        <ProviderConfigControl
          status={status.data}
          providers={providers}
          reload={status.invalidate}
          checking={status.loading}
          onlyAgent={agentId}
          agentProductId={agentProductId}
        />
      ) : (
        <p className="text-body text-fg-muted">正在读取本机配置…</p>
      )}
    </section>
  );
}

export function ProviderConfigControl({
  status,
  providers,
  reload,
  checking = false,
  onlyAgent,
  agentProductId,
  showConfigurationPreview = false,
  dialogOnly = false,
  renderPicker,
}: {
  status: ProviderStatus;
  providers: Provider[];
  reload: () => void;
  checking?: boolean;
  onlyAgent?: string;
  agentProductId: AgentProductId;
  showConfigurationPreview?: boolean;
  dialogOnly?: boolean;
  renderPicker?: (
    openSwitch: (
      config: NativeConfig,
      providerId: string,
      selectedModel?: string,
    ) => void,
    busy: boolean,
  ) => ReactNode;
}) {
  const { configAgentName: agentName } = useAgentDirectory();
  const { open } = useWorkspaceNavigation();
  const [draft, setDraft] = useState<NativeConfig | null>(null);
  const [tokenSource, setTokenSource] = useState<LocalTokenSource | null>(null);
  useEffect(
    () => () => {
      if (tokenSource) tokenSource.active = false;
    },
    [tokenSource],
  );
  const captureSource = () => {
    try {
      setTokenSource(captureLocalTokenSource(status.localTokenProtocol));
    } catch {
      setTokenSource(null);
    }
  };
  const [enrollDynamic, setEnrollDynamic] = useState(false);
  const [fixedSelection, setFixedSelection] = useState(false);
  const [dynamicPreview, setDynamicPreview] = useState<DynamicChange | null>(
    null,
  );
  const [selection, setSelection] = useState("native");
  const [model, setModel] = useState("");
  const [busy, setBusy] = useState<string | null>(null);
  const [error, setError] = useLocalTokenError();
  const [notice, setNotice] = useState<string | null>(null);
  const [verificationProgress, setVerificationProgress] = useState<
    string | null
  >(null);
  const [restart, setRestart] = useState<ProviderTransaction | null>(null);
  const desktopRestart = [
    "claude-code-desktop",
    "codex-desktop",
    "opencode",
    "opencode-desktop",
    "hermes",
  ].includes(agentProductId);
  const [feedback, setFeedback] = useState<{
    transactionId: string;
    status: "default" | "danger" | "warning";
    title: string;
    message: string;
  } | null>(null);
  const needsVerification = (transaction: ProviderTransaction) =>
    transaction.state === "pending" &&
    !transaction.restoreOf &&
    !!transaction.provider &&
    !(
      transaction.routing?.models?.length
        ? transaction.routing.models
        : [transaction.model ?? transaction.provider?.model]
    ).every((modelId) =>
      status.verifications.some(
        (verification) =>
          verification.providerId === transaction.provider?.id &&
          (verification.model ?? transaction.provider?.model) === modelId &&
          verification.state === "verified",
      ),
    );
  const reverify = async (transaction: ProviderTransaction) => {
    if (busy || !transaction.provider) return;
    const provider = providers.find(
      (item) => item.id === transaction.provider?.id,
    );
    if (!provider) return;
    setBusy(transaction.id);
    setFeedback({
      transactionId: transaction.id,
      status: "default",
      title: "正在验证目标模型",
      message: "正在验证所选模型，当前 Agent 配置尚未修改。",
    });
    try {
      const models = transaction.routing?.models?.length
        ? transaction.routing.models
        : [transaction.model ?? transaction.provider.model];
      for (const [index, modelId] of models.entries()) {
        setFeedback({
          transactionId: transaction.id,
          status: "default",
          title: "正在验证目标模型",
          message: `${index + 1}/${models.length} · ${modelId}；当前配置尚未修改。`,
        });
        const result = await providersApi.verifyProvider(
          provider.id,
          provider.revision,
          modelId,
        );
        if (result.state !== "verified") {
          setFeedback({
            transactionId: transaction.id,
            status: "danger",
            title: "目标模型验证未通过",
            message: `${modelId}：${result.message}`,
          });
          return;
        }
      }
      setFeedback({
        transactionId: transaction.id,
        status: "default",
        title: "目标模型验证通过",
        message: `已验证 ${models.length} 个模型，结果保留 15 分钟，可继续重启或手动应用；当前配置尚未修改。`,
      });
    } catch (reason) {
      setFeedback({
        transactionId: transaction.id,
        status: "danger",
        title: "目标模型验证未完成",
        message: reason instanceof Error ? reason.message : String(reason),
      });
    } finally {
      setBusy(null);
      reload();
      window.dispatchEvent(new Event("provider-status-changed"));
    }
  };
  const verificationControl = (transaction: ProviderTransaction) =>
    needsVerification(transaction) && (
      <Alert status="warning">
        <AlertTitle>目标模型需要重新验证</AlertTitle>
        <AlertDescription>
          <p>
            验证已过期或当前版本尚未验证。将向本次发布的每个模型发送最多 16
            个输出 Token 的短请求，可能产生少量费用；验证不会写入 Agent 配置。
          </p>
          <Button
            variant="neutral"
            size="sm"
            loading={busy === transaction.id}
            disabled={
              !!busy ||
              !providers.some(
                (provider) => provider.id === transaction.provider?.id,
              )
            }
            onClick={() => void reverify(transaction)}
          >
            重新验证目标模型
          </Button>
        </AlertDescription>
      </Alert>
    );
  const act = async (
    id: string,
    action: "apply" | "cancel" | "restore" | "defer" | "restart",
  ) => {
    if (busy) return;
    setBusy(id);
    setError(null);
    setNotice(null);
    setFeedback({
      transactionId: id,
      status: "default",
      title:
        action === "restart"
          ? "正在重启并应用配置"
          : action === "apply"
            ? "正在应用配置"
            : "正在处理配置事务",
      message:
        action === "restart"
          ? "正在检查配置和进程、请求客户端正常退出，再写入并启动。请处理客户端的保存提示；退出等待最多 15 秒。"
          : action === "apply"
            ? "正在复核运行进程、配置版本和备份，完成后重新读取配置。"
            : "完成后将重新读取切换与恢复记录。",
    });
    try {
      const restartProduct =
        agentProductId ||
        (transactions.find((item) => item.id === id)?.agentId === "hermes"
          ? "hermes"
          : "");
      const result =
        action === "restart"
          ? await providersApi.restartAgentProvider(id, restartProduct)
          : await providersApi.providerSwitchAction(id, action);
      setRestart(null);
      setFeedback({
        transactionId: id,
        status:
          action === "apply" && result.state !== "applied"
            ? "warning"
            : "default",
        title:
          action === "defer"
            ? "已保留待重启切换"
            : action === "restart"
              ? "配置已写入并已请求启动"
              : action === "cancel"
                ? "已撤销待应用切换"
                : action === "restore"
                  ? "恢复预览已生成"
                  : result.state === "applied"
                    ? "已写入配置"
                    : "需要核对事务结果",
        message:
          action === "defer"
            ? "待应用目标和加密备份已保留，当前配置未修改。退出相关 Agent 后，在此确认应用，再按原方式启动。"
            : action === "restart"
              ? "系统已接受启动请求。请在新调用中确认实际模型；启动请求本身不代表调用验证通过。"
              : action === "cancel"
                ? "待应用切换已撤销，Agent 配置未修改。"
                : action === "restore"
                  ? "恢复预览与当前配置备份已生成。核对后应用。"
                  : result.state === "applied"
                    ? "配置已写入。请在新启动的 Agent 中确认登录和实际模型；旧 Session 的路由记录保持原样。"
                    : "请重新读取事务结果。",
      });
    } catch (reason) {
      setFeedback({
        transactionId: id,
        status: "danger",
        title: "操作未完成",
        message: reason instanceof Error ? reason.message : String(reason),
      });
    } finally {
      setBusy(null);
      reload();
      window.dispatchEvent(new Event("provider-status-changed"));
    }
  };
  const prepare = async () => {
    if (
      !draft ||
      busy ||
      (!nativeSelection && (!chosen || !modelIds.includes(model)))
    )
      return;
    if (draft.agentId === "claude-desktop" && modelIds.length > 200) {
      setError(
        "Claude 桌面最多支持 200 个模型，请先在供应商详情调整已启用模型；尚未发送验证请求。",
      );
      return;
    }
    setBusy("prepare");
    setError(null);
    setNotice(null);
    try {
      if (!(dynamicBinding && chosen && usingDynamic)) {
        await providersApi.requireCompatibleAgent(draft.agentId);
      }
      if (draft.error || !draft.revision) {
        throw new Error(
          draft.error || "无法确认当前配置版本，请重新读取后重试。",
        );
      }
      if (!nativeSelection && !(dynamicBinding && chosen && usingDynamic))
        requireLocalTokenSource(tokenSource);
      for (const [index, modelId] of modelsToVerify.entries()) {
        if (!chosen) break;
        setVerificationProgress(
          `正在验证 ${index + 1}/${modelsToVerify.length} · ${modelId}`,
        );
        const result = await providersApi.verifyProvider(
          chosen.id,
          chosen.revision,
          modelId,
        );
        if (result.state !== "verified") {
          setError(`${modelId}：${result.message}`);
          return;
        }
      }
      if (dynamicBinding && chosen && usingDynamic) {
        const change = await providersApi.prepareDynamicRoute({
          operationId: crypto.randomUUID(),
          bindingId: dynamicBinding.id,
          expectedGeneration: dynamicBinding.generation,
          providerId: chosen.id,
          expectedProviderRevision: chosen.revision,
          model,
        });
        setDynamicPreview(change);
        setDraft(null);
        return;
      }
      const transaction =
        enrollDynamic && chosen
          ? await providersApi.prepareDynamicConnection(
              {
                agentId: draft.agentId,
                expectedRevision: draft.revision,
                providerId: chosen.id,
                expectedProviderRevision: chosen.revision,
                model,
              },
              tokenSource ?? undefined,
            )
          : await providersApi.prepareProviderSwitch(
              draft.agentId,
              draft.revision,
              selection === "native" ? null : selection,
              chosen?.revision,
              chosen ? model : undefined,
              tokenSource ?? undefined,
            );
      setDraft(null);
      setRestart(transaction);
      setNotice(
        "切换预览与原配置加密备份已生成，待重启后生效。请选择重启并生效，或稍后手动重启。",
      );
    } catch (reason) {
      setError(
        reason instanceof Error ? reason.message : String(reason),
        reason instanceof LocalTokenPreparationError
          ? reason.identity
          : undefined,
      );
    } finally {
      setVerificationProgress(null);
      setBusy(null);
      reload();
      window.dispatchEvent(new Event("provider-status-changed"));
    }
  };
  const chosen = providers.find((p) => p.id === selection && p.configured);
  const dynamicBinding =
    draft && !fixedSelection ? activeGatewaySlotFor(status, draft) : undefined;
  const usingDynamic =
    selection !== "native" && (!!dynamicBinding || enrollDynamic);
  const modelIds = chosen ? availableProviderModelIds(chosen) : [];

  const nativeSelection =
    selection === "native" &&
    ["claude", "codex"].includes(draft?.agentId ?? "");
  const converted =
    !!draft &&
    !!chosen &&
    chosen.protocol !==
      (draft.agentId === "codex"
        ? "responses"
        : draft.agentId === "hermes"
          ? "chat-completions"
          : "messages");
  const publishesCatalog =
    !usingDynamic &&
    ["opencode", "claude-desktop", "codex", "hermes"].includes(
      draft?.agentId ?? "",
    );
  const modelsToVerify =
    !chosen || !model
      ? []
      : (publishesCatalog ? modelIds : [model]).filter(
          (modelId) =>
            !status.verifications.some(
              (v) =>
                v.providerId === chosen.id &&
                (v.model ?? chosen.model) === modelId &&
                v.state === "verified",
            ),
        );
  const verified = nativeSelection || (!!chosen && modelsToVerify.length === 0);
  const transactions = dialogOnly
    ? []
    : status.transactions.filter((t) =>
        renderPicker
          ? t.agentId === onlyAgent
          : !onlyAgent || t.agentId === onlyAgent,
      );
  const openSwitch = (
    config: NativeConfig,
    providerId: string,
    enroll = false,
    fixed = false,
    selectedModel?: string,
  ) => {
    if (busy || checking) return;
    setNotice(null);
    if (dialogOnly) {
      const pending = status.transactions.find(
        (item) => item.agentId === config.agentId && item.state === "pending",
      );
      if (pending) {
        setDraft(null);
        setRestart(pending);
        setError(null);
        setFeedback({
          transactionId: pending.id,
          status: "warning",
          title: "已有待应用切换",
          message: "可以继续应用下方显示的目标，或撤销后重新选择。",
        });
        return;
      }
    }
    const provider = providers.find(
      (item) => item.id === providerId && item.configured,
    );
    const available = provider ? availableProviderModelIds(provider) : [];
    if (
      providerId &&
      providerId !== "native" &&
      (!available.length ||
        (selectedModel && !available.includes(selectedModel)))
    )
      return;
    if (
      providerId === "native" &&
      !["claude", "codex"].includes(config.agentId)
    )
      return;
    setDraft(config);
    captureSource();
    setEnrollDynamic(enroll);
    setFixedSelection(fixed);
    setSelection(providerId);
    setModel(selectedModel ?? available[0] ?? "");
    setError(null);
  };
  const openFromDraft = (href: string) => {
    setDraft(null);
    open(href);
  };
  return (
    <section className="space-y-4" aria-label="Agent 原生配置与切换">
      {!dialogOnly && !draft && !restart && (
        <LocalTokenRecovery
          protocol={status.localTokenProtocol}
          agentId={onlyAgent}
          onPreview={(preview) => {
            setRestart(preview);
            reload();
          }}
        />
      )}
      {renderPicker?.(
        (config, id, selectedModel) =>
          openSwitch(
            config,
            id,
            false,
            !activeGatewaySlotFor(status, config),
            selectedModel,
          ),
        !!busy,
      )}
      <DynamicRouteControl
        dialogOnly={dialogOnly}
        status={status}
        config={status.configs.find((c) => c.agentId === onlyAgent)}
        preview={dynamicPreview}
        setPreview={setDynamicPreview}
        reload={reload}
      />
      {!dialogOnly && notice && (
        <Alert>
          <AlertTitle>配置事务</AlertTitle>
          <AlertDescription>{notice}</AlertDescription>
        </Alert>
      )}
      {!dialogOnly && error && !draft && (
        <Alert status="danger">
          <AlertTitle>操作未完成</AlertTitle>
          <AlertDescription>{error}</AlertDescription>
        </Alert>
      )}
      {dialogOnly && !restart && feedback && (
        <span role="status" className="text-label text-fg-muted">
          {feedback.title}
        </span>
      )}
      {!renderPicker && (
        <div className={onlyAgent ? "space-y-4" : "grid gap-4 lg:grid-cols-2"}>
          {status.configs
            .filter((c) => !onlyAgent || c.agentId === onlyAgent)
            .map((config) => {
              const currentRoute = status.transactions.find(
                (t) =>
                  t.agentId === config.agentId &&
                  t.state === "applied" &&
                  t.routing?.localEndpoint === config.endpoint,
              );
              return (
                <article
                  key={config.agentId}
                  className="min-w-0 space-y-3 rounded-xl border border-border p-4"
                >
                  <div className="flex flex-wrap items-start justify-between gap-2">
                    <h3 className="text-title font-medium">
                      {agentName(config.agentId)}
                    </h3>
                    {!config.error && (
                      <Badge status="neutral">
                        {config.state === "absent"
                          ? "默认文件未创建"
                          : "用户级配置已读取"}
                      </Badge>
                    )}
                  </div>
                  {!config.error && <ConfigDetails config={config} />}
                  {currentRoute?.provider &&
                    !activeGatewaySlotFor(status, config) && (
                      <p className="text-body text-fg-muted">
                        当前路由：{currentRoute.provider.name} ·{" "}
                        {currentRoute.routing?.models?.length
                          ? `默认 ${currentRoute.model ?? currentRoute.provider.model} · ${currentRoute.routing.models.length} 个已发布模型`
                          : (currentRoute.model ??
                            currentRoute.provider.model)}{" "}
                        · {currentRoute.routing?.clientProtocol} →{" "}
                        {currentRoute.routing?.upstreamProtocol}
                        。此连接使用切换时快照，目录修改后需重新切换。
                      </p>
                    )}
                  <p className="text-label text-fg-subtle">
                    {config.warnings.join(" ")}
                  </p>
                  <div className="flex flex-wrap gap-2">
                    <Button
                      variant="neutral"
                      size="sm"
                      disabled={checking || !!busy}
                      onClick={() =>
                        openSwitch(
                          config,
                          config.mode === "native" &&
                            ["claude", "codex"].includes(config.agentId)
                            ? "native"
                            : "",
                        )
                      }
                    >
                      切换 Provider
                      <span className="sr-only">
                        {" "}
                        {agentName(config.agentId)}
                      </span>
                    </Button>
                    {["claude", "opencode", "hermes"].includes(
                      config.agentId,
                    ) &&
                      !activeGatewaySlotFor(status, config) && (
                        <Button
                          variant="tertiary"
                          size="sm"
                          disabled={checking || !!busy}
                          onClick={() => {
                            const provider = providers.find(
                              (p) =>
                                p.configured &&
                                availableProviderModelIds(p).length,
                            );
                            openSwitch(config, provider?.id ?? "", true);
                          }}
                        >
                          接入固定入口
                        </Button>
                      )}
                    <Button
                      variant="tertiary"
                      size="sm"
                      onClick={() => {
                        window.location.hash = providerConnectionsHref;
                      }}
                    >
                      管理供应商
                    </Button>
                  </div>
                </article>
              );
            })}
        </div>
      )}
      {!renderPicker && (
        <p className="text-label text-fg-subtle">
          {status.backupProtection}
          。原生配置写入与恢复先生成待应用事务。桌面端可确认后重启；CLI
          需先在原终端退出，确认应用后再启动。
        </p>
      )}
      {transactions.length > 0 && (
        <section className="space-y-3" aria-label="配置切换与备份记录">
          <h3 className="text-title font-medium">切换与恢复记录</h3>
          {transactions.slice(0, 20).map((t) => {
            const currentConfig = status.configs.find(
              (item) => item.agentId === t.agentId,
            );
            const operation =
              feedback?.transactionId === t.id ? feedback : null;
            return (
              <article
                key={t.id}
                className="space-y-3 rounded-xl border border-border p-4"
                aria-label={`配置事务 ${t.targetName}`}
              >
                <div className="flex flex-wrap items-center justify-between gap-2">
                  <p className="text-body font-medium">
                    {agentName(t.agentId)} · {t.targetName}
                  </p>
                  <Badge status={t.state === "pending" ? "warning" : "neutral"}>
                    {t.state === "applied" &&
                    t.activation?.state === "launch_requested"
                      ? "已请求启动 · 待调用确认"
                      : (stateName[t.state] ?? t.state)}
                  </Badge>
                </div>
                <p className="text-label text-fg-muted">
                  {date(t.createdAt)} · 原文件
                  {t.before.state === "absent" ? "不存在" : "已加密备份"} ·{" "}
                  {t.restoreOf ? "恢复事务" : "切换事务"}
                </p>
                <p className="break-all text-label text-fg-subtle">
                  {t.backupPath}
                </p>
                {t.provider && (
                  <p className="break-all text-label text-fg-muted">
                    {t.provider.protocol} · {t.provider.endpoint} ·{" "}
                    {t.model ?? t.provider.model} · 凭据：
                    {t.provider.credentialLabel ??
                      (t.routing && t.provider.id.startsWith("iam-client-")
                        ? "本机入口令牌"
                        : "本地无鉴权")}
                  </p>
                )}
                {t.routing && (
                  <p className="break-all text-label text-fg-muted">
                    {t.routing.clientProtocol === t.routing.upstreamProtocol
                      ? "本机协议转发"
                      : "自动协议转换"}
                    ：{t.routing.clientProtocol} → {t.routing.upstreamProtocol}{" "}
                    · 本机入口 {t.routing.localEndpoint}。使用时保持桌面 App
                    运行。
                    {!!t.routing.models?.length &&
                      ` ${t.state === "pending" ? "待发布" : t.state === "applied" ? "已写入" : "预览包含"} ${t.routing.models.length} 个模型：${t.routing.models.join("、")}。${["pending", "applied"].includes(t.state) ? `应用并重启后，在 ${agentName(t.agentId)} 菜单中确认并选择。` : ""}`}
                  </p>
                )}
                {t.error && (
                  <p className="text-label text-fg-muted">{t.error}</p>
                )}
                {t.state === "pending" && (
                  <Alert status="warning">
                    <AlertTitle>切换尚未生效</AlertTitle>
                    <AlertDescription>
                      <p>
                        当前配置：{currentConfig?.providerName ?? "待重新读取"}{" "}
                        · {currentConfig?.model ?? "由 Agent 管理"}
                      </p>
                      <p>
                        待应用目标：{t.targetName}。应用成功并重新启动 Agent
                        后使用。
                      </p>
                    </AlertDescription>
                  </Alert>
                )}
                {showConfigurationPreview && !t.restoreOf && (
                  <ConfigDiffPreview
                    title="模型连接配置差异"
                    filename="模型连接摘要.json"
                    revisions={[
                      {
                        id: "before",
                        label: "变更前",
                        content: JSON.stringify(
                          {
                            连接: t.before.providerName,
                            模型: t.before.model,
                          },
                          null,
                          2,
                        ),
                      },
                      {
                        id: "target",
                        label:
                          t.state === "pending" ? "待应用目标" : "事务目标",
                        content: JSON.stringify(
                          {
                            连接: t.targetName,
                            模型: t.model ?? t.provider?.model ?? null,
                            本机网关: t.routing?.localEndpoint ?? null,
                            发布模型: t.routing?.models ?? [],
                          },
                          null,
                          2,
                        ),
                      },
                    ]}
                  />
                )}
                {operation && (
                  <Alert
                    status={operation.status}
                    role={operation.status === "danger" ? "alert" : "status"}
                  >
                    <AlertTitle>{operation.title}</AlertTitle>
                    <AlertDescription>{operation.message}</AlertDescription>
                  </Alert>
                )}
                {verificationControl(t)}
                {t.agentId === "codex" && (
                  <p className="text-label text-fg-muted">
                    影响范围：Codex CLI 与 Codex
                    桌面端；应用及恢复共用同一配置文件和版本检查。
                  </p>
                )}
                <div className="flex flex-wrap gap-2">
                  {t.state === "pending" && (
                    <>
                      <Button
                        variant="neutral"
                        size="sm"
                        loading={busy === t.id}
                        disabled={!!busy || checking}
                        onClick={() => setRestart(t)}
                      >
                        重启 Agent 并生效
                      </Button>
                      <Button
                        variant="tertiary"
                        size="sm"
                        disabled={!!busy}
                        onClick={() => void act(t.id, "defer")}
                      >
                        稍后手动重启
                      </Button>
                      <Button
                        variant="tertiary"
                        size="sm"
                        loading={checking}
                        disabled={!!busy}
                        onClick={reload}
                      >
                        重新检查运行状态
                      </Button>
                      <Button
                        variant="tertiary"
                        size="sm"
                        disabled={!!busy}
                        onClick={() => void act(t.id, "cancel")}
                      >
                        撤销待应用
                      </Button>
                    </>
                  )}
                  {t.state === "applied" && (
                    <>
                      {t.activation?.state === "awaiting_restart" &&
                        desktopRestart && (
                          <Button
                            variant="neutral"
                            size="sm"
                            disabled={!!busy}
                            onClick={() => setRestart(t)}
                          >
                            启动 Agent
                          </Button>
                        )}
                      <Button
                        variant="tertiary"
                        size="sm"
                        loading={busy === t.id}
                        disabled={!!busy}
                        onClick={() => void act(t.id, "restore")}
                      >
                        预览恢复原配置
                      </Button>
                    </>
                  )}
                </div>
              </article>
            );
          })}
          {transactions.length > 20 && (
            <p className="text-label text-fg-subtle">
              当前显示最近 20 条记录，完整加密备份保留在本机。
            </p>
          )}
        </section>
      )}
      <ProviderRestartDialog
        restart={restart}
        busy={busy}
        checking={checking}
        desktopRestart={desktopRestart}
        dialogOnly={dialogOnly}
        feedback={feedback}
        needsVerification={needsVerification}
        verificationControl={verificationControl}
        onClose={() => setRestart(null)}
        onReload={reload}
        onAct={(id, kind) => void act(id, kind)}
      />
      <ProviderSwitchDialog
        draft={draft}
        agentName={agentName}
        status={status}
        providers={providers}
        selection={selection}
        model={model}
        chosen={chosen}
        modelIds={modelIds}
        nativeSelection={nativeSelection}
        dynamicBinding={dynamicBinding}
        usingDynamic={usingDynamic}
        enrollDynamic={enrollDynamic}
        converted={converted}
        verified={verified}
        modelsToVerify={modelsToVerify}
        publishesCatalog={publishesCatalog}
        verificationProgress={verificationProgress}
        busy={busy}
        error={error}
        onClose={() => setDraft(null)}
        onSelectionChange={(id) => {
          const next = providers.find((p) => p.id === id && p.configured);
          setSelection(id);
          setModel((next ? availableProviderModelIds(next)[0] : "") || "");
          setError(null);
        }}
        onModelChange={(nextModel) => {
          setModel(nextModel);
          setError(null);
        }}
        onEnrollDynamicChange={setEnrollDynamic}
        onOpenFromDraft={openFromDraft}
        onRecoveredPreview={(preview) => {
          setDraft(null);
          setRestart(preview);
          reload();
        }}
        onPrepare={() => void prepare()}
      />
    </section>
  );
}
