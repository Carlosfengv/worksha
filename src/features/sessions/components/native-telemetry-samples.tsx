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
  websocket_request: "WebSocket 请求",
  websocket_failed: "WebSocket 事件失败",
  stream_completed: "流完成",
  stream_failed: "流失败",
  tool_decision: "工具审批",
  tool_result: "工具结果",
};

function describe(sample: NativeTelemetrySample) {
  return [
    sample.tool,
    sample.statusCode !== null ? `HTTP ${sample.statusCode}` : null,
    sample.attempt !== null ? `尝试 ${sample.attempt}` : null,
    sample.success === false ? "失败或拒绝" : null,
    sample.durationMs !== null ? `耗时 ${sample.durationMs} ms` : null,
    sample.ttftMs !== null ? `首 Token ${sample.ttftMs} ms` : null,
    sample.inputTokens !== null ? `输入 ${sample.inputTokens} Token` : null,
    sample.outputTokens !== null ? `输出 ${sample.outputTokens} Token` : null,
    sample.clientVersion ? `Codex ${sample.clientVersion}` : null,
  ]
    .filter((part): part is string => Boolean(part))
    .join(" · ");
}

export function NativeTelemetrySamples({ id }: { id: string }) {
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
        {response.enabled ? "此会话暂无遥测样本" : "Codex 原生遥测已关闭"}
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
              {describe(sample)}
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
