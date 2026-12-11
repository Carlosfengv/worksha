import { useEffect, useRef, useSyncExternalStore } from "react";
import { Button } from "@/components/ui/button";
import { useSharedQuery } from "@/shared/hooks/use-shared-read";
import {
  capabilityAccessEpoch,
  subscribeCapabilityAccess,
} from "@/shared/lib/capability-access";
import { createReadResourceFamily } from "@/shared/lib/read-resource";
import { sessionsApi } from "../api";
import { date } from "../display";
import type { NativeTelemetrySample } from "../types";

const readSamples = createReadResourceFamily(
  async (id: string) => {
    const access = capabilityAccessEpoch();
    return { access, response: await sessionsApi.nativeTelemetry(id) };
  },
  { interval: 5000 },
);

const eventNames: Record<NativeTelemetrySample["kind"], string> = {
  http_attempt: "HTTP 尝试",
  api_response: "API 响应",
  api_error: "API 错误",
  websocket_request: "WebSocket 请求",
  websocket_failed: "WebSocket 事件失败",
  stream_completed: "流完成",
  stream_failed: "流失败",
  tool_decision: "工具审批",
  tool_result: "工具结果",
  execution_started: "开始执行",
  execution_succeeded: "执行完成",
  execution_failed: "执行失败",
  execution_interrupted: "执行中断",
  step_started: "模型步骤开始",
  first_token: "模型步骤首 Token",
  tool_started: "工具开始",
};

function streamRate(sample: NativeTelemetrySample) {
  if (
    sample.kind !== "stream_completed" ||
    sample.outputTokens === null ||
    sample.outputTokens <= 0 ||
    sample.durationMs === null ||
    sample.durationMs < 100
  )
    return null;
  if (sample.ttftMs !== null && sample.durationMs - sample.ttftMs >= 100) {
    const rate =
      (sample.outputTokens * 1000) / (sample.durationMs - sample.ttftMs);
    return Number.isFinite(rate) ? `解码 ${rate.toFixed(1)} Token/s` : null;
  }
  const rate = (sample.outputTokens * 1000) / sample.durationMs;
  return Number.isFinite(rate) ? `吞吐 ${rate.toFixed(1)} Token/s` : null;
}

function describe(sample: NativeTelemetrySample, agent: string) {
  return [
    sample.tool,
    sample.statusCode !== null ? `HTTP ${sample.statusCode}` : null,
    sample.attempt !== null ? `尝试 ${sample.attempt}` : null,
    sample.success === false ? "失败或拒绝" : null,
    sample.durationMs !== null ? `耗时 ${sample.durationMs} ms` : null,
    sample.ttftMs !== null ? `首 Token ${sample.ttftMs} ms` : null,
    streamRate(sample),
    sample.inputTokens !== null ? `输入 ${sample.inputTokens} Token` : null,
    sample.outputTokens !== null ? `输出 ${sample.outputTokens} Token` : null,
    sample.clientVersion ? `${agent} ${sample.clientVersion}` : null,
  ]
    .filter((part): part is string => Boolean(part))
    .join(" · ");
}

export function NativeTelemetrySamples({ id }: { id: string }) {
  const opencode = id.startsWith("opencode:");
  const agent = id.startsWith("claude:")
    ? "Claude Code"
    : opencode
      ? "OpenCode"
      : "Codex";
  const access = useSyncExternalStore(
    subscribeCapabilityAccess,
    capabilityAccessEpoch,
  );
  const previous = useRef(access);
  const read = useSharedQuery(readSamples, id);
  const { invalidate } = read;
  useEffect(() => {
    if (previous.current !== access) {
      previous.current = access;
      void invalidate();
    }
  }, [access, invalidate]);

  if (read.error) {
    return (
      <div className="space-y-2">
        <p role="alert" className="text-label">
          {read.error}
        </p>
        <Button size="sm" variant="tertiary" onClick={() => void read.reload()}>
          重新读取
        </Button>
      </div>
    );
  }
  const response = read.data?.access === access ? read.data.response : null;
  if (!response) {
    return (
      <p role="status" className="text-label text-fg-muted">
        正在读取会话遥测
      </p>
    );
  }
  if (!response.enabled || response.samples.length === 0) {
    return (
      <p className="text-label text-fg-muted">
        {response.enabled
          ? opencode && !response.live
            ? "本机事件流暂不可用，正在显示 SQLite 会话历史"
            : "此会话暂无遥测样本"
          : opencode
            ? "OpenCode 本机事件已关闭"
            : `${agent} 原生遥测已关闭`}
      </p>
    );
  }
  return (
    <section aria-label="会话遥测事件" className="space-y-2">
      <p className="text-label text-fg-muted">最近的会话事件</p>
      <ul className="divide-y divide-border">
        {response.samples.map((sample) => (
          <li key={sample.id} className="min-w-0 space-y-1 py-2">
            <p className="text-label font-medium">{eventNames[sample.kind]}</p>
            <p className="break-words text-label text-fg-muted">
              {describe(sample, agent)}
            </p>
            <p className="text-label text-fg-muted">
              {sample.eventMs === null ? "收到 " : ""}
              {date(
                new Date(sample.eventMs ?? sample.receivedMs).toISOString(),
              )}
            </p>
          </li>
        ))}
      </ul>
    </section>
  );
}
