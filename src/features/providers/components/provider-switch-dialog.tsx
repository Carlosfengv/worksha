import { Alert, AlertDescription, AlertTitle } from "@/components/ui/alert";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import {
  Combobox,
  ComboboxContent,
  ComboboxEmpty,
  ComboboxInput,
  ComboboxItem,
  ComboboxList,
} from "@/components/ui/combobox";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import {
  Field,
  FieldDescription,
  FieldGroup,
  FieldLabel,
} from "@/components/ui/field";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
} from "@/components/ui/select";
import { Switch } from "@/components/ui/switch";
import {
  availableProviderModelIds,
  providerCatalog,
  providerVendor,
} from "@/features/providers/catalog";
import type {
  DynamicBinding,
  NativeConfig,
  Provider,
  ProviderStatus,
  ProviderTransaction,
} from "@/features/providers/types";
import { providerModelsHref } from "../navigation";
import { LocalTokenRecovery } from "./local-token-recovery";
import { ConfigDetails } from "./provider-config-details";

export function ProviderSwitchDialog({
  draft,
  agentName,
  status,
  providers,
  selection,
  model,
  chosen,
  modelIds,
  nativeSelection,
  dynamicBinding,
  usingDynamic,
  enrollDynamic,
  converted,
  verified,
  modelsToVerify,
  publishesCatalog,
  verificationProgress,
  busy,
  error,
  onClose,
  onSelectionChange,
  onModelChange,
  onEnrollDynamicChange,
  onOpenFromDraft,
  onRecoveredPreview,
  onPrepare,
}: {
  draft: NativeConfig | null;
  agentName: (agentId: string) => string;
  status: ProviderStatus;
  providers: Provider[];
  selection: string;
  model: string;
  chosen?: Provider;
  modelIds: string[];
  nativeSelection: boolean;
  dynamicBinding?: DynamicBinding;
  usingDynamic: boolean;
  enrollDynamic: boolean;
  converted: boolean;
  verified: boolean;
  modelsToVerify: string[];
  publishesCatalog: boolean;
  verificationProgress: string | null;
  busy: string | null;
  error: string | null;
  onClose: () => void;
  onSelectionChange: (id: string) => void;
  onModelChange: (model: string) => void;
  onEnrollDynamicChange: (enabled: boolean) => void;
  onOpenFromDraft: (href: string) => void;
  onRecoveredPreview: (preview: ProviderTransaction) => void;
  onPrepare: () => void;
}) {
  return (
    <Dialog
      open={!!draft}
      onOpenChange={(open) => {
        if (!open && !busy) onClose();
      }}
    >
      <DialogContent
        size="lg"
        className="max-h-[calc(100dvh-2rem)] overflow-y-auto"
      >
        <DialogHeader>
          <DialogTitle>
            切换 {draft ? agentName(draft.agentId) : "Agent"} 的模型
          </DialogTitle>
          <DialogDescription>
            {usingDynamic && dynamicBinding
              ? "热更新上游模型路由，无需改写配置或重启。"
              : enrollDynamic
                ? "首次接入会加密备份原配置并重启一次，之后可随时热切模型。"
                : "切换前自动加密备份当前配置。"}
          </DialogDescription>
        </DialogHeader>
        {draft && (
          <div className="space-y-4">
            <LocalTokenRecovery
              protocol={status.localTokenProtocol}
              agentId={draft.agentId}
              onPreview={onRecoveredPreview}
            />
            {draft.agentId === "codex" && (
              <Alert status="warning">
                <AlertTitle>Codex CLI 和 Codex 桌面端共用配置</AlertTitle>
                <AlertDescription>
                  应用和恢复会同时修改同一配置文件，应用前需退出两端。
                </AlertDescription>
              </Alert>
            )}
            {error && (
              <Alert status="danger">
                <AlertTitle>未生成预览</AlertTitle>
                <AlertDescription>{error}</AlertDescription>
              </Alert>
            )}
            <FieldGroup className="rounded-xl border border-border-subtle bg-surface-base p-4">
              <Field>
                <FieldLabel>目标连接</FieldLabel>
                <Select
                  value={selection}
                  disabled={!!busy}
                  onValueChange={(value) => onSelectionChange(String(value))}
                >
                  <SelectTrigger
                    aria-label="目标 Provider"
                    placeholder="选择供应商或官方登录"
                  />
                  <SelectContent>
                    {!["opencode", "claude-desktop", "hermes"].includes(
                      draft.agentId,
                    ) && (
                      <SelectItem value="native">
                        官方原生登录 · 模型由 Agent 管理
                      </SelectItem>
                    )}
                    {providers
                      .filter((p) => p.configured)
                      .map((p) => (
                        <SelectItem key={p.id} value={p.id}>
                          {providerCatalog[providerVendor(p)]?.name ?? p.name}
                          {p.name !== providerCatalog[providerVendor(p)]?.name
                            ? ` · ${p.name}`
                            : ""}{" "}
                          · {availableProviderModelIds(p).length} 个模型
                        </SelectItem>
                      ))}
                  </SelectContent>
                </Select>
              </Field>
              {!providers.some((p) => p.configured) && (
                <p className="text-body text-fg-muted">
                  尚无已配置的供应商，请先在「模型与供应商」中添加。
                </p>
              )}
              {chosen && (
                <>
                  <Field>
                    <FieldLabel>
                      {!usingDynamic &&
                      [
                        "opencode",
                        "claude-desktop",
                        "codex",
                        "hermes",
                      ].includes(draft.agentId)
                        ? "分组默认模型"
                        : "目标模型"}
                    </FieldLabel>
                    <Combobox<string>
                      items={modelIds}
                      value={modelIds.includes(model) ? model : null}
                      disabled={!!busy || !modelIds.length}
                      limit={200}
                      onValueChange={(value) => {
                        if (value && modelIds.includes(value)) {
                          onModelChange(value);
                        }
                      }}
                    >
                      <ComboboxInput
                        aria-label="目标模型"
                        placeholder="搜索已启用的模型"
                        triggerAriaLabel="展开可用模型"
                      />
                      <ComboboxContent>
                        <ComboboxEmpty>没有匹配的已启用模型。</ComboboxEmpty>
                        <ComboboxList>
                          {(id: string) => (
                            <ComboboxItem key={id} value={id}>
                              {id}
                              {id === chosen.model ? " · 默认" : ""}
                            </ComboboxItem>
                          )}
                        </ComboboxList>
                      </ComboboxContent>
                    </Combobox>
                    {!modelIds.length && (
                      <FieldDescription>
                        此连接没有已启用模型，请先在供应商详情中启用。
                      </FieldDescription>
                    )}
                  </Field>
                  <div className="flex flex-wrap items-center gap-2 text-label text-fg-muted">
                    <span className="break-all font-mono">
                      {chosen.endpoint}
                    </span>
                    {converted && !usingDynamic && (
                      <Badge size="sm" status="info">
                        自动转换协议（
                        {draft.agentId === "codex"
                          ? "Responses"
                          : draft.agentId === "hermes"
                            ? "Chat Completions"
                            : "Messages"}{" "}
                        → {chosen.protocol}）
                      </Badge>
                    )}
                  </div>
                  {!dynamicBinding &&
                    [
                      "claude",
                      "opencode",
                      "claude-desktop",
                      "codex",
                      "hermes",
                    ].includes(draft.agentId) && (
                      <Switch
                        label="启用免重启固定入口（首次重启一次，后续换模型/服务免重启）"
                        checked={enrollDynamic}
                        disabled={!!busy}
                        onCheckedChange={onEnrollDynamicChange}
                      />
                    )}
                </>
              )}
            </FieldGroup>
            {!verified && chosen && (
              <div className="space-y-1.5 text-label text-fg-muted">
                <p>
                  切换前需要验证 {modelsToVerify.length} 个模型（待验证：
                  {modelsToVerify.slice(0, 4).join("、")}
                  {modelsToVerify.length > 4 ? " 等" : ""}
                  。），将发送短请求并可能产生费用。
                </p>
                {publishesCatalog && modelIds.length > 1 && (
                  <div className="flex flex-wrap items-center gap-3">
                    <Button asChild variant="link" size="sm">
                      <a href={providerModelsHref(chosen.id)} onClick={onClose}>
                        管理启用模型
                      </a>
                    </Button>
                    <Button asChild variant="link" size="sm">
                      <a href="#/model-services" onClick={onClose}>
                        打开模型服务
                      </a>
                    </Button>
                  </div>
                )}
              </div>
            )}
            {!draft.error && (
              <details className="rounded-lg border border-border-subtle px-3 py-2">
                <summary className="cursor-pointer text-label font-medium text-fg-muted">
                  查看当前配置与影响详情
                </summary>
                <div className="mt-2.5 space-y-2.5 text-label text-fg-muted">
                  <ConfigDetails config={draft} />
                  {chosen && publishesCatalog && modelIds.length > 1 && (
                    <div className="flex flex-wrap items-center gap-2">
                      <span>
                        此固定入口会同步该供应商全部 {modelIds.length}{" "}
                        个已启用模型。
                      </span>
                      <Button
                        variant="link"
                        size="sm"
                        disabled={!!busy}
                        onClick={() =>
                          onOpenFromDraft(providerModelsHref(chosen.id))
                        }
                      >
                        管理启用模型
                      </Button>
                    </div>
                  )}
                  <p>
                    上游密钥留在钥匙串，客户端仅保存本机网关令牌；调用时保持
                    Local Agent 运行。
                  </p>
                </div>
              </details>
            )}
            {verificationProgress && (
              <p role="status" className="text-body text-fg-muted">
                {verificationProgress}
              </p>
            )}
            <DialogFooter>
              <Button variant="tertiary" disabled={!!busy} onClick={onClose}>
                取消
              </Button>
              <Button
                variant="neutral"
                loading={busy === "prepare"}
                disabled={
                  !!busy ||
                  (!nativeSelection && (!chosen || !modelIds.includes(model)))
                }
                onClick={onPrepare}
              >
                {usingDynamic && verified
                  ? "生成动态路由预览"
                  : verified
                    ? "生成切换预览与备份"
                    : publishesCatalog && modelIds.length > 1
                      ? `验证 ${modelsToVerify.length} 个模型并生成预览`
                      : "验证并生成预览"}
              </Button>
            </DialogFooter>
          </div>
        )}
      </DialogContent>
    </Dialog>
  );
}
