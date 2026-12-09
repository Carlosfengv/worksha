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
import type { ProviderTransaction } from "@/features/providers/types";
import type { ReactNode } from "react";
import { ConfigCleanupNotice } from "./provider-config-details";

export interface ProviderRestartFeedback {
  transactionId: string;
  status: "default" | "warning" | "danger";
  title: string;
  message: string;
}

export function ProviderRestartDialog({
  restart,
  busy,
  checking,
  desktopRestart,
  dialogOnly,
  feedback,
  needsVerification,
  verificationControl,
  onClose,
  onReload,
  onAct,
}: {
  restart: ProviderTransaction | null;
  busy: string | null;
  checking: boolean;
  desktopRestart: boolean;
  dialogOnly: boolean;
  feedback: ProviderRestartFeedback | null;
  needsVerification: (transaction: ProviderTransaction) => boolean;
  verificationControl: (transaction: ProviderTransaction) => ReactNode;
  onClose: () => void;
  onReload: () => void;
  onAct: (
    id: string,
    kind: "apply" | "restart" | "defer" | "cancel" | "restore",
  ) => void;
}) {
  const hermesRestart = restart?.agentId === "hermes";
  const canAutoRestart = desktopRestart || hermesRestart;
  return (
    <Dialog
      open={!!restart}
      onOpenChange={(open) => {
        if (!open && !busy) onClose();
      }}
    >
      <DialogContent
        size="lg"
        className="max-h-[calc(100dvh-2rem)] overflow-y-auto"
      >
        <DialogHeader>
          <DialogTitle>重启 Agent 并生效</DialogTitle>
          <DialogDescription>
            目标：{restart?.targetName}（原配置已加密备份）。
            {hermesRestart
              ? "点击「一键应用并重启」将自动停止运行中的 Hermes 进程（含后台 Gateway）、写入配置，并在原 Gateway 运行时自动重启。"
              : desktopRestart
                ? "确认后将安全退出并重启客户端（不会强制结束进程）。"
                : "请先在终端退出 CLI，应用配置后在原项目目录重新启动。"}
          </DialogDescription>
        </DialogHeader>
        {restart?.routing?.models && restart.routing.models.length > 1 && (
          <p className="text-label text-fg-muted">
            同一 Provider 分组包含 {restart.routing.models.length} 个模型：
            {restart.routing.models.join("、")}。
          </p>
        )}
        {restart?.agentId === "codex" && (
          <Alert status="warning">
            <AlertTitle>同时影响 Codex CLI 与桌面端</AlertTitle>
            <AlertDescription>
              两端共用配置，请先退出 CLI；自动操作仅重启桌面端。
            </AlertDescription>
          </Alert>
        )}
        {restart ? <ConfigCleanupNotice transaction={restart} /> : null}
        {restart && verificationControl(restart)}
        {feedback && restart && feedback.transactionId === restart.id && (
          <Alert
            status={feedback.status}
            role={feedback.status === "danger" ? "alert" : "status"}
          >
            <AlertTitle>{feedback.title}</AlertTitle>
            <AlertDescription>{feedback.message}</AlertDescription>
          </Alert>
        )}
        <DialogFooter className="flex-wrap">
          {dialogOnly && restart?.state === "pending" && (
            <Button
              variant="tertiary"
              disabled={!!busy}
              onClick={() => onAct(restart.id, "cancel")}
            >
              撤销待应用
            </Button>
          )}
          <Button
            variant="tertiary"
            disabled={!!busy}
            onClick={() => {
              if (restart?.state === "applied") onClose();
              else if (restart) onAct(restart.id, "defer");
            }}
          >
            稍后手动重启
          </Button>
          <Button
            variant="neutral"
            disabled={
              !!busy || checking || (!!restart && needsVerification(restart))
            }
            onClick={() => restart && onAct(restart.id, "apply")}
          >
            {canAutoRestart ? "已退出，应用后手动启动" : "已退出，应用配置"}
          </Button>
          <Button
            variant="tertiary"
            loading={checking}
            disabled={!!busy}
            onClick={onReload}
          >
            重新检查运行状态
          </Button>
          {canAutoRestart && (
            <Button
              loading={!!busy}
              disabled={
                !!busy || checking || (!!restart && needsVerification(restart))
              }
              onClick={() => restart && onAct(restart.id, "restart")}
            >
              {hermesRestart ? "一键应用并重启" : "确认重启并生效"}
            </Button>
          )}
        </DialogFooter>
      </DialogContent>
    </Dialog>
  );
}
