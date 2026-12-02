import { useState } from "react";
import { Button } from "@/components/ui/button";
import { useSharedQuery } from "@/shared/hooks/use-shared-read";
import { createReadResourceFamily } from "@/shared/lib/read-resource";
import { date } from "@/features/sessions/display";
import { agentsApi, type TelemetryAgent, type TelemetryStatus } from "../api";

const telemetry = createReadResourceFamily(agentsApi.nativeTelemetry, {
  interval: 5000,
});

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
    enable: "开启并保存配置",
    enabled: "配置片段已保存。合并到 Codex 的用户级 config.toml 后重启客户端。",
    disable: "停止接收并撤权",
    disabled: "已停止接收。请从 Codex 配置移除此 exporter，再重启客户端。",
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
  const status = useSharedQuery(telemetry, agent);
  const [busy, setBusy] = useState(false);
  const [feedback, setFeedback] = useState("");
  const [error, setError] = useState("");
  const current = status.data;
  const opencode = agent === "opencode";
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
        setFeedback(grant.enabled ? text.disabled : text.enabled);
      }
    } catch (reason) {
      setError(reason instanceof Error ? reason.message : String(reason));
    } finally {
      await status.invalidate();
      setBusy(false);
    }
  };

  return (
    <section aria-label={text.title} className="space-y-2">
      <h3 className="text-title font-medium">{text.title}</h3>
      <p className="text-label text-fg-muted">
        {opencode
          ? "读取已认证的 OpenCode 2.x 本机服务，补充执行、首 Token 和工具事件。断连时继续显示 SQLite 会话历史。"
          : "通过本机 OTLP 接收会话诊断。最多显示最近 7 天的元数据，保存的文件含专用令牌。"}
      </p>
      {!opencode && (
        <p className="text-label text-fg-muted">
          组织管理的 exporter 由管理员配置。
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
            {opencode && current.state === "unavailable"
              ? "本机事件流暂不可用"
              : opencode && current.state === "waiting"
                ? "正在连接本机服务"
                : labels[current.state]}
            {current.lastReceivedMs !== null &&
              ` · 最近收到 ${date(new Date(current.lastReceivedMs).toISOString())}`}
          </p>
          {(current.state !== "paused" || current.enabled) && (
            <Button
              size="sm"
              variant={current.enabled ? "tertiary" : "secondary"}
              loading={busy}
              onClick={() => void change(current)}
            >
              {current.enabled ? text.disable : text.enable}
            </Button>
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
      {error && (
        <p role="alert" className="text-label">
          {error}
        </p>
      )}
    </section>
  );
}
