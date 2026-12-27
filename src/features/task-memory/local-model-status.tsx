import { useEffect, useState } from "react";
import { Button } from "@/components/ui/button";
import { usePollingResource } from "@/shared/hooks/use-polling-resource";
import { memoryApi } from "./api";
import type { MemoryModelStatus } from "./types";

function describe(status: MemoryModelStatus) {
  switch (status.phase) {
    case "checking":
      return "正在校验本机检索模型…";
    case "standby":
      return "检索模型已保存在本机，需要时自动加载。";
    case "downloading":
      return `正在下载 ${status.model} · ${(status.bytes / 1e6).toFixed(1)} / ${(status.total / 1e6).toFixed(1)} MB，手动整理仍可用。`;
    case "loading":
      return `正在本机加载 ${status.model} 模型…`;
    case "ready":
      return status.reranking || status.deferred
        ? "本机语义检索已就绪"
        : "本机语义检索已就绪，重排需要 macOS 15 或更高版本";
    case "unsupported":
      return "本机语义模型需要 macOS 13 或更高版本。仍可手动整理和搜索。";
    case "failed":
      return `${status.model} 未就绪。${status.message}${
        status.model === "BGE" ? "E5 语义检索仍可用。" : "仍可手动整理和搜索。"
      }`;
  }
}

export function LocalModelStatus() {
  const { data, error, reload, invalidate, loading } = usePollingResource(
    "memory-models",
    memoryApi.modelStatus,
    true,
    0,
  );
  const [retrying, setRetrying] = useState(false);
  const [retried, setRetried] = useState(false);
  const [retryError, setRetryError] = useState("");
  const status = data?.data;
  useEffect(() => {
    if (!status || error || ["unsupported", "failed"].includes(status.phase))
      return;
    // A later search can start a local load or expose a failure. Polling
    // only reads status and never wakes either model.
    const idle = status.phase === "standby" || status.phase === "ready";
    const timer = window.setTimeout(() => void reload(), idle ? 15000 : 1500);
    return () => window.clearTimeout(timer);
  }, [status, error, reload]);

  async function retry() {
    if (retrying || !data) return;
    setRetrying(true);
    setRetried(true);
    setRetryError("");
    try {
      await memoryApi.retryModels(data.scope);
    } catch (reason) {
      setRetryError(reason instanceof Error ? reason.message : String(reason));
    } finally {
      await invalidate();
      setRetrying(false);
    }
  }

  if (
    !error &&
    !retried &&
    (status?.phase === "standby" ||
      (status?.phase === "ready" && (status.reranking || status.deferred)))
  )
    return null;
  const content = (
    <div className="flex flex-wrap items-center gap-2 text-label text-fg-muted">
      <span role="status">
        {error
          ? "暂时无法读取本机检索模型状态。"
          : status
            ? describe(status)
            : "正在读取本机检索模型状态…"}
      </span>
      {error ? (
        <Button
          variant="ghost"
          disabled={loading}
          onClick={() => void reload()}
        >
          刷新状态
        </Button>
      ) : status?.phase === "failed" ? (
        <>
          <Button
            variant="tertiary"
            disabled={retrying}
            onClick={() => void retry()}
          >
            {retrying ? "正在重试…" : "重试准备模型"}
          </Button>
          {retryError && (
            <span role="alert" className="text-fg-danger">
              {retryError}
            </span>
          )}
        </>
      ) : null}
    </div>
  );
  if (error || status?.phase === "failed" || status?.phase === "unsupported") {
    return (
      <details className="space-y-1 text-label text-fg-muted">
        <summary className="cursor-pointer">
          {error ? "搜索状态未知" : "搜索功能受限"}
        </summary>
        {content}
      </details>
    );
  }
  return content;
}
