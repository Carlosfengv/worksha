import { useState } from "react";
import { Alert, AlertDescription, AlertTitle } from "@/components/ui/alert";
import { Button } from "@/components/ui/button";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import {
  InlineNotice,
  InlineNoticeAction,
  InlineNoticeContent,
} from "@/components/ui/inline-notice";
import { useSharedQuery } from "@/shared/hooks/use-shared-read";
import { createReadResourceFamily } from "@/shared/lib/read-resource";
import { agentsApi, type TelemetryStatus } from "../api";

export const telemetryStatusResource = createReadResourceFamily(
  agentsApi.nativeTelemetry,
  {
    interval: 5000,
  },
);

export function CodexTelemetryDialog({
  open,
  mode,
  status,
  busy,
  error,
  onOpenChange,
  onConfirm,
  onManualExport,
}: {
  open: boolean;
  mode: "enable" | "disable";
  status: TelemetryStatus;
  busy: boolean;
  error: string;
  onOpenChange: (open: boolean) => void;
  onConfirm: () => void;
  onManualExport?: () => void;
}) {
  const config = status.config;
  const configPath = config?.configPath ?? "~/.codex/config.toml";
  const customBlocked = mode === "enable" && config?.state === "custom";
  const invalidBlocked = mode === "enable" && config?.state === "invalid";
  const managedInstalled = config?.state === "installed";

  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogContent size="lg">
        <DialogHeader>
          <DialogTitle>
            {mode === "enable"
              ? "开启 Codex 速度与首字延迟监测"
              : "关闭 Codex 速度与首字延迟监测"}
          </DialogTitle>
          <DialogDescription>
            {mode === "enable"
              ? "修改用户级 Codex 配置后可由系统自动接收模型流耗时与速度指标，随时可一键关闭并还原。"
              : managedInstalled
                ? "将停止本机接收端，并自动移除本应用写入的 [otel] 配置段。"
                : "将停止本机接收端并吊销令牌，不会修改现有的 Codex 配置文件。"}
          </DialogDescription>
        </DialogHeader>

        {mode === "enable" ? (
          <div className="space-y-3 text-label">
            <div className="grid gap-3 sm:grid-cols-2">
              <div className="space-y-2 rounded-xl border border-border bg-surface-raised p-3">
                <p className="text-body font-medium text-fg-default">
                  修改 config.toml（推荐）
                </p>
                <ul className="list-disc space-y-1 ps-4 text-fg-muted">
                  <li>
                    每完成一个模型流即可显示{" "}
                    <strong className="font-medium text-fg-default">
                      首字延迟（TTFT）
                    </strong>{" "}
                    与{" "}
                    <strong className="font-medium text-fg-default">
                      生成速度（Token/s）
                    </strong>
                    。
                  </li>
                  <li>
                    系统自动加密备份原文件，仅写入本机接收配置，强制关闭提示词、回复正文与工具内容上报。
                  </li>
                  <li>
                    关闭时自动按指纹还原，不改动其他配置；修改后需
                    <strong className="font-medium text-fg-default">
                      重启一次 ChatGPT / Codex 客户端
                    </strong>
                    生效。
                  </li>
                </ul>
              </div>
              <div className="space-y-2 rounded-xl border border-border bg-surface-base p-3">
                <p className="text-body font-medium text-fg-default">
                  不修改 config.toml（保持纯只读）
                </p>
                <ul className="list-disc space-y-1 ps-4 text-fg-muted">
                  <li>保持 Codex 配置文件原样，不做任何写入。</li>
                  <li>
                    可继续查看会话历史、执行阶段与本轮已花费 Token，但
                    <strong className="font-medium text-fg-default">
                      不提供生成速度（Token/s）
                    </strong>
                    。
                  </li>
                  <li>
                    首字延迟（TTFT）仅在每轮任务完全结束后由原生日志补报，进行中不显示。
                  </li>
                </ul>
              </div>
            </div>

            <p className="break-all text-fg-muted">目标文件：{configPath}</p>

            {customBlocked && (
              <Alert>
                <AlertTitle>检测到已有自定义 [otel] 配置</AlertTitle>
                <AlertDescription>
                  为避免覆盖你或组织已配置的遥测导出器，系统未自动修改此文件。你可以保持不修改，或点击下方“手动导出配置片段”自行合并。
                </AlertDescription>
              </Alert>
            )}
            {invalidBlocked && (
              <Alert>
                <AlertTitle>Codex 配置文件格式异常</AlertTitle>
                <AlertDescription>
                  当前 config.toml 无法按 TOML 解析，为保护原文件未自动写入。
                </AlertDescription>
              </Alert>
            )}
          </div>
        ) : (
          <div className="space-y-2 text-label text-fg-muted">
            <p className="break-all">配置文件：{configPath}</p>
            <p>
              {managedInstalled
                ? "系统会校验 [otel] 指纹，仅移除本应用写入的配置并保留其他设置；重启 Codex 客户端后生效。"
                : "由于当前 [otel] 为手动配置或已在外部修改，关闭时仅停止本机接收端，保留原文件不变。"}
            </p>
          </div>
        )}

        {error && (
          <Alert className="mt-3">
            <AlertTitle>操作未完成</AlertTitle>
            <AlertDescription>{error}</AlertDescription>
          </Alert>
        )}

        <DialogFooter>
          {customBlocked && onManualExport && (
            <Button
              size="sm"
              variant="secondary"
              disabled={busy}
              onClick={onManualExport}
            >
              手动导出配置片段
            </Button>
          )}
          <Button
            size="sm"
            variant="tertiary"
            disabled={busy}
            onClick={() => onOpenChange(false)}
          >
            {mode === "enable" ? "暂不修改" : "取消"}
          </Button>
          <Button
            size="sm"
            loading={busy}
            disabled={customBlocked || invalidBlocked}
            onClick={onConfirm}
          >
            {mode === "enable"
              ? "确认修改并开启"
              : managedInstalled
                ? "确认关闭并还原"
                : "确认关闭"}
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}

export function CodexTelemetryBanner() {
  const query = useSharedQuery(telemetryStatusResource, "codex");
  const [open, setOpen] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const current = query.data;

  if (
    !current ||
    current.state === "paused" ||
    current.state === "receiving" ||
    current.state === "idle"
  ) {
    return null;
  }

  const confirmEnable = async () => {
    setBusy(true);
    setError("");
    try {
      await agentsApi.setCodexManagedTelemetry(
        true,
        current.revision,
        current.config?.revision ?? null,
      );
      setOpen(false);
      await query.invalidate();
    } catch (reason) {
      setError(reason instanceof Error ? reason.message : String(reason));
      await query.invalidate();
    } finally {
      setBusy(false);
    }
  };

  const manualExport = async () => {
    setBusy(true);
    setError("");
    try {
      const result = await agentsApi.changeNativeTelemetry(
        "codex",
        true,
        current.revision,
      );
      if (!("cancelled" in result)) {
        setOpen(false);
      }
      await query.invalidate();
    } catch (reason) {
      setError(reason instanceof Error ? reason.message : String(reason));
    } finally {
      setBusy(false);
    }
  };

  return (
    <div className="border-b border-border px-3.5 py-2">
      <InlineNotice
        variant="emphasized"
        tone="info"
        className="w-full px-2.5 py-1.5 text-label"
      >
        <InlineNoticeContent className="flex-1">
          {current.enabled
            ? "已开启 Codex 指标监测，重启 ChatGPT / Codex 客户端后将自动显示 TTFT 与 Token/s。"
            : "Codex 桌面实时通道不可用，当前仅在轮次结束后补报首字延迟且无 Token/s。"}
        </InlineNoticeContent>
        {!current.enabled && (
          <InlineNoticeAction>
            <button
              type="button"
              className="cursor-pointer text-label"
              onClick={() => {
                setError("");
                setOpen(true);
              }}
            >
              一键开启监测
            </button>
          </InlineNoticeAction>
        )}
      </InlineNotice>
      <CodexTelemetryDialog
        open={open}
        mode="enable"
        status={current}
        busy={busy}
        error={error}
        onOpenChange={(next) => {
          if (!busy) setOpen(next);
        }}
        onConfirm={() => void confirmEnable()}
        onManualExport={() => void manualExport()}
      />
    </div>
  );
}
