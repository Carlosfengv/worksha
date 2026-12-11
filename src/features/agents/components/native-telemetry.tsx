import { useState } from "react";
import { Button } from "@/components/ui/button";
import { useSharedQuery } from "@/shared/hooks/use-shared-read";
import { date } from "@/features/sessions/display";
import { agentsApi, type TelemetryAgent, type TelemetryStatus } from "../api";
import {
  CodexTelemetryDialog,
  telemetryStatusResource,
} from "./codex-telemetry-dialog";

const labels: Record<TelemetryStatus["state"], string> = {
  disabled: "已关闭",
  waiting: "等待有效样本",
  receiving: "近期收到样本",
  idle: "近期无新样本",
  unavailable: "接收端暂不可用",
  paused: "请求插件已停用",
  streaming: "已连接本机事件流",
  source_paused: "本机会话读取已关闭",
};

const copy = {
  codex: {
    title: "Codex 原生遥测",
    enable: "一键开启监测",
    enabled:
      "已自动更新 ~/.codex/config.toml 并加密备份原配置，重启 ChatGPT / Codex 客户端后自动生效。",
    manualEnabled:
      "配置片段已保存。合并到 Codex 的用户级 config.toml 后重启客户端。",
    disable: "关闭监测并还原",
    disabledRestored:
      "已停止接收并自动还原 ~/.codex/config.toml，重启客户端后生效。",
    disabled: "已停止接收并吊销令牌；原自定义或手动配置未改动。",
  },
  claude: {
    title: "Claude Code 原生遥测",
    enable: "开启并保存启动脚本",
    enabled: "脚本已保存。在终端加载它，再用 worksha_claude 启动新会话。",
    disable: "停止接收并撤权",
    disabled: "已停止接收。下次请用原来的命令启动 Claude Code。",
  },
  opencode: {
    title: "OpenCode 本机事件",
    enable: "允许读取事件流",
    enabled: "已授权读取 OpenCode 2.x 本机服务的事件。",
    disable: "停止读取并撤权",
    disabled: "已停止读取事件流。",
  },
};

export function NativeTelemetry({ agent }: { agent: TelemetryAgent }) {
  const status = useSharedQuery(telemetryStatusResource, agent);
  const [busy, setBusy] = useState(false);
  const [dialogMode, setDialogMode] = useState<"enable" | "disable" | null>(
    null,
  );
  const [feedback, setFeedback] = useState("");
  const [error, setError] = useState("");
  const current = status.data;
  const opencode = agent === "opencode";
  const codex = agent === "codex";
  const text = copy[agent];

  const change = async (grant: TelemetryStatus) => {
    setBusy(true);
    setFeedback("");
    setError("");
    try {
      const result = await agentsApi.changeNativeTelemetry(
        agent,
        !grant.enabled,
        grant.revision,
      );
      if (!("cancelled" in result)) {
        setFeedback(
          grant.enabled
            ? text.disabled
            : codex
              ? copy.codex.manualEnabled
              : text.enabled,
        );
        setDialogMode(null);
      }
    } catch (reason) {
      setError(reason instanceof Error ? reason.message : String(reason));
    } finally {
      await status.invalidate();
      setBusy(false);
    }
  };

  const confirmCodexManaged = async () => {
    if (!current || !dialogMode) return;
    setBusy(true);
    setFeedback("");
    setError("");
    try {
      const enable = dialogMode === "enable";
      const result = await agentsApi.setCodexManagedTelemetry(
        enable,
        current.revision,
        current.config?.revision ?? null,
      );
      setDialogMode(null);
      setFeedback(
        enable
          ? copy.codex.enabled
          : result.configRemoved
            ? copy.codex.disabledRestored
            : copy.codex.disabled,
      );
    } catch (reason) {
      setError(reason instanceof Error ? reason.message : String(reason));
    } finally {
      await status.invalidate();
      setBusy(false);
    }
  };

  const codexStatusText =
    codex && current
      ? current.enabled
        ? current.state === "waiting" && current.config?.state === "installed"
          ? "已写入配置 · 重启 ChatGPT / Codex 客户端后生效"
          : current.state === "receiving"
            ? "已生效 · 正在接收模型流指标"
            : labels[current.state]
        : current.config?.state === "custom"
          ? "已关闭 · 检测到自定义 [otel] 配置（未自动修改）"
          : labels[current.state]
      : null;

  return (
    <section aria-label={text.title} className="space-y-2">
      <h3 className="text-title font-medium">{text.title}</h3>
      <p className="text-label text-fg-muted">
        {opencode
          ? "读取已认证的 OpenCode 2.x 本机服务，补充执行、首 Token 和工具事件。断连时继续显示 SQLite 会话历史。"
          : codex
            ? "通过本机 OTLP 接收 Codex 模型流首字延迟（TTFT）与生成速度（Token/s）。开启前可对比修改或不修改 config.toml 的区别，最多保留最近 7 天元数据。"
            : "通过本机 OTLP 接收会话诊断。最多显示最近 7 天的元数据，保存的文件含专用令牌。"}
      </p>
      {!opencode && (
        <p className="text-label text-fg-muted">
          组织管理的 exporter 由管理员配置，系统不会覆盖已有自定义配置。
        </p>
      )}
      {status.error ? (
        <div className="space-y-2">
          <p role="alert">{status.error}</p>
          <Button
            size="sm"
            variant="tertiary"
            onClick={() => void status.reload()}
          >
            重新检查
          </Button>
        </div>
      ) : current ? (
        <>
          <p role="status" className="text-body">
            {codexStatusText ??
              (opencode && current.state === "unavailable"
                ? "本机事件流暂不可用"
                : opencode && current.state === "waiting"
                  ? "正在连接本机服务"
                  : labels[current.state])}
            {current.lastReceivedMs !== null &&
              ` · 最近收到 ${date(new Date(current.lastReceivedMs).toISOString())}`}
          </p>
          {(current.state !== "paused" || current.enabled) && (
            <div className="flex flex-wrap items-center gap-2">
              {codex ? (
                <>
                  <Button
                    size="sm"
                    variant={current.enabled ? "tertiary" : "secondary"}
                    loading={busy}
                    onClick={() => {
                      setError("");
                      setDialogMode(current.enabled ? "disable" : "enable");
                    }}
                  >
                    {current.enabled
                      ? current.config?.state === "installed"
                        ? copy.codex.disable
                        : "停止接收并撤权"
                      : copy.codex.enable}
                  </Button>
                  {!current.enabled && (
                    <Button
                      size="sm"
                      variant="ghost"
                      disabled={busy}
                      onClick={() => void change(current)}
                    >
                      手动导出配置片段
                    </Button>
                  )}
                </>
              ) : (
                <Button
                  size="sm"
                  variant={current.enabled ? "tertiary" : "secondary"}
                  loading={busy}
                  onClick={() => void change(current)}
                >
                  {current.enabled ? text.disable : text.enable}
                </Button>
              )}
            </div>
          )}
          {codex && dialogMode && (
            <CodexTelemetryDialog
              open
              mode={dialogMode}
              status={current}
              busy={busy}
              error={error}
              onOpenChange={(next) => {
                if (!next && !busy) setDialogMode(null);
              }}
              onConfirm={() => void confirmCodexManaged()}
              onManualExport={() => void change(current)}
            />
          )}
        </>
      ) : (
        <p role="status" className="text-label text-fg-muted">
          正在检查遥测状态
        </p>
      )}
      {feedback && (
        <p role="status" className="text-label">
          {feedback}
        </p>
      )}
      {error && !dialogMode && (
        <p role="alert" className="text-label">
          {error}
        </p>
      )}
    </section>
  );
}
