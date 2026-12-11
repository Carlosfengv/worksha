import { useCallback, useEffect, useState } from "react";
import { Alert, AlertDescription, AlertTitle } from "@/components/ui/alert";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Checkbox } from "@/components/ui/checkbox";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import { domainApi } from "@/features/domain/api";
import { DomainConsentControls } from "@/features/domain/consent-controls";
import type { Status } from "../../../contracts/plugins/sources/types";
import { agentOnboardingApi, fullPluginsApi } from "./api";
import { OnboardingPathList } from "./onboarding-paths";
import type {
  OnboardingApplyResult,
  OnboardingInspectInput,
  OnboardingPreview,
} from "./onboarding-types";

export function useOnboardingPreview(
  input: OnboardingInspectInput | null,
  enabled: boolean,
) {
  const [preview, setPreview] = useState<OnboardingPreview | null>(null);
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const kind = input?.kind ?? null;
  const agentId = input?.agentId ?? null;

  const load = useCallback(async () => {
    if (!kind) return;
    setLoading(true);
    setError(null);
    try {
      const result = await agentOnboardingApi.inspect({
        kind,
        ...(agentId ? { agentId } : {}),
      });
      setPreview(result);
    } catch (reason) {
      setPreview(null);
      setError(reason instanceof Error ? reason.message : String(reason));
    } finally {
      setLoading(false);
    }
  }, [kind, agentId]);

  useEffect(() => {
    if (!enabled || !kind) return;
    let active = true;
    setLoading(true);
    setError(null);
    void agentOnboardingApi
      .inspect({ kind, ...(agentId ? { agentId } : {}) })
      .then((result) => {
        if (active) setPreview(result);
      })
      .catch((reason) => {
        if (active) {
          setPreview(null);
          setError(reason instanceof Error ? reason.message : String(reason));
        }
      })
      .finally(() => {
        if (active) setLoading(false);
      });
    return () => {
      active = false;
    };
  }, [enabled, kind, agentId]);

  return { preview, loading, error, reload: load };
}

export function BundledOnboardingDialog({
  open,
  onOpenChange,
  kind,
  pluginId,
  digest,
  displayName,
  onCompleted,
  onOpenManualPicker,
}: {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  kind: "antigravity" | "dsh";
  pluginId: string;
  digest: string;
  displayName: string;
  onCompleted: () => Promise<void>;
  onOpenManualPicker?: () => Promise<void>;
}) {
  const { preview, loading, error, reload } = useOnboardingPreview(
    { kind },
    open,
  );
  const [installBridge, setInstallBridge] = useState(kind === "antigravity");
  const [authorizeDefault, setAuthorizeDefault] = useState(
    kind === "antigravity",
  );
  const [enableUnified, setEnableUnified] = useState(true);
  const [persistWatch, setPersistWatch] = useState(true);
  const [persistMetadata, setPersistMetadata] = useState(false);
  const [busy, setBusy] = useState(false);
  const [actionError, setActionError] = useState<string | null>(null);
  const [result, setResult] = useState<OnboardingApplyResult | null>(null);

  useEffect(() => {
    if (!open) {
      setActionError(null);
      setResult(null);
      return;
    }
    if (!preview) return;
    if (kind === "antigravity") {
      setInstallBridge(preview.canInstallBridge);
      setAuthorizeDefault(preview.canAuthorizeDefaultSource);
    } else {
      setInstallBridge(false);
      setAuthorizeDefault(preview.canAuthorizeDefaultSource);
    }
    setEnableUnified(preview.canAuthorizeDefaultSource);
    setPersistWatch(preview.canPersistWatch);
  }, [open, preview, kind]);

  const submit = async () => {
    if (busy) return;
    setBusy(true);
    setActionError(null);
    try {
      const outcome = await agentOnboardingApi.apply({
        pluginId,
        digest,
        installBridge: kind === "antigravity" && installBridge,
        authorizeDefaultSource: authorizeDefault,
        enableUnifiedDisplay: authorizeDefault && enableUnified,
        persistWatch: authorizeDefault && enableUnified && persistWatch,
        persistMetadata: authorizeDefault && enableUnified && persistMetadata,
      });
      setResult(outcome);
      await onCompleted();
      if (outcome.completed) {
        onOpenChange(false);
      }
    } catch (reason) {
      setActionError(reason instanceof Error ? reason.message : String(reason));
    } finally {
      setBusy(false);
    }
  };

  const openBridgeFolder = async () => {
    setActionError(null);
    try {
      if (kind === "antigravity") await fullPluginsApi.openAntigravityBridge();
      else await fullPluginsApi.openDshBridges();
    } catch (reason) {
      setActionError(reason instanceof Error ? reason.message : String(reason));
    }
  };

  return (
    <Dialog
      open={open}
      onOpenChange={(next) => {
        if (!busy) onOpenChange(next);
      }}
    >
      <DialogContent size="lg">
        <DialogHeader>
          <DialogTitle>配置并接入「{displayName}」</DialogTitle>
          <DialogDescription>
            以下路径由本机后台按官方约定预检并预填，请核对路径与勾选范围后确认。所有授权均可随时单独撤销。
          </DialogDescription>
        </DialogHeader>
        <div className="max-h-[60vh] space-y-3 overflow-y-auto pr-1">
          <OnboardingPathList
            preview={preview}
            loading={loading}
            error={error}
            onRecheck={() => void reload()}
          />
          {preview && (
            <div className="space-y-2 rounded-lg border border-border p-3">
              <p className="text-label font-medium text-fg-default">
                确认后由后台执行以下操作
              </p>
              {kind === "antigravity" && (
                <label className="flex items-start gap-2 text-label">
                  <Checkbox
                    checked={installBridge}
                    disabled={busy || !preview.canInstallBridge}
                    onCheckedChange={(v) => setInstallBridge(v === true)}
                  />
                  <span>
                    {preview.bridgeAlreadyInstalled
                      ? "同步最新随附的 Antigravity 只读桥接插件"
                      : "安装随附的 Antigravity 只读桥接插件（不修改 Antigravity 配置与凭据）"}
                  </span>
                </label>
              )}
              <label className="flex items-start gap-2 text-label">
                <Checkbox
                  checked={authorizeDefault}
                  disabled={busy || !preview.canAuthorizeDefaultSource}
                  onCheckedChange={(v) => setAuthorizeDefault(v === true)}
                />
                <span>
                  {kind === "antigravity"
                    ? "初始化并授权读取默认只读快照（facts.jsonl）"
                    : preview.defaultSourceReady
                      ? "直接授权读取默认只读快照（facts.jsonl）"
                      : "默认快照尚未生成（请先在 DeepSeek Harness 中启用桥接后点击重新检测）"}
                </span>
              </label>
              {authorizeDefault && (
                <div className="space-y-2 pl-6">
                  <label className="flex items-start gap-2 text-label">
                    <Checkbox
                      checked={enableUnified}
                      disabled={busy}
                      onCheckedChange={(v) => setEnableUnified(v === true)}
                    />
                    <span>
                      同时加入统一会话展示（总览、Sessions、调用与 MCP）
                    </span>
                  </label>
                  {enableUnified && preview.canPersistWatch && (
                    <label className="flex items-start gap-2 text-label">
                      <Checkbox
                        checked={persistWatch}
                        disabled={busy}
                        onCheckedChange={(v) => setPersistWatch(v === true)}
                      />
                      <span>允许应用重启后继续自动读取并监听此快照文件</span>
                    </label>
                  )}
                  {enableUnified && (
                    <label className="flex items-start gap-2 text-label">
                      <Checkbox
                        checked={persistMetadata}
                        disabled={busy}
                        onCheckedChange={(v) => setPersistMetadata(v === true)}
                      />
                      <span>保存会话元数据</span>
                    </label>
                  )}
                </div>
              )}
            </div>
          )}
          {result && (
            <Alert>
              <AlertTitle>
                {result.completed ? "接入已完成" : "部分步骤未能完成"}
              </AlertTitle>
              <AlertDescription>
                <ul className="mt-1 space-y-1">
                  {result.steps.map((step) => (
                    <li
                      key={step.id}
                      className="flex flex-wrap items-center gap-1.5 text-label"
                    >
                      <Badge
                        size="sm"
                        status={
                          step.status === "done"
                            ? "success"
                            : step.status === "failed"
                              ? "warning"
                              : "neutral"
                        }
                      >
                        {step.status === "done"
                          ? "已完成"
                          : step.status === "failed"
                            ? "失败"
                            : "已跳过"}
                      </Badge>
                      <span>{step.label}</span>
                      {step.detail && (
                        <span className="text-fg-muted">· {step.detail}</span>
                      )}
                    </li>
                  ))}
                </ul>
              </AlertDescription>
            </Alert>
          )}
          {actionError && (
            <p role="alert" className="text-label text-fg-muted">
              {actionError}
            </p>
          )}
        </div>
        <DialogFooter className="flex-wrap gap-2">
          <Button
            variant="tertiary"
            size="sm"
            disabled={busy}
            onClick={() => void openBridgeFolder()}
          >
            打开桥接文件夹
          </Button>
          {onOpenManualPicker && (
            <Button
              variant="tertiary"
              size="sm"
              disabled={busy}
              onClick={() => {
                onOpenChange(false);
                void onOpenManualPicker();
              }}
            >
              手动选择其他文件…
            </Button>
          )}
          <Button
            variant="ghost"
            disabled={busy}
            onClick={() => onOpenChange(false)}
          >
            取消
          </Button>
          <Button loading={busy} onClick={() => void submit()}>
            确认并完成接入
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}

export function ThirdPartySourceWizardDialog({
  open,
  onOpenChange,
  status,
  busy,
  run,
  onConsentChanged,
  readLabel = "读取插件数据",
}: {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  status: Status;
  busy: boolean;
  run: (operation: () => Promise<unknown>) => void;
  onConsentChanged: () => void;
  readLabel?: string;
}) {
  const { manifest, digest, grantRevision } = status;
  const target = { pluginId: manifest.id, digest };
  const sourceId = manifest.source
    ? `${manifest.id}:${manifest.source.id}`
    : `${manifest.id}:source`;

  return (
    <Dialog open={open} onOpenChange={(next) => !busy && onOpenChange(next)}>
      <DialogContent size="lg">
        <DialogHeader>
          <DialogTitle>配置第三方来源「{manifest.displayName}」</DialogTitle>
          <DialogDescription>
            第三方上传插件不自动预填本机路径，请按步骤通过系统原生文件对话框显式授权。
          </DialogDescription>
        </DialogHeader>
        <div className="max-h-[60vh] space-y-3 overflow-y-auto pr-1">
          <div className="space-y-2 rounded-lg border border-border p-3">
            <div className="flex items-center justify-between gap-2">
              <span className="text-label font-medium">
                步骤 1 · 选择并授权数据文件
              </span>
              <Badge
                size="sm"
                status={status.sourceAuthorized ? "success" : "neutral"}
              >
                {status.sourceAuthorized ? "已授权" : "待选择"}
              </Badge>
            </div>
            <p className="break-all text-label text-fg-muted">
              当前文件：{status.sourceLabel ?? "未授权"}
            </p>
            <Button
              size="sm"
              variant="tertiary"
              disabled={busy || !status.runtimeActive}
              onClick={() => run(() => domainApi.authorizeSource(target))}
            >
              通过系统对话框选择文件
            </Button>
          </div>
          <div className="space-y-2 rounded-lg border border-border p-3">
            <div className="flex items-center justify-between gap-2">
              <span className="text-label font-medium">
                步骤 2 · 读取并核验数据
              </span>
              <Badge
                size="sm"
                status={
                  status.freshness === "current"
                    ? "success"
                    : status.freshness === "failed"
                      ? "warning"
                      : "neutral"
                }
              >
                {status.freshness === "current"
                  ? "已读取"
                  : status.freshness === "failed"
                    ? "读取失败"
                    : "待读取"}
              </Badge>
            </div>
            <Button
              size="sm"
              variant="tertiary"
              disabled={busy || !status.sourceAuthorized}
              onClick={() => run(() => domainApi.refreshSource(target))}
            >
              {readLabel}
            </Button>
          </div>
          {status.runtimeActive && manifest.source && (
            <div className="space-y-2 rounded-lg border border-border p-3">
              <div className="flex items-center justify-between gap-2">
                <span className="text-label font-medium">
                  步骤 3 · 加入统一会话展示
                </span>
                <Badge
                  size="sm"
                  status={status.unifiedAuthorized ? "success" : "neutral"}
                >
                  {status.unifiedAuthorized ? "已加入" : "未加入"}
                </Badge>
              </div>
              <DomainConsentControls
                key={`wizard:${digest}:${grantRevision}`}
                pluginId={manifest.id}
                digest={digest}
                sourceId={sourceId}
                fullFacts
                onChanged={onConsentChanged}
              />
            </div>
          )}
        </div>
        <DialogFooter>
          <Button variant="ghost" onClick={() => onOpenChange(false)}>
            完成
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}
