import { useCallback, useState } from "react";
import { Button } from "@/components/ui/button";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
} from "@/components/ui/select";
import { useIcon } from "@/lib/icon-context";
import { usePollingResource } from "@/shared/hooks/use-polling-resource";
import { useAgentDirectory } from "@/shared/hooks/use-agent-directory";
import { formatDateTime as date } from "@/shared/lib/date-time";
import { backendReadEpoch } from "@/shared/lib/backend-recovery";
import { capabilityAccessEpoch } from "@/shared/lib/capability-access";
import { memoryApi } from "./api";
import { copyVerified } from "./clipboard";
import { UseControl } from "./memory-use";
import {
  categoryLabels,
  historyLabels,
  labels,
  reviewLabel,
  type Detail,
  type Ref,
} from "./types";

export function Reader({
  scope,
  taskRef,
  busy,
  run,
  message,
  edit,
  saved,
  forgotten,
}: {
  scope: string;
  taskRef: Ref;
  busy: boolean;
  run: (action: () => Promise<void>) => void;
  message: (note: string) => void;
  edit: (detail: Detail) => void;
  saved: (ref: Ref, note?: string) => void;
  forgotten: () => void;
}) {
  const [confirm, setConfirm] = useState(false);
  const [client, setClient] = useState("OpenCode");
  const Copy = useIcon("copy");
  const { sourceName } = useAgentDirectory();
  const load = useCallback(
    () => memoryApi.read(scope, taskRef),
    [scope, taskRef],
  );
  const view = usePollingResource(taskRef.id, load, true, 0);
  if (view.error) return <p role="alert">{view.error}</p>;
  if (!view.data) return <p role="status">正在读取原会话…</p>;
  const detail = view.data.data;
  const {
    task,
    sources,
    handoff,
    share,
    previous,
    preference,
    expiredKeys = [],
  } = detail;
  const allExpired =
    expiredKeys.length > 0 && expiredKeys.length === task.entries.length;
  const applied = task.review === "applied";
  const progress =
    detail.category === "progress" ||
    (task.entries.some((e) => e.kind === "followUp") &&
      !task.entries.some(
        (e) => e.kind === "decision" || e.kind === "constraint",
      ));
  const withdrawn = task.review === "withdrawn";
  const history = detail.historyReason && historyLabels[detail.historyReason];
  const retired = history || "已撤销";
  const onlyDates = Object.values(detail.inactiveReasons ?? {}).every(
    (r) => r === "expired",
  );
  const withdraw = () =>
    run(async () => {
      const next = await memoryApi.withdraw(scope, task);
      saved(
        next,
        previous
          ? "已保留原决定，新建议已撤销。"
          : "已撤销，旧分享已失效。可以重新记住这条内容。",
      );
    });
  const copy = () =>
    run(async () => {
      const before = backendReadEpoch(),
        access = capabilityAccessEpoch();
      // WebKit requires starting a write during the click. Resolve the payload only
      // after verifying the current source authorization and revision again.
      const text = memoryApi.read(scope, taskRef).then(({ data }) => {
        if (
          !data.handoff ||
          before !== backendReadEpoch() ||
          access !== capabilityAccessEpoch()
        )
          throw new Error("授权或会话已变化，请重新核对。");
        return data.handoff;
      });
      await copyVerified(text);
      message("已复制交接摘要。");
    });
  const decisionActions = (
    <>
      {" "}
      {!withdrawn && (applied || previous || !task.automatic) && (
        <Button disabled={busy} variant="secondary" onClick={withdraw}>
          {previous ? "保留原决定" : "撤销记忆"}
        </Button>
      )}
      {!!previous?.retain?.length && (
        <Button
          disabled={busy || !handoff}
          onClick={() =>
            run(async () => {
              const ref = await memoryApi.merge(scope, task, previous);
              saved(ref, "已更新变更字段，保留了其他约定和原文出处。");
            })
          }
        >
          只更新变更字段
        </Button>
      )}
      {detail.historyReason !== "taskOnly" &&
        !progress &&
        ((task.automatic && !applied) || withdrawn) && (
          <Button
            variant={previous?.retain?.length ? "secondary" : undefined}
            disabled={busy || !handoff}
            onClick={() =>
              run(async () => {
                const ref = await memoryApi.save(scope, {
                  id: task.id,
                  revision: task.revision,
                  title: task.title,
                  replaces: previous
                    ? { id: previous.id, revision: previous.revision }
                    : undefined,
                  sessionIds: sources.map((s) => s.id),
                  entries: task.entries.map(({ key, kind, text }) => ({
                    key,
                    kind,
                    text,
                  })),
                });
                saved(
                  ref,
                  previous
                    ? "已改用新决定。原记录已撤销，可以在列表中找回。"
                    : undefined,
                );
              })
            }
          >
            {previous?.retain?.length
              ? "整条替换"
              : previous
                ? "替换原决定"
                : withdrawn
                  ? "重新记住"
                  : "确认并记住"}
          </Button>
        )}
    </>
  );
  return (
    <div className="space-y-5">
      <div className="flex flex-wrap items-center justify-between gap-3">
        <div className="min-w-0 space-y-1">
          <h2 className="break-words text-title font-medium">{task.title}</h2>
          <p className="text-label text-fg-muted">
            {detail.category && categoryLabels[detail.category] + " · "}
            {sources[0]?.project} · {sources.length} 个会话 · 修订{" "}
            {task.revision}
          </p>
        </div>
        <div className="flex flex-wrap gap-2">
          <Button
            disabled={busy}
            variant="secondary"
            onClick={() => edit(detail)}
          >
            更正与补充
          </Button>
          {!previous && decisionActions}
          <Button
            variant="secondary"
            leadingIcon={Copy}
            disabled={busy || !handoff}
            onClick={copy}
          >
            复制交接摘要
          </Button>
        </div>
      </div>
      {!withdrawn && !allExpired && detail.autoUse && (
        <UseControl
          row={{ ...task, autoUse: detail.autoUse }}
          busy={busy}
          toggle={(row) =>
            run(async () => {
              try {
                const updated = await memoryApi.toggleAutomaticUse(scope, row);
                message(
                  updated.paused
                    ? "本项目已停用这项记忆的自动带入。"
                    : "已恢复按项目授权和相关性匹配。",
                );
              } finally {
                await view.invalidate();
              }
            })
          }
        />
      )}
      {!!detail.feedback?.length && (
        <section aria-label="已保存的反馈" className="space-y-2">
          <h3 className="text-body font-medium">已保存的反馈</h3>
          <p className="text-label text-fg-muted">
            仅对评价时的服务版本生效。更正或忘记这条记忆时，反馈也会清除。
          </p>
          {detail.feedback.map((item) => (
            <div
              key={item.token}
              className="flex flex-wrap items-center justify-between gap-2"
            >
              <div className="min-w-0 break-words text-body">
                {item.service ?? "原服务版本不可用"} ·{" "}
                {item.rating === "helpful" ? "有帮助" : "此服务版本已停用"}
                <p className="text-label text-fg-muted">{date(item.at)}</p>
              </div>
              <Button
                variant="secondary"
                size="sm"
                disabled={busy}
                onClick={() =>
                  run(async () => {
                    try {
                      await memoryApi.clearFeedback(scope, task, item.token);
                      message("已清除反馈，记忆内容未变。");
                    } finally {
                      await view.invalidate();
                    }
                  })
                }
              >
                {item.rating === "irrelevant" ? "解除服务停用" : "清除反馈"}
              </Button>
            </div>
          ))}
        </section>
      )}
      {preference && (
        <p className="text-body text-fg-muted">
          本项目中，你已把 {preference.count} 项任务的格式更正为{" "}
          {preference.format}。
          {preference.matches
            ? "这条决定与以往更正一致。"
            : "这条决定的格式不同。"}
          仅在本机提示，不会自动修改。
        </p>
      )}
      {!!expiredKeys.length && (
        <p role="status" className="text-body text-fg-muted">
          {!onlyDates
            ? allExpired && history
              ? `${history}，已暂停使用。`
              : `有 ${expiredKeys.length} 条内容不再用于交接和自动带入。`
            : allExpired
              ? "全部内容已过期，已暂停使用。"
              : `有 ${expiredKeys.length} 条内容已过期，交接和自动使用时会跳过。`}
          可以查看原文，或更正后继续使用。
        </p>
      )}
      {previous ? (
        <section className="space-y-3" aria-label="核对新旧决定">
          {!withdrawn && !allExpired && (
            <p className="text-body font-medium">
              原决定仍保留。确认前，新建议不会自动带入对话。
            </p>
          )}
          <div className="grid grid-cols-1 divide-y divide-border rounded-xl border border-border sm:grid-cols-2 sm:divide-x sm:divide-y-0">
            <div className="min-w-0 space-y-2 break-words p-4">
              <h3 className="text-label text-fg-muted">
                原决定 · {previous.title} · 修订 {previous.revision}
              </h3>
              {previous.text.map((text, i) => (
                <p className="text-body" key={i}>
                  {text}
                </p>
              ))}
            </div>
            <div className="min-w-0 space-y-2 break-words p-4">
              <h3 className="text-label text-fg-muted">
                {withdrawn ? retired : "新建议"} · {task.title}
              </h3>
              {task.entries
                .filter((e) => e.author === "用户")
                .map((e) => (
                  <p key={e.key} className="text-body">
                    {e.text}
                  </p>
                ))}
            </div>
          </div>
          {!!previous.retain?.length && (
            <p className="break-words text-body">
              只更新变更字段将保留「{previous.retain.join("」「")}」。
            </p>
          )}
          <div className="flex flex-wrap items-center justify-between gap-3">
            <p className="text-label text-fg-muted">
              {previous.retain?.length
                ? "更新或整条替换都会撤销原记录及旧分享。"
                : "替换会撤销整条原记忆及旧分享。"}
              原记忆可在列表中找回。
            </p>
            <div className="flex flex-wrap gap-2">{decisionActions}</div>
          </div>
        </section>
      ) : (
        !allExpired &&
        (task.automatic || withdrawn) && (
          <p role="status" className="text-body text-fg-muted">
            {withdrawn
              ? `${retired}。不会自动带入，也不会从这段原文再次整理。已发出的内容无法收回。`
              : detail.historyReason === "taskOnly"
                ? "这项要求仅限原任务，留在工作历史中，不会带入新任务。"
                : progress
                  ? "这是任务进展。只有明确续做、匹配到此任务且授权允许时，才会自动带入。无明确期限的待办保留 30 天后过期。"
                  : applied
                    ? `${reviewLabel("applied", task.savedVia)}。任务名和决定可从你的原话核实。撤销后会停止自动使用并使旧分享失效。`
                    : task.review === "conflict"
                      ? "发现相似任务或多条说法。请核对下方来源，必要时更正后再记住。"
                      : task.review === "uncertain"
                        ? "还不能确定这是长期决定，确认前不会自动带入。"
                        : "模型整理的建议。请核对下方原文，确认后会长期保留。也可以更正，或忘记此任务。"}
          </p>
        )
      )}
      {task.automatic && !!task.concepts?.length && (
        <details className="space-y-1">
          <summary className="text-label text-fg-muted">查看本机检索词</summary>
          <p className="break-words text-body">{task.concepts.join(" · ")}</p>
          <p className="text-label text-fg-muted">
            这些词只用于本机检索。交接摘要和自动注入均不包含这些检索词。
          </p>
        </details>
      )}
      {handoff && (withdrawn || (task.automatic && !applied)) && (
        <p className="text-label text-fg-muted">
          {withdrawn
            ? retired + "的内容"
            : progress
              ? "原任务摘要"
              : "待核对的草稿"}{" "}
          · 以下是手动复制时的内容
        </p>
      )}
      {handoff ? (
        <section
          aria-label="交接预览"
          className="rounded-xl border border-border p-4"
        >
          <p className="whitespace-pre-wrap break-words text-body">{handoff}</p>
        </section>
      ) : allExpired ? null : (
        <p role="alert">
          部分证据已变化或无法核对，暂停复制和导出。请重新整理。
        </p>
      )}
      <section className="space-y-2">
        <h3 className="text-body font-medium">记忆来源</h3>
        {task.entries.map((entry) => {
          const inactive = detail.inactiveReasons?.[entry.key];
          return (
            <div
              key={entry.key}
              className="flex flex-wrap items-center gap-2 border-b border-border py-2"
            >
              <span className="text-label text-fg-muted">
                {detail.historyReason === "taskOnly"
                  ? "原任务要求"
                  : labels[entry.kind]}
                {entry.corrected && " · 由你更正"}
                {inactive && inactive !== "expired"
                  ? " · " + historyLabels[inactive]
                  : expiredKeys.includes(entry.key)
                    ? entry.validThrough
                      ? ` · 已过期（有效至 ${entry.validThrough}）`
                      : entry.kind === "followUp"
                        ? " · 已满 30 天"
                        : " · 已过期"
                    : entry.validThrough
                      ? ` · 有效至 ${entry.validThrough}`
                      : ""}
              </span>
              <span className="min-w-48 flex-1 break-words text-body">
                {entry.text}
              </span>
              <Button size="sm" variant="tertiary" asChild>
                <a
                  href={`#/sessions/${encodeURIComponent(entry.sessionId)}?anchor=${encodeURIComponent(entry.eventId)}`}
                >
                  {sourceName(
                    sources.find((s) => s.id === entry.sessionId)?.agent ?? "",
                  )}{" "}
                  · {date(entry.at)} · 原文
                </a>
              </Button>
            </div>
          );
        })}
      </section>
      <details open={!!share} className="space-y-2">
        <summary className="text-body font-medium">
          只读 MCP 交接{share ? " · 已分享" : ""}
        </summary>
        <p className="text-body text-fg-muted">
          只分享当前版本的摘要。持有连接文件的客户端均可读取，内容可能随对话发给远程模型。连接最长有效
          8
          小时。重新导出、修改任务、停用插件、变更来源授权、隐藏项目或服务重启都会使旧连接失效。
        </p>
        {share && (
          <div className="flex flex-wrap items-center gap-3">
            <span className="text-body">
              已导出给 {share.client} · 工具查询 {share.reads} 次
              {share.lastRead ? ` · 最近 ${date(share.lastRead)}` : ""}
            </span>
            <Button
              disabled={busy}
              variant="secondary"
              onClick={() =>
                run(async () => {
                  await memoryApi.revoke(scope, taskRef);
                  await view.invalidate();
                  message("已撤销连接，已复制的内容无法收回。");
                })
              }
            >
              撤销连接
            </Button>
            <Button
              disabled={busy}
              variant="ghost"
              onClick={() => void view.invalidate()}
            >
              核对状态
            </Button>
          </div>
        )}
        <div className="flex flex-wrap items-center gap-2">
          <div className="w-48">
            <Select
              value={client}
              onValueChange={(v) => {
                if (v) setClient(v);
              }}
              disabled={busy}
            >
              <SelectTrigger aria-label="目标客户端" />
              <SelectContent>
                {[
                  "OpenCode",
                  "Claude Code",
                  "Codex",
                  "Hermes",
                  "Antigravity",
                ].map((item) => (
                  <SelectItem key={item} value={item}>
                    {item}
                  </SelectItem>
                ))}
              </SelectContent>
            </Select>
          </div>
          <Button
            disabled={busy || !handoff}
            variant="secondary"
            onClick={() =>
              run(async () => {
                try {
                  if (await memoryApi.export(scope, taskRef, client))
                    message("连接文件已保存，尚未核验目标端连接。");
                } finally {
                  await view.invalidate();
                }
              })
            }
          >
            {share ? "替换并导出连接" : "授权并导出连接"}
          </Button>
        </div>
        <p className="text-label text-fg-muted">
          导出的 JSON 仅供手动合并到可信客户端的本机配置。
          {client === "Antigravity" &&
            "仅将 worksha_memory 项合并到 Antigravity 本机 mcp_config.json 的 mcpServers，保留已有服务。连接使用 Streamable HTTP。"}
          {client === "Codex"
            ? "需转换为 TOML。"
            : client === "Hermes"
              ? "需转换为 YAML。"
              : ""}
          请勿放进版本库。Worksha 不会改写 Agent 设置。
        </p>
      </details>
      <div className="flex flex-wrap items-center gap-2">
        {confirm ? (
          <>
            <p className="text-body">
              删除本地记忆并撤销连接？这些原文片段不会再自动整理。原会话和已发出的内容仍然保留。此操作无法撤销。
            </p>
            <Button
              disabled={busy}
              variant="secondary"
              onClick={() => setConfirm(false)}
            >
              取消
            </Button>
            <Button
              disabled={busy}
              variant="destructive"
              onClick={() =>
                run(async () => {
                  await memoryApi.forget(scope, taskRef);
                  forgotten();
                })
              }
            >
              确认忘记
            </Button>
          </>
        ) : (
          <Button
            disabled={busy}
            variant="ghost"
            onClick={() => setConfirm(true)}
          >
            忘记此任务
          </Button>
        )}
      </div>
    </div>
  );
}
