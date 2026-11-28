import {
  Accordion,
  AccordionContent,
  AccordionItem,
  AccordionTrigger,
} from "@/components/ui/accordion";
import { Badge } from "@/components/ui/badge";
import { ChatMessage } from "@/components/ui/chat-message";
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
import { ModelFailureDetail, failureLabels } from "./model-failure-detail";

export function TextBlock({ text, label }: { text: string; label?: string }) {
  return (
    <div className="min-w-0 space-y-1">
      {label && (
        <h4 className="text-label font-medium text-fg-muted">{label}</h4>
      )}
      <pre className="max-w-full overflow-x-auto whitespace-pre-wrap break-words rounded-lg border border-border p-3 font-mono text-label">
        {text}
      </pre>
    </div>
  );
}

export function UsageDetail({ usage }: { usage: Usage }) {
  return (
    <dl className="grid grid-cols-2 gap-2 text-label sm:grid-cols-3">
      {[
        ["输入总量", usage.inputTokens],
        ["输出总量", usage.outputTokens],
        ["缓存命中（输入子集）", usage.cachedInputTokens],
        ["缓存写入", usage.cacheWriteInputTokens],
        ["推理（输出子集）", usage.reasoningOutputTokens],
        ["总 Token", usage.totalTokens],
      ].map(([label, value]) => (
        <div key={String(label)}>
          <dt className="text-fg-muted">{label}</dt>
          <dd className="mt-1 font-medium">{number(value as number | null)}</dd>
        </div>
      ))}
    </dl>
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
      <span className="font-medium">{event.name}</span>
      <span className="text-fg-subtle">
        {event.agentProductId
          ? agentNames[event.agentProductId]
          : "客户端来源未知"}
      </span>
      <span className="text-fg-subtle">{date(event.timestamp)}</span>
      {isCall && (
        <Badge size="sm">
          {event.kind in kindNames
            ? kindNames[event.kind as keyof typeof kindNames]
            : "记录"}
        </Badge>
      )}
      {timeline && event.kind !== "diagnostic" && (
        <span className="text-fg-muted">
          {event.durationMs == null ? "耗时未知" : mcpElapsed(event.durationMs)}
        </span>
      )}
      {isCall && (
        <span className="text-fg-muted">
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
        <span className="text-fg-muted">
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
      className="min-w-0 space-y-2 rounded-xl border border-border p-3"
    >
      {summary}
      {event.text && !isContext && (
        <p className="max-w-prose whitespace-pre-wrap break-words text-body leading-relaxed">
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
              {event.failure
                ? `${event.model ?? "模型未知"} · 异常原因与详情`
                : isContext
                  ? "查看会话上下文"
                  : event.kind === "model"
                    ? `${event.model ?? "模型未知"} · ${number(event.usage?.totalTokens)} Token · 调用详情`
                    : "参数与结果详情"}
            </AccordionTrigger>
            <AccordionContent>
              <div className="min-w-0 space-y-3 p-3">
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
