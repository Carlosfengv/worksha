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
import { labels, type Detail, type Ref } from "./types";

export function Reader({
  scope,
  taskRef,
  busy,
  run,
  message,
  edit,
  forgotten,
}: {
  scope: string;
  taskRef: Ref;
  busy: boolean;
  run: (action: () => Promise<void>) => void;
  message: (note: string) => void;
  edit: (detail: Detail) => void;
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
  if (!view.data) return <p role="status">正在重新核对原会话…</p>;
  const detail = view.data.data;
  const { task, sources, handoff, share } = detail;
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
      if (typeof ClipboardItem !== "undefined" && navigator.clipboard?.write) {
        await navigator.clipboard.write([
          new ClipboardItem({
            "text/plain": text.then(
              (value) => new Blob([value], { type: "text/plain" }),
            ),
          }),
        ]);
      } else {
        await navigator.clipboard.writeText(await text);
      }
      message("已复制交接摘要。");
    });
  return (
    <div className="space-y-5">
      <div className="flex flex-wrap items-center justify-between gap-3">
        <div className="min-w-0 space-y-1">
          <h2 className="break-words text-title font-medium">{task.title}</h2>
          <p className="text-label text-fg-muted">
            {sources[0]?.project} · {sources.length} 个会话 · 修订{" "}
            {task.revision}
          </p>
        </div>
        <div className="flex gap-2">
          <Button
            disabled={busy}
            variant="secondary"
            onClick={() => edit(detail)}
          >
            编辑与补充
          </Button>
          <Button leadingIcon={Copy} disabled={busy || !handoff} onClick={copy}>
            复制交接摘要
          </Button>
        </div>
      </div>
      {task.automatic && (
        <p role="status" className="text-body text-fg-muted">
          模型自动整理，尚未核对。下次整理会更新自动结果。通过「编辑与补充」确认保存后，可长期保留这一项。
        </p>
      )}
      {task.automatic && !!task.concepts?.length && (
        <section className="space-y-1">
          <h3 className="text-body font-medium">语义检索词</h3>
          <p className="break-words text-body">{task.concepts.join(" · ")}</p>
          <p className="text-label text-fg-muted">
            这些词只用于本机检索。交接摘要和自动注入均不包含这些检索词。
          </p>
        </section>
      )}
      {handoff ? (
        <section
          aria-label="交接预览"
          className="rounded-xl border border-border p-4"
        >
          <p className="whitespace-pre-wrap break-words text-body">{handoff}</p>
        </section>
      ) : (
        <p role="alert">
          部分证据已变化或无法核对，暂停复制和导出。请重新整理。
        </p>
      )}
      <section className="space-y-2">
        <h3 className="text-body font-medium">记忆来源</h3>
        {task.entries.map((entry) => (
          <div
            key={entry.key}
            className="flex flex-wrap items-center gap-2 border-b border-border py-2"
          >
            <span className="text-label text-fg-muted">
              {labels[entry.kind]}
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
        ))}
      </section>
      <section className="space-y-2">
        <h3 className="text-body font-medium">只读 MCP 交接</h3>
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
      </section>
      <div className="flex flex-wrap items-center gap-2">
        {confirm ? (
          <>
            <p className="text-body">
              删除本地记忆并撤销连接？保留原会话和已导出的文件。此操作无法撤销。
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
