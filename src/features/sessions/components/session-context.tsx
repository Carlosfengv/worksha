import { useMemo, useState } from "react";
import { useAgentDirectory } from "@/shared/hooks/use-agent-directory";
import {
  Accordion,
  AccordionContent,
  AccordionItem,
  AccordionTrigger,
} from "@/components/ui/accordion";
import { Alert, AlertDescription } from "@/components/ui/alert";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { ContextMap } from "@/components/ui/context-map";
import {
  formatRecordSize,
  groupContextRecords,
  type GroupedContextRecord,
} from "../context-display";
import { date, number } from "../display";
import type { SessionContext } from "../types";

function recordProvenanceNote(kind: string) {
  if (kind === "read") return "当前是否仍在上下文中未知";
  if (kind === "injected") return "原生注入，当前是否保留未知";
  return "";
}

function CopyTextButton({ text }: { text: string }) {
  const [copied, setCopied] = useState(false);
  return (
    <Button
      size="xs"
      variant="ghost"
      onClick={() => {
        if (!navigator.clipboard) return;
        void navigator.clipboard.writeText(text).then(() => {
          setCopied(true);
          window.setTimeout(() => setCopied(false), 1500);
        });
      }}
    >
      {copied ? "已复制" : "复制内容"}
    </Button>
  );
}

function lineSpan(entry: GroupedContextRecord) {
  const first = entry.primary.sourceLine;
  const last = entry.latest.sourceLine;
  if (entry.occurrences.length > 1 && first && last && first !== last) {
    return `L${first}→L${last}`;
  }
  return first ? `L${first}` : null;
}

function RecordList({
  entries,
  empty,
}: {
  entries: GroupedContextRecord[];
  empty: string;
}) {
  const { agentNames } = useAgentDirectory();
  if (!entries.length) {
    return (
      <div className="rounded-lg border border-dashed border-border bg-surface-base px-4 py-6 text-center text-label text-fg-muted">
        {empty}
      </div>
    );
  }
  return (
    <Accordion className="w-full min-w-0 divide-y divide-border-subtle rounded-lg border border-border-subtle bg-surface-base">
      {entries.map((entry) => {
        const { primary: r, latest, occurrences, view } = entry;
        const count = occurrences.length;
        const sizeLabel = formatRecordSize(r);
        const span = lineSpan(entry);
        const client = r.agentProductId
          ? (agentNames[r.agentProductId] ?? r.agentProductId)
          : "客户端来源未知";
        const secondary = view.subtitle ?? view.snippet;
        return (
          <AccordionItem
            key={entry.key}
            value={entry.key}
            className="border-none px-3"
          >
            <AccordionTrigger aria-label={r.label} className="py-2.5">
              <span
                aria-hidden="true"
                className="flex w-0 min-w-full flex-col gap-1 text-left text-label font-normal"
              >
                <span className="flex min-w-0 items-center gap-2">
                  <Badge size="sm" status={view.status} className="shrink-0">
                    {view.tag}
                  </Badge>
                  <span
                    className="min-w-0 truncate font-medium text-fg-default"
                    title={r.label}
                  >
                    {view.title}
                  </span>
                  {count > 1 && (
                    <Badge
                      size="sm"
                      status="neutral"
                      className="shrink-0 font-mono tabular-nums"
                    >
                      ×{count}
                    </Badge>
                  )}
                  <span className="ml-auto flex shrink-0 items-center gap-2 font-mono text-fg-subtle tabular-nums">
                    {sizeLabel && (
                      <span className="hidden @md:inline">{sizeLabel}</span>
                    )}
                    {r.truncated && (
                      <Badge
                        size="sm"
                        status="warning"
                        variant="plain"
                        className="shrink-0"
                      >
                        已截断
                      </Badge>
                    )}
                    <span className="hidden @sm:inline">
                      {latest.timestamp ? date(latest.timestamp) : "时间未知"}
                      {span ? ` · ${span}` : ""}
                    </span>
                  </span>
                </span>
                {secondary && (
                  <span
                    className="truncate pl-1 font-mono text-fg-muted"
                    title={secondary}
                  >
                    {secondary}
                  </span>
                )}
              </span>
            </AccordionTrigger>
            <AccordionContent className="pb-3.5">
              <div className="space-y-2.5 pt-1">
                <div className="flex flex-wrap items-center justify-between gap-2 rounded-lg border border-border-subtle bg-surface-floating px-3 py-2 text-label">
                  <div className="min-w-0 space-y-0.5">
                    <p className="font-mono text-fg-muted">
                      {date(r.timestamp)} · {client}
                      {r.sourceLine ? ` · L${r.sourceLine}` : ""}
                      {sizeLabel ? ` · ${sizeLabel}` : ""}
                    </p>
                    {count > 1 && (
                      <p className="font-mono text-fg-subtle">
                        相同内容共记录 {count} 次（
                        {occurrences
                          .slice(0, 8)
                          .map((item) =>
                            item.sourceLine ? `L${item.sourceLine}` : "未知行",
                          )
                          .join("、")}
                        {count > 8 ? ` 等` : ""}）· 最近{" "}
                        {date(latest.timestamp)}
                      </p>
                    )}
                    {recordProvenanceNote(r.kind) && (
                      <p className="text-fg-subtle">
                        {recordProvenanceNote(r.kind)}
                      </p>
                    )}
                  </div>
                  {r.text && <CopyTextButton text={r.text} />}
                </div>
                {view.subtitle && (
                  <p className="font-mono text-label break-all text-fg-muted select-text">
                    {view.subtitle}
                  </p>
                )}
                {r.truncated && (
                  <p className="rounded-md border border-border-subtle bg-surface-raised px-3 py-1.5 text-label text-fg-warning">
                    内容已截断，仅展示前部片段
                    {sizeLabel ? `（原文约 ${sizeLabel}）` : ""}
                    ；完整内容仍保存在原生会话记录中。
                  </p>
                )}
                {r.text ? (
                  <pre className="max-h-96 overflow-auto rounded-lg border border-border bg-surface-floating p-3.5 font-mono text-label leading-relaxed break-words whitespace-pre-wrap text-fg-default select-text">
                    {r.text}
                  </pre>
                ) : (
                  <p className="rounded-lg border border-dashed border-border px-3 py-4 text-center text-label text-fg-subtle">
                    原生记录未提供可读正文
                  </p>
                )}
              </div>
            </AccordionContent>
          </AccordionItem>
        );
      })}
    </Accordion>
  );
}

function rawCount(entries: GroupedContextRecord[]) {
  return entries.reduce((sum, entry) => sum + entry.occurrences.length, 0);
}

export function SessionContextPanel({
  context,
  partial,
  compact = false,
  onOpenFull,
}: {
  context?: SessionContext;
  partial: boolean;
  compact?: boolean;
  onOpenFull?: () => void;
}) {
  const { agentNames } = useAgentDirectory();

  const compactionEntries = useMemo(
    () => groupContextRecords(context?.compactions ?? []),
    [context?.compactions],
  );
  const loadedEntries = useMemo(
    () => groupContextRecords(context?.loaded ?? []),
    [context?.loaded],
  );
  const workspaceEntries = useMemo(
    () => loadedEntries.filter((entry) => entry.view.group === "workspace"),
    [loadedEntries],
  );
  const systemEntries = useMemo(
    () => loadedEntries.filter((entry) => entry.view.group === "system"),
    [loadedEntries],
  );
  const systemRawCount = rawCount(systemEntries);
  const workspaceRawCount = rawCount(workspaceEntries);
  const deduplicatedCount =
    (context?.loaded.length ?? 0) - loadedEntries.length;

  const canShowMap =
    !compact &&
    context?.inputTokens != null &&
    context.windowTokens != null &&
    context.windowTokens > 0;

  const clientLabel = context?.sampleAgentProductId
    ? (agentNames[context.sampleAgentProductId] ?? context.sampleAgentProductId)
    : "客户端来源未知";

  const metrics: [string, string, string][] = [
    [
      "最近请求输入",
      context?.inputTokens == null
        ? "未知"
        : `${number(context.inputTokens)} Token`,
      context?.inputTokens == null ? "未知" : "真实采集",
    ],
    [
      "原生窗口上限",
      context?.windowTokens == null
        ? "未知"
        : `${number(context.windowTokens)} Token`,
      context?.windowTokens == null ? "未知" : "真实采集",
    ],
    [
      "最近输入占比",
      context?.usedPercentage == null
        ? "未知"
        : `${context.usedPercentage.toFixed(1)}%`,
      context?.usedPercentage == null ? "未知" : "估算",
    ],
  ];

  if (compact) {
    return (
      <section
        className="@container min-w-0 space-y-3 rounded-xl border border-border bg-surface-base p-3"
        aria-label="会话上下文"
      >
        <div className="flex items-center justify-between gap-2">
          <h3 className="text-label font-medium text-fg-default">上下文窗口</h3>
          {onOpenFull && (
            <Button size="xs" variant="ghost" onClick={onOpenFull}>
              查看详情
            </Button>
          )}
        </div>
        <dl className="grid gap-2 @xs:grid-cols-3">
          {metrics.map(([label, value, quality]) => (
            <div
              key={label}
              className="min-w-0 space-y-1 rounded-lg border border-border-subtle bg-surface-floating p-2"
            >
              <dt className="truncate text-label text-fg-muted">{label}</dt>
              <dd className="truncate font-mono text-body font-medium text-fg-default tabular-nums">
                {value}
              </dd>
              <Badge size="sm" status="neutral" variant="plain">
                {quality}
              </Badge>
            </div>
          ))}
        </dl>
        <p className="text-label text-fg-subtle">
          {context?.source ?? "尚无原生上下文用量样本"}
          {context?.source ? ` · ${clientLabel}` : ""}
        </p>
        <div className="flex flex-wrap items-center justify-between gap-2 border-t border-border-subtle pt-2 text-label text-fg-muted tabular-nums">
          <span>
            压缩 {number(context?.compactionCount)} 次 · 已加载{" "}
            {number(context?.loadedCount)} 项
          </span>
        </div>
      </section>
    );
  }

  return (
    <section className="@container min-w-0 space-y-4" aria-label="会话上下文">
      <div className="space-y-4 rounded-xl border border-border bg-surface-floating p-4">
        <div className="flex flex-wrap items-baseline justify-between gap-2">
          <div className="space-y-0.5">
            <h3 className="text-title font-medium text-fg-default">
              上下文窗口
            </h3>
            <p className="text-label text-fg-muted">
              {context?.source ?? "尚无原生上下文用量样本"}
              {context?.source ? ` · ${clientLabel}` : ""}
              {context?.sampleAt ? ` · ${date(context.sampleAt)}` : ""}
            </p>
          </div>
          {context?.model && (
            <Badge size="sm" status="neutral" className="font-mono">
              {context.model}
            </Badge>
          )}
        </div>

        {canShowMap && context && (
          <ContextMap
            className="min-h-40 rounded-lg border border-border-subtle bg-surface-base p-3"
            locale="zh-CN"
            limit={context.windowTokens!}
            model={context.model ?? undefined}
            blocks={[
              {
                id: "known-input",
                label: "最近输入 · 分类未知",
                kind: "chat",
                tokens: context.inputTokens!,
              },
            ]}
          />
        )}

        <dl className="grid gap-3 @sm:grid-cols-3">
          {metrics.map(([label, value, quality]) => (
            <div
              key={label}
              className="min-w-0 space-y-1.5 rounded-lg border border-border-subtle bg-surface-base p-3"
            >
              <div className="flex items-center justify-between gap-2">
                <dt className="truncate text-label text-fg-muted">{label}</dt>
                <Badge
                  size="sm"
                  status="neutral"
                  variant="plain"
                  className="shrink-0"
                >
                  {quality}
                </Badge>
              </div>
              <dd className="wrap-anywhere font-mono text-title font-medium text-fg-default tabular-nums">
                {value}
              </dd>
            </div>
          ))}
        </dl>

        <p className="text-label text-fg-subtle">
          输入占比按最近一次请求的输入 Token /
          原生窗口上限计算，不代表此刻精确占用；会话累计 Token 不参与此占比。
        </p>

        {(partial || context?.limited) && (
          <Alert>
            <AlertDescription>
              {partial && "当前会话为部分读取快照，缺失内容保留未知。"}
              {partial && context?.limited && " "}
              {context?.limited &&
                "记录较多，下方压缩与加载记录各保留最近 50 条。"}
            </AlertDescription>
          </Alert>
        )}
      </div>

      <div className="space-y-3 rounded-xl border border-border bg-surface-floating p-4">
        <div className="flex flex-wrap items-center justify-between gap-2">
          <div className="flex items-center gap-2">
            <h3 className="text-body font-medium text-fg-default">压缩记录</h3>
            <Badge size="sm" status="neutral" className="tabular-nums">
              {number(context?.compactionCount)}
            </Badge>
          </div>
          <span className="text-label text-fg-subtle">
            点击条目查看原生摘要或边界记录
          </span>
        </div>
        <RecordList
          entries={compactionEntries}
          empty="未发现明确的压缩记录，是否发生过压缩未知。"
        />
      </div>

      <div className="space-y-4 rounded-xl border border-border bg-surface-floating p-4">
        <div className="flex flex-wrap items-start justify-between gap-2">
          <div className="space-y-0.5">
            <div className="flex flex-wrap items-center gap-2">
              <h3 className="text-body font-medium text-fg-default">
                已加载内容与读取记录
              </h3>
              <Badge size="sm" status="neutral" className="tabular-nums">
                {number(context?.loadedCount)}
              </Badge>
              {deduplicatedCount > 0 && (
                <span className="text-label text-fg-subtle">
                  已合并 {deduplicatedCount} 条重复注入
                </span>
              )}
            </div>
            <p className="text-label text-fg-subtle">
              仅展示原生明确记录的注入与读取结果；发现文件或发起调用不代表仍在当前上下文中。
            </p>
          </div>
        </div>

        {loadedEntries.length === 0 ? (
          <RecordList entries={[]} empty="尚无可确认的加载记录。" />
        ) : (
          <div className="space-y-3">
            {workspaceEntries.length > 0 && (
              <div className="space-y-2">
                <div className="flex items-center gap-2 text-label text-fg-muted">
                  <h4 className="font-medium text-fg-default">
                    项目规则与已读取文件
                  </h4>
                  <span className="font-mono tabular-nums">
                    {workspaceEntries.length} 项
                    {workspaceRawCount > workspaceEntries.length
                      ? `（原始 ${workspaceRawCount} 条）`
                      : ""}
                  </span>
                </div>
                <RecordList
                  entries={workspaceEntries}
                  empty="尚无可确认的项目规则或文件读取记录。"
                />
              </div>
            )}

            {systemEntries.length > 0 &&
              (workspaceEntries.length > 0 ? (
                <Accordion
                  type="multiple"
                  className="w-full rounded-lg border border-border-subtle bg-surface-base px-3"
                >
                  <AccordionItem
                    value="system-injections"
                    className="border-none"
                  >
                    <AccordionTrigger className="py-2.5 text-label">
                      <span className="flex flex-wrap items-center gap-2">
                        <span className="font-medium text-fg-default">
                          客户端内置与策略注入
                        </span>
                        <Badge
                          size="sm"
                          status="neutral"
                          className="font-mono tabular-nums"
                        >
                          {systemRawCount} 条
                        </Badge>
                        {systemRawCount > systemEntries.length && (
                          <span className="text-fg-subtle">
                            去重后 {systemEntries.length} 项
                          </span>
                        )}
                      </span>
                    </AccordionTrigger>
                    <AccordionContent className="pb-3">
                      <RecordList
                        entries={systemEntries}
                        empty="尚无客户端内置注入记录。"
                      />
                    </AccordionContent>
                  </AccordionItem>
                </Accordion>
              ) : (
                <div className="space-y-2">
                  <div className="flex flex-wrap items-center gap-2 text-label text-fg-muted">
                    <h4 className="font-medium text-fg-default">
                      客户端内置与策略注入
                    </h4>
                    <span className="font-mono tabular-nums">
                      {systemEntries.length} 项
                      {systemRawCount > systemEntries.length
                        ? `（合并自 ${systemRawCount} 条记录）`
                        : ""}
                    </span>
                  </div>
                  <RecordList
                    entries={systemEntries}
                    empty="尚无客户端内置注入记录。"
                  />
                </div>
              ))}
          </div>
        )}
      </div>
    </section>
  );
}
