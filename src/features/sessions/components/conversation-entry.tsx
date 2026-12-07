import {
  Accordion,
  AccordionContent,
  AccordionItem,
  AccordionTrigger,
} from "@/components/ui/accordion";
import { ChatMessage } from "@/components/ui/chat-message";
import {
  DetailList,
  DetailListItem,
  DetailListLabel,
  DetailListValue,
} from "@/components/ui/detail-list";
import {
  ThinkingSteps,
  ThinkingStepsContent,
  ThinkingStepsHeader,
} from "@/components/ui/thinking-steps";
import {
  mcpElapsed,
  SessionMcpLatency,
} from "@/features/mcp/components/mcp-call-detail";
import {
  clientAttributionLabel,
  date,
  number,
  status,
} from "@/features/sessions/display";
import type {
  ConversationEvent,
  NativeSession,
} from "@/features/sessions/types";
import { useAgentDirectory } from "@/shared/hooks/use-agent-directory";
import { compactNumber } from "@/shared/lib/format";
import { formatCacheRatio, usageCacheRatio } from "@/shared/lib/usage-metrics";
import type { Usage } from "@/shared/types/usage";
import { EntityMark } from "@/shared/ui/entity-mark";
import { ModelFailureDetail, failureLabels } from "./model-failure-detail";

export function TextBlock({ text, label }: { text: string; label?: string }) {
  return (
    <div className="min-w-0 space-y-1">
      {label && (
        <h4 className="text-label font-medium text-fg-muted">{label}</h4>
      )}
      <pre className="max-w-full overflow-x-auto rounded-lg border border-border bg-surface-base p-2.5 font-mono text-label wrap-anywhere whitespace-pre-wrap text-fg-muted">
        {text}
      </pre>
    </div>
  );
}

export function UsageDetail({ usage }: { usage: Usage }) {
  const ratio = usageCacheRatio(usage);
  return (
    <DetailList>
      {[
        ["输入总量", number(usage.inputTokens)],
        ["输出总量", number(usage.outputTokens)],
        ["缓存命中率", formatCacheRatio(ratio)],
        ["缓存命中（输入子集）", number(usage.cachedInputTokens)],
        ["缓存写入（输入子集）", number(usage.cacheWriteInputTokens)],
        ["推理（输出子集）", number(usage.reasoningOutputTokens)],
        ["总 Token", number(usage.totalTokens)],
      ].map(([label, value]) => (
        <DetailListItem key={String(label)}>
          <DetailListLabel>{label}</DetailListLabel>
          <DetailListValue className="font-mono tabular-nums">
            {value}
          </DetailListValue>
        </DetailListItem>
      ))}
    </DetailList>
  );
}

export function isConversationCall(event: ConversationEvent) {
  return ["model", "tool", "mcp", "skill", "diagnostic"].includes(event.kind);
}

export function ConversationEntry({
  event,
  mode,
  agentId,
  expanded,
  onExpand,
}: {
  event: ConversationEvent;
  mode: "conversation" | "messages" | "timeline";
  agentId: NativeSession["agentId"];
  expanded: boolean;
  onExpand: (open: boolean) => void;
}) {
  const { agentNames } = useAgentDirectory();
  const isCall = isConversationCall(event);
  const isContext = event.kind === "event" && Boolean(event.text);
  const agentLabel = event.agentProductId
    ? agentNames[event.agentProductId]
    : undefined;
  const client = agentLabel ?? "客户端来源未知";
  const recordedAt = date(event.timestamp);
  const hasWarn = Boolean(event.failure || event.status === "error");
  const callModel =
    event.failure || event.kind === "model"
      ? (event.model ?? "模型未知")
      : null;
  const hitRatio = event.kind === "model" ? usageCacheRatio(event.usage) : null;
  const cacheSummary =
    hitRatio != null
      ? `缓存 ${formatCacheRatio(hitRatio)}`
      : event.usage?.cacheWriteInputTokens != null &&
          event.usage.cacheWriteInputTokens > 0
        ? `缓写 ${compactNumber(event.usage.cacheWriteInputTokens)}`
        : null;
  const callStatus =
    event.status === "error" &&
    (event.kind === "mcp" || event.toolSource?.status === "unknown")
      ? "原生错误（细分未知）"
      : status(event.status);
  const truncation = event.truncated ? (
    <span className="block text-label text-fg-muted">
      此条内容超过 64 Ki 字符，当前展示已截断；完整内容仍在原生会话文件中。
    </span>
  ) : null;

  if (isContext && event.name === "公开推理记录" && event.text) {
    return (
      <ThinkingSteps
        id={event.id}
        open={expanded}
        onOpenChange={onExpand}
        className="w-full min-w-0"
      >
        <ThinkingStepsHeader>公开推理记录</ThinkingStepsHeader>
        <ThinkingStepsContent>
          <TextBlock text={event.text} />
          {truncation}
        </ThinkingStepsContent>
      </ThinkingSteps>
    );
  }

  const identity = (
    <div
      className={`flex min-w-0 flex-wrap items-center gap-x-2 gap-y-1 text-label ${event.role === "user" ? "justify-end" : ""}`}
    >
      {event.role === "assistant" && (
        <EntityMark kind="agent" name={agentLabel ?? agentId} size={14} />
      )}
      <span
        className="max-w-full truncate font-medium text-fg-default"
        title={event.name}
      >
        {event.name}
      </span>
      {event.role === "assistant" && event.model && (
        <span
          className="inline-flex min-w-0 max-w-full items-center gap-1 font-mono text-fg-muted"
          title={event.model}
        >
          <EntityMark kind="model" name={event.model} size={12} />
          <span className="truncate">{event.model}</span>
        </span>
      )}
      <span className="text-fg-subtle">{client}</span>
      <span className="font-mono text-fg-subtle">{recordedAt}</span>
    </div>
  );

  // Some native sources store the assistant reply and model usage in one record.
  const showMessage =
    event.kind === "message" ||
    (event.kind === "model" &&
      event.role === "assistant" &&
      mode !== "timeline");
  const messageOnly = !isCall || mode === "messages";
  const message =
    showMessage && event.role && event.text ? (
      <ChatMessage
        id={messageOnly ? event.id : undefined}
        role="article"
        aria-label={event.name}
        tabIndex={-1}
        from={event.role}
        header={identity}
        className="my-3"
        meta={truncation}
        actionsVisibility="always"
        initial={false}
      >
        {event.text}
      </ChatMessage>
    ) : null;
  if (message && messageOnly) return message;

  return (
    <article
      id={event.id}
      aria-label={event.name}
      className={
        isCall
          ? "@container min-w-0 border-b border-border"
          : "my-2 min-w-0 space-y-2 rounded-xl border border-border bg-card p-3 shadow-xs"
      }
    >
      {message ?? (!isCall && identity)}
      {!isCall && event.text && !isContext && (
        <p className="max-w-prose text-body leading-relaxed break-words whitespace-pre-wrap">
          {event.text}
        </p>
      )}
      {(isCall || isContext) && (
        <Accordion
          value={expanded ? event.id : ""}
          onValueChange={(value: string) => onExpand(Boolean(value))}
          className="w-full"
        >
          <AccordionItem value={event.id}>
            <AccordionTrigger>
              {isCall ? (
                <span className="flex w-0 min-w-full items-center gap-2 text-label font-normal whitespace-nowrap">
                  <span className="shrink-0">
                    <EntityMark
                      kind={
                        event.kind === "model" ||
                        event.kind === "mcp" ||
                        event.kind === "skill"
                          ? event.kind
                          : "tool"
                      }
                      name={event.model ?? event.server ?? event.name}
                      size={14}
                    />
                  </span>
                  <span
                    className="min-w-0 truncate font-medium text-fg-default"
                    title={event.name}
                  >
                    {event.name}
                  </span>
                  {callModel && (
                    <span
                      className="hidden min-w-0 truncate font-mono text-fg-muted @sm:block"
                      title={callModel}
                    >
                      {callModel}
                    </span>
                  )}
                  {event.kind === "model" && !hasWarn && (
                    <span
                      className="shrink-0 text-fg-muted tabular-nums"
                      title={
                        event.usage
                          ? `总计 ${number(event.usage.totalTokens)} · 缓读 ${number(event.usage.cachedInputTokens)} · 缓写 ${number(event.usage.cacheWriteInputTokens)}`
                          : undefined
                      }
                    >
                      {number(event.usage?.totalTokens)} Token
                      {cacheSummary && (
                        <span className="hidden @md:inline">
                          {" "}
                          · {cacheSummary}
                        </span>
                      )}
                    </span>
                  )}
                  <span
                    className={`shrink-0 ${hasWarn ? "text-fg-warning" : "text-fg-muted"}`}
                  >
                    {event.failure
                      ? (failureLabels[event.failure.category] ??
                        failureLabels.unknown)
                      : callStatus}
                  </span>
                  <span className="ml-auto hidden shrink-0 font-mono text-fg-subtle @sm:inline">
                    {recordedAt}
                  </span>
                  {mode === "timeline" && event.kind !== "diagnostic" && (
                    <span className="hidden shrink-0 font-mono text-fg-muted tabular-nums @xs:inline">
                      {event.durationMs == null
                        ? "耗时未知"
                        : mcpElapsed(event.durationMs)}
                    </span>
                  )}
                </span>
              ) : (
                "查看会话上下文"
              )}
            </AccordionTrigger>
            <AccordionContent>
              <div className="min-w-0 space-y-3">
                {isCall && !message && event.text && (
                  <p className="text-body wrap-anywhere whitespace-pre-wrap">
                    {event.text}
                  </p>
                )}
                <p className="break-all text-label text-fg-muted">
                  {event.failure?.source === "opencode_log"
                    ? `日志聚合 ID：${event.nativeId} · 原生消息 ID 未关联`
                    : `原生 ID：${event.callId ?? event.nativeId} · 来源序号 ${event.sourceLine}`}
                </p>
                <p className="break-all text-label text-fg-subtle">
                  轮次：{event.turnId}
                </p>
                {isCall && (
                  <p className="text-label text-fg-muted">
                    {client} · {recordedAt} · {callStatus}
                    {callModel && <> · {callModel}</>}
                    <br />
                    客户端归属：
                    {clientAttributionLabel(event.agentAttribution, agentId)}
                  </p>
                )}
                {event.failure && <ModelFailureDetail event={event} />}
                {(event.server || event.toolSource?.status === "unknown") && (
                  <p className="text-label">
                    MCP 服务：{event.server ?? "未知"}
                  </p>
                )}
                {event.toolSource && (
                  <div className="space-y-2 text-label">
                    <p>
                      {event.toolSource.toolNameQuality === "normalized"
                        ? "工具名称（规范化记录）"
                        : "工具名称"}
                      ：{event.toolSource.toolName ?? "未知"}
                    </p>
                    <p className="text-fg-muted">
                      来源：
                      {event.toolSource.status === "native"
                        ? "原生 MCP 标记"
                        : event.toolSource.status === "configuration"
                          ? "当前配置关联"
                          : event.toolSource.status === "builtin"
                            ? "OpenCode 原生工具 / Skill"
                            : "未知"}{" "}
                      · {event.toolSource.reason}
                    </p>
                    {event.toolSource.transport && (
                      <p className="text-fg-muted">
                        当前配置类型：
                        {event.toolSource.transport === "stdio"
                          ? "本地 stdio"
                          : "远程（具体传输未知）"}
                        {event.toolSource.configuredEnabled === false
                          ? " · 当前已禁用"
                          : event.toolSource.configuredEnabled === true
                            ? " · 当前配置为启用"
                            : " · 启用字段未提供"}
                      </p>
                    )}
                    {event.toolSource.sources.map((source) => (
                      <p key={source.path} className="break-all text-fg-muted">
                        {source.scope === "local" ? "本机配置" : "项目配置"}：
                        {source.path}
                        {" · 文件更新："}
                        {date(source.modifiedAt)}
                      </p>
                    ))}
                  </div>
                )}
                {isCall &&
                  event.kind !== "model" &&
                  event.kind !== "diagnostic" && (
                    <p className="text-label">
                      本次调用延迟（原生耗时）：
                      {event.durationMs != null
                        ? `${(event.durationMs / 1000).toFixed(3)} 秒`
                        : "未知（原生记录未提供完整起止时间）"}
                    </p>
                  )}
                {expanded &&
                  (event.kind === "mcp" ||
                    event.toolSource?.status === "unknown") && (
                    <SessionMcpLatency
                      key={event.id}
                      event={event}
                      agentId={agentId}
                    />
                  )}
                {(event.kind === "model" || event.kind === "diagnostic") && (
                  <>
                    <p className="text-label text-fg-muted">
                      {event.provider
                        ? `Provider：${event.provider}`
                        : "Provider 未提供"}{" "}
                      · TTFT / 生成速度 / 费用未知
                    </p>
                    {event.usage && <UsageDetail usage={event.usage} />}
                    {event.rawUsage && (
                      <TextBlock label="原生 usage" text={event.rawUsage} />
                    )}
                  </>
                )}
                {isContext && (
                  <TextBlock label="原生上下文" text={event.text ?? ""} />
                )}
                {isCall &&
                  event.kind !== "model" &&
                  event.kind !== "diagnostic" && (
                    <>
                      <TextBlock
                        label="Input · 参数 / 指令"
                        text={event.input ?? "来源未提供可读参数。"}
                      />
                      <TextBlock
                        label="Output · 结果 / 原始错误"
                        text={
                          event.output ??
                          (event.status === "returned" ||
                          event.status === "error"
                            ? "来源已返回，未提供可读的结果内容。"
                            : "尚未在原生文件中记录结果，不能据此认定调用仍在执行。")
                        }
                      />
                    </>
                  )}
                {isCall && !message && truncation}
              </div>
            </AccordionContent>
          </AccordionItem>
        </Accordion>
      )}
      {!isCall && !event.text && (
        <p className="text-label text-fg-muted">{status(event.status)}</p>
      )}
      {!isCall && truncation}
    </article>
  );
}
