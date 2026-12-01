import { useState } from "react";
import { Button } from "@/components/ui/button";
import { useSharedRead } from "@/shared/hooks/use-shared-read";
import { createReadResource } from "@/shared/lib/read-resource";
import { date } from "@/features/sessions/display";
import { agentsApi, type TelemetryStatus } from "../api";

const telemetry = createReadResource(agentsApi.nativeTelemetry, {
  interval: 5000,
});

const labels: Record<TelemetryStatus["state"], string> = {
  disabled: "已关闭",
  waiting: "等待有效样本",
  receiving: "近期收到样本",
  idle: "近期无新样本",
  unavailable: "接收端暂不可用",
  paused: "请求插件已停用",
};

export function NativeTelemetry() {
  const status = useSharedRead(telemetry);
  const [busy, setBusy] = useState(false);
  const [feedback, setFeedback] = useState("");
  const [error, setError] = useState("");
  const current = status.data;

  const change = async (grant: TelemetryStatus) => {
    setBusy(true);
    setFeedback("");
    setError("");
    try {
      if (grant.enabled) {
        await agentsApi.revokeNativeTelemetry(grant.revision);
        setFeedback(
          "已停止接收。请从 Codex 配置移除此 exporter，再重启客户端。",
        );
      } else {
        const result = await agentsApi.enableNativeTelemetry(grant.revision);
        if (!("cancelled" in result)) {
          setFeedback(
            "配置片段已保存。合并到 Codex 的用户级 config.toml 后重启客户端。",
          );
        }
      }
    } catch (reason) {
      setError(reason instanceof Error ? reason.message : String(reason));
    } finally {
      await status.invalidate();
      setBusy(false);
    }
  };

  return (
    <section aria-label="Codex 原生遥测" className="space-y-2">
      <h3 className="text-title font-medium">Codex 原生遥测</h3>
      <p className="text-label text-fg-muted">
        通过本机 OTLP 接收会话诊断。最多显示最近 7
        天的元数据，配置片段含专用令牌。
      </p>
      <p className="text-label text-fg-muted">
        组织管理的 exporter 由管理员配置。
      </p>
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
            {labels[current.state]}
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
              {current.enabled ? "停止接收并撤权" : "开启并保存配置"}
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
