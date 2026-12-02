import {
  Accordion,
  AccordionContent,
  AccordionItem,
  AccordionTrigger,
} from "@/components/ui/accordion";
import { Badge } from "@/components/ui/badge";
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
  kindNames,
  number,
  status,
} from "@/features/sessions/display";
import type {
  ConversationEvent,
  NativeSession,
} from "@/features/sessions/types";
import { useAgentDirectory } from "@/shared/hooks/use-agent-directory";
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
  return (
    <DetailList>
      {[
        ["输入总量", usage.inputTokens],
        ["输出总量", usage.outputTokens],
        ["缓存命中（输入子集）", usage.cachedInputTokens],
        ["缓存写入", usage.cacheWriteInputTokens],
        ["推理（输出子集）", usage.reasoningOutputTokens],
        ["总 Token", usage.totalTokens],
      ].map(([label, value]) => (
        <DetailListItem key={String(label)}>
          <DetailListLabel>{label}</DetailListLabel>
          <DetailListValue className="font-mono tabular-nums">
            {number(value as number | null)}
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
  timeline,
  agentId,
  expanded,
  onExpand,
}: {
  event: ConversationEvent;
  timeline: boolean;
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
  const hasWarn = Boolean(event.failure || event.status === "error");
  const callModel =
    event.failure || event.kind === "model"
      ? (event.model ?? "模型未知")
      : null;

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
        </ThinkingStepsContent>
      </ThinkingSteps>
    );
  }

  const summary = (
    <div className="flex flex-wrap items-center gap-x-2 gap-y-1 text-label">
      {isCall && (
        <Badge
          size="sm"
          status={
            hasWarn ? "warning" : event.kind === "model" ? "info" : "neutral"
          }
        >
          {event.kind in kindNames
            ? kindNames[event.kind as keyof typeof kindNames]
            : "记录"}
        </Badge>
      )}
      {event.kind === "message" && event.role === "assistant" && (
        <EntityMark kind="agent" name={agentLabel ?? agentId} size={14} />
      )}
      {isCall && (
        <EntityMark
          kind={
            event.kind === "mcp"
              ? "mcp"
              : event.kind === "model"
                ? "model"
                : event.kind === "skill"
                  ? "skill"
                  : "tool"
          }
          name={event.model ?? event.server ?? event.name}
          size={14}
        />
      )}
      <span
        className="max-w-full truncate font-medium text-fg-default"
        title={event.name}
      >
        {event.name}
      </span>
      {event.kind === "message" &&
        event.role === "assistant" &&
        event.model && (
          <span
            className="inline-flex min-w-0 max-w-full items-center gap-1 font-mono text-fg-muted"
            title={event.model}
          >
            <EntityMark kind="model" name={event.model} size={12} />
            <span className="truncate">{event.model}</span>
          </span>
        )}
      <span className="text-fg-subtle">{agentLabel ?? "客户端来源未知"}</span>
      <span className="font-mono text-fg-subtle">{date(event.timestamp)}</span>
      {timeline && event.kind !== "diagnostic" && (
        <span className="font-mono text-fg-muted tabular-nums">
          {event.durationMs == null ? "耗时未知" : mcpElapsed(event.durationMs)}
        </span>
      )}
      {isCall && (
        <span className={hasWarn ? "text-fg-warning" : "text-fg-muted"}>
          {event.status === "error" &&
          (event.kind === "mcp" || event.toolSource?.status === "unknown")
            ? "原生错误（细分未知）"
            : status(event.status)}
        </span>
      )}
      {event.toolSource?.status === "configuration" && (
        <span className="text-fg-muted">{event.server} · 当前配置关联</span>
      )}
      {event.toolSource?.status === "unknown" && (
        <span className="text-fg-muted">来源未知</span>
      )}
      {event.failure && (
        <span className="text-fg-warning">
          {failureLabels[event.failure.category] ?? failureLabels.unknown}
        </span>
      )}
    </div>
  );

  if (event.kind === "message" && event.role && event.text) {
    return (
      <ChatMessage
        id={event.id}
        role="article"
        aria-label={event.name}
        from={event.role}
        header={summary}
        className={event.role === "user" ? "ml-auto" : undefined}
        initial={false}
      >
        {event.text}
      </ChatMessage>
    );
  }

  return (
    <article
      id={event.id}
      aria-label={event.name}
      className={`@container min-w-0 space-y-2 rounded-xl border bg-card p-3 shadow-xs ${
        hasWarn ? "border-warning-border" : "border-border"
      }`}
    >
      {summary}
      {event.text && !isContext && (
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
              {callModel ? (
                <span
                  className="flex w-[calc(100cqw-3.5rem)] min-w-0 items-center gap-1.5 whitespace-nowrap"
                  title={callModel}
                >
                  <span className="min-w-0 truncate">{callModel}</span>
                  <span className="shrink-0">
                    {event.failure
                      ? "· 异常原因与详情"
                      : `· ${number(event.usage?.totalTokens)} Token · 调用详情`}
                  </span>
                </span>
              ) : isContext ? (
                "查看会话上下文"
              ) : (
                "参数与结果详情"
              )}
            </AccordionTrigger>
            <AccordionContent>
              <div className="min-w-0 space-y-3 p-2.5">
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
              </div>
            </AccordionContent>
          </AccordionItem>
        </Accordion>
      )}
      {!isCall && !event.text && (
        <p className="text-label text-fg-muted">{status(event.status)}</p>
      )}
      {event.truncated && (
        <p className="text-label text-fg-muted">
          此条内容超过 64 Ki 字符，当前展示已截断；完整内容仍在原生会话文件中。
        </p>
      )}
    </article>
  );
}
