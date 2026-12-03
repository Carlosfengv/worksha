import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import {
  DetailList,
  DetailListItem,
  DetailListLabel,
  DetailListValue,
} from "@/components/ui/detail-list";
import { sessionsApi } from "@/features/sessions/api";
import { number, sessionLink } from "@/features/sessions/display";
import type { ConversationEvent } from "@/features/sessions/types";
import { useBackendReadEpoch } from "@/shared/hooks/use-backend-read-epoch";
import { backendReadEpoch } from "@/shared/lib/backend-recovery";
import { useEffect, useState } from "react";
import type {
  RequestAttempt,
  RequestExchange,
  RequestRecord,
} from "../request-types";

const bodyLabels: Record<RequestExchange["bodyState"], string> = {
  disabled: "未采集此部分正文",
  pending: "正文尚未写入",
  ready: "",
  partial: "响应未完整结束",
  truncated: "达到单份正文容量上限",
  expired: "正文已到期",
  capacity: "正文已按本地留存上限回收",
  unavailable: "此协议或响应格式暂无可读正文",
};

const roleLabels: Record<string, string> = {
  system: "系统提示",
  developer: "开发者提示",
  user: "用户",
  assistant: "模型",
  tool: "工具结果",
  function_call: "工具调用",
  function_call_output: "工具结果",
  tool_use: "工具调用",
  tool_result: "工具结果",
};

function object(value: unknown): Record<string, unknown> | undefined {
  return value != null && typeof value === "object" && !Array.isArray(value)
    ? (value as Record<string, unknown>)
    : undefined;
}

function modelContent(body: unknown): { label: string; content: unknown }[] {
  if (Array.isArray(body)) {
    const text = (body as unknown[])
      .flatMap((entry) => {
        const event = object(entry);
        if (
          event?.type === "response.output_text.delta" &&
          typeof event.delta === "string"
        )
          return [event.delta];
        const delta = object(event?.delta);
        if (delta?.type === "text_delta" && typeof delta.text === "string")
          return [delta.text];
        const choices: unknown[] = Array.isArray(event?.choices)
          ? event.choices
          : [];
        return choices.flatMap((choice) => {
          const content = object(object(choice)?.delta)?.content;
          return typeof content === "string" ? [content] : [];
        });
      })
      .join("");
    return text ? [{ label: "模型输出", content: text }] : [];
  }
  const data = object(body);
  if (!data) return [];
  const contents: { label: string; content: unknown }[] = [];
  if (data.system != null || data.instructions != null) {
    contents.push({
      label: "系统提示",
      content: data.system ?? data.instructions,
    });
  }
  const messages = data.messages ?? data.input ?? data.output;
  if (typeof messages === "string")
    contents.push({ label: "用户", content: messages });
  const choices = Array.isArray(data.choices)
    ? data.choices
        .map((choice: unknown) => object(choice)?.message)
        .filter(Boolean)
    : [];
  for (const entry of Array.isArray(messages) ? messages : choices) {
    const message = object(entry);
    if (!message) {
      contents.push({ label: "消息", content: entry });
      continue;
    }
    const role = message.role ?? message.type;
    const label =
      typeof role === "string" && Object.hasOwn(roleLabels, role)
        ? roleLabels[role]
        : "消息";
    contents.push({
      label,
      content: message.content ?? message.output ?? message,
    });
    if (message.tool_calls != null && message.content != null) {
      contents.push({ label: "工具调用", content: message.tool_calls });
    }
  }
  if (data.content != null)
    contents.push({ label: "模型输出", content: data.content });
  if (typeof data.text === "string" && data.text)
    contents.push({ label: "模型输出", content: data.text });
  if (Array.isArray(data.tools) && data.tools.length > 0) {
    contents.push({
      label: `工具定义 · ${data.tools.length}`,
      content: data.tools,
    });
  }
  if (data.error != null)
    contents.push({ label: "错误响应", content: data.error });
  return contents;
}

function BlockContent({ value }: { value: unknown }) {
  const blocks: unknown[] = Array.isArray(value) ? value : [value];
  return blocks.map((block, index) => {
    const item = object(block);
    const content =
      typeof block === "string"
        ? block
        : typeof item?.text === "string"
          ? item.text
          : null;
    return content !== null ? (
      <p
        key={index}
        className="text-body wrap-anywhere whitespace-pre-wrap select-text"
      >
        {content}
      </p>
    ) : (
      <pre
        key={index}
        className="text-label wrap-anywhere whitespace-pre-wrap font-mono select-text"
      >
        {JSON.stringify(block, null, 2)}
      </pre>
    );
  });
}

export function CapturedPayload({
  label,
  exchange,
  showSource = false,
}: {
  label: string;
  exchange: RequestExchange | null;
  showSource?: boolean;
}) {
  const [json, setJson] = useState(false);
  const expiresAt = exchange?.expiresAt;
  const [expired, setExpired] = useState<string | null>(null);
  useEffect(() => {
    if (!expiresAt) return;
    const timer = window.setTimeout(
      () => setExpired(expiresAt),
      Math.max(0, Date.parse(expiresAt) - Date.now()),
    );
    return () => window.clearTimeout(timer);
  }, [expiresAt]);
  const isExpired =
    !!expiresAt &&
    (expiresAt === expired || Date.parse(expiresAt) <= Date.now());
  const body = isExpired ? null : exchange?.body;
  const state = isExpired ? "expired" : exchange?.bodyState;
  const hasBody = body != null || state === "ready";
  const entries = hasBody && !showSource ? modelContent(body) : [];
  const showJson = showSource || json || !entries.length;
  return (
    <section aria-label={label} className="min-w-0 space-y-2">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <h3 className="text-body font-medium">{label}</h3>
        {showSource && exchange?.status != null && (
          <Badge
            size="sm"
            variant="plain"
            status={exchange.status < 400 ? "success" : "warning"}
          >
            HTTP {exchange.status}
          </Badge>
        )}
        {!showSource && hasBody && entries.length > 0 && (
          <Button
            size="xs"
            variant="tertiary"
            aria-pressed={json}
            onClick={() => setJson(!json)}
          >
            {json ? "查看消息" : "脱敏 JSON"}
          </Button>
        )}
      </div>
      {state !== "ready" && (
        <p
          role={state === "pending" ? "status" : undefined}
          className="text-label text-fg-muted"
        >
          {state ? bodyLabels[state] : "此部分没有可用的网关采集记录"}
        </p>
      )}
      {hasBody &&
        (showJson ? (
          <>
            <p className="text-label text-fg-muted">
              {exchange?.bodyFormat === "sse"
                ? "SSE · 按接收顺序显示脱敏 JSON 事件"
                : exchange?.bodyFormat === "json"
                  ? "原始 JSON · 已脱敏"
                  : "历史脱敏正文预览"}
            </p>
            <pre
              aria-label={label + "内容"}
              className="min-w-0 rounded-lg border border-border bg-surface-base p-3 text-label wrap-anywhere whitespace-pre-wrap font-mono select-text"
            >
              <code>{exchange?.bodyJson ?? JSON.stringify(body, null, 2)}</code>
            </pre>
          </>
        ) : (
          <div className="space-y-2">
            {entries.map(({ label, content }, index) => (
              <article
                key={index}
                className="min-w-0 space-y-2 rounded-lg border border-border bg-surface-base p-3"
              >
                <Badge size="sm" variant="plain">
                  {label}
                </Badge>
                <BlockContent value={content} />
              </article>
            ))}
          </div>
        ))}
    </section>
  );
}

export function ContextSummary({
  exchange,
  request,
  attempt,
}: {
  exchange: RequestExchange | null;
  request: RequestRecord;
  attempt: RequestAttempt | undefined;
}) {
  const context = exchange?.context;
  const caps = attempt?.routing?.service?.capabilities;
  const fields: [string, string][] = [
    [
      "输入 Token",
      number(attempt?.usage.inputTokens ?? request.usage.inputTokens),
    ],
    [
      "上下文窗口",
      caps?.contextWindow ? `${number(caps.contextWindow)} Token` : "未知",
    ],
    [
      "模型输出上限",
      caps?.maxOutputTokens ? `${number(caps.maxOutputTokens)} Token` : "未知",
    ],
  ];
  if (context) {
    fields.unshift([
      "消息 / 工具定义",
      `${number(context.messageCount)} / ${number(context.toolCount)}`,
    ]);
    fields.push(["系统提示", context.hasSystem ? "有" : "未发现独立提示字段"]);
    fields.push(
      ...Object.entries(context.parameters).map(
        ([name, value]): [string, string] => [
          name,
          typeof value === "boolean" ? (value ? "是" : "否") : value.toString(),
        ],
      ),
    );
  }
  return (
    <DetailList>
      {fields.map(([label, value]) => (
        <DetailListItem key={label}>
          <DetailListLabel>{label}</DetailListLabel>
          <DetailListValue className="wrap-anywhere tabular-nums">
            {value}
          </DetailListValue>
        </DetailListItem>
      ))}
    </DetailList>
  );
}

export function NativeRequestContext({
  request,
  attemptId,
  allowed,
  returnTo,
  onFollow,
}: {
  request: RequestRecord;
  attemptId: string | null;
  allowed: boolean;
  returnTo: string;
  onFollow?: () => void;
}) {
  const epoch = useBackendReadEpoch();
  const links =
    request.nativeLinks?.filter(
      (link) => !attemptId || link.attemptId === attemptId,
    ) ?? [];
  const link = links.length === 1 ? links[0] : undefined;
  const sessionId = request.native ? request.sessionId : link?.sessionId;
  const anchor = request.native?.eventId ?? link?.eventId;
  const [result, setResult] = useState<{
    epoch: symbol;
    anchor: string;
    sessionId: string;
    event?: ConversationEvent;
    error?: string;
  }>();
  useEffect(() => {
    if (!allowed || !sessionId || !anchor) return;
    let active = true;
    void sessionsApi.conversation(sessionId, undefined, anchor).then(
      (payload) => {
        if (active && backendReadEpoch() === epoch)
          setResult({
            epoch,
            anchor,
            sessionId,
            event: payload.items.find((event) => event.id === anchor),
          });
      },
      () => {
        if (active && backendReadEpoch() === epoch)
          setResult({
            epoch,
            anchor,
            sessionId,
            error: "暂时无法读取关联会话",
          });
      },
    );
    return () => {
      active = false;
    };
  }, [allowed, anchor, epoch, sessionId]);
  if (!sessionId || !anchor) return null;
  const current =
    allowed &&
    result?.epoch === epoch &&
    result.anchor === anchor &&
    result.sessionId === sessionId
      ? result
      : undefined;
  const event = current?.event;
  const sections = [
    ["输入", event?.input],
    ["输出", event?.output ?? event?.text],
  ];
  return (
    <section
      aria-label="原生会话记录"
      className="space-y-2 border-t border-border-subtle pt-3"
    >
      <h3 className="text-body font-medium">原生会话记录</h3>
      {allowed ? (
        <Button size="xs" variant="link" asChild>
          <a
            data-workspace-resource
            href={`#${sessionLink(sessionId, { anchor, view: "timeline", returnTo })}`}
            onClick={onFollow}
          >
            定位会话轮次
          </a>
        </Button>
      ) : (
        <p className="text-label text-fg-muted">无权读取关联会话正文</p>
      )}
      {allowed &&
        (!current ? (
          <p role="status" className="text-label text-fg-muted">
            正在读取关联会话…
          </p>
        ) : null)}
      {current?.error && (
        <p role="alert" className="text-label text-fg-muted">
          {current.error}
        </p>
      )}
      {current &&
        !current.error &&
        !sections.some(([, content]) => content) && (
          <p className="text-label text-fg-muted">该会话事件没有可读正文</p>
        )}
      {sections.map(
        ([label, content]) =>
          content && (
            <article
              key={label}
              className="min-w-0 space-y-2 rounded-lg border border-border bg-surface-base p-3"
            >
              <Badge size="sm" variant="plain">
                {label}
              </Badge>
              <p className="text-body wrap-anywhere whitespace-pre-wrap select-text">
                {content}
              </p>
            </article>
          ),
      )}
    </section>
  );
}
