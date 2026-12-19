import { useCallback, useState } from "react";
import { Button } from "@/components/ui/button";
import { Checkbox } from "@/components/ui/checkbox";
import { useIcon } from "@/lib/icon-context";
import { usePollingResource } from "@/shared/hooks/use-polling-resource";
import { backendReadEpoch } from "@/shared/lib/backend-recovery";
import { capabilityAccessEpoch } from "@/shared/lib/capability-access";
import { memoryApi } from "./api";
import { copyVerified } from "./clipboard";
import { labels, type ProjectMemory, type Ref } from "./types";

function compose(data: ProjectMemory, include: Set<string>) {
  const task = data.progress;
  if (!task) return "";
  return [
    "[Worksha 任务交接] " + task.title,
    "请继续这项任务。下列内容来自原会话和项目资料，请先检查当前工作树。",
    ...task.entries.map((e) => labels[e.kind] + " · " + e.text),
    ...(task.activity ?? [])
      .filter((a) =>
        include.has(JSON.stringify([a.sessionId, a.eventId, a.text])),
      )
      .map((a) => a.text),
    ...(task.partial ? ["原会话仅有部分摘录。"] : []),
    ...data.knowledge
      .filter((k) => include.has(k.id))
      .map((k) => "项目约定 · " + k.text),
    ...data.guides
      .filter((g) => include.has(g.path))
      .map(
        (g) =>
          "仓库参考 · " +
          g.path +
          "#L" +
          g.lines[0].line +
          " · " +
          g.lines[0].text,
      ),
  ].join("\n");
}
export function Handoff({
  projectId,
  scope,
  task,
  guides,
  agent,
  close,
}: {
  projectId: string;
  scope: string;
  task: Ref;
  guides: boolean;
  agent: string;
  close: () => void;
}) {
  const [included, setIncluded] = useState(new Set<string>());
  const [destination, setDestination] = useState(
    agent === "opencode" ? "Claude Code" : "OpenCode",
  );
  const [feedback, setFeedback] = useState("");
  const [busy, setBusy] = useState(false);
  const Copy = useIcon("copy");
  const { id, revision } = task;
  const load = useCallback(
    () => memoryApi.project(scope, projectId, guides, { id, revision }),
    [scope, projectId, guides, id, revision],
  );
  const view = usePollingResource(
    JSON.stringify([scope, projectId, guides, id, revision]),
    load,
    true,
    0,
  );
  const data = view.data?.data;
  if (view.error) return <p role="alert">暂时无法交接。{view.error}</p>;
  if (!data?.progress) return <p role="status">正在读取交接材料…</p>;
  const preview = compose(data, included);
  async function copy() {
    setBusy(true);
    setFeedback("");
    const before = backendReadEpoch(),
      access = capabilityAccessEpoch();
    try {
      await copyVerified(
        load().then((response) => {
          if (
            before !== backendReadEpoch() ||
            access !== capabilityAccessEpoch() ||
            response.scope !== scope ||
            compose(response.data, included) !== preview
          )
            throw new Error("changed");
          return preview;
        }),
      );
      setFeedback("已复制，请粘贴到 " + destination + " 的同一工作树会话。");
    } catch {
      setFeedback("未复制。请重新打开交接预览，检查来源或剪贴板权限。");
    } finally {
      setBusy(false);
    }
  }
  const options: {
    key: string;
    label: string;
    text: string;
    source?: { sessionId: string; eventId: string };
  }[] = [
    ...(data.progress.activity ?? []).map((a) => ({
      key: JSON.stringify([a.sessionId, a.eventId, a.text]),
      label: "同一轮工具记录",
      text: a.text,
      source: a,
    })),
    ...data.knowledge.map((k) => ({ key: k.id, label: k.title, text: k.text })),
    ...data.guides.map((g) => ({
      key: g.path,
      label: g.path + "#L" + g.lines[0].line,
      text: g.lines[0].text,
    })),
  ];
  return (
    <section
      className="space-y-3 rounded-lg border border-border bg-surface-raised p-4"
      aria-label="交接预览"
    >
      <div className="flex flex-wrap items-center gap-2">
        <h4 className="mr-auto font-medium">交接预览</h4>
        {["Claude Code", "OpenCode"].map((name) => (
          <Button
            key={name}
            disabled={busy}
            size="sm"
            variant={destination === name ? "secondary" : "ghost"}
            aria-pressed={destination === name}
            onClick={() => {
              setDestination(name);
              setFeedback("");
            }}
          >
            {name}
          </Button>
        ))}
      </div>
      {!data.progress.activity?.length && (
        <p className="text-label text-fg-muted">
          这轮没有可核实的文件写入或检查结果。接手后请先确认工作树状态。
        </p>
      )}
      {!!options.length && (
        <fieldset className="space-y-2">
          <legend className="mb-1 text-label text-fg-muted">
            可随交接摘要附上
          </legend>
          {options.map((o) => (
            <label
              key={o.key}
              className="flex items-start gap-2 break-words text-body"
            >
              <Checkbox
                disabled={busy}
                checked={included.has(o.key)}
                onCheckedChange={(v) => {
                  const next = new Set(included);
                  if (v) next.add(o.key);
                  else next.delete(o.key);
                  setIncluded(next);
                  setFeedback("");
                }}
              />
              <span className="min-w-0">
                {o.text}
                <span className="block text-label text-fg-muted">
                  {o.label}
                  {o.source && (
                    <a
                      className="ml-2 text-fg-brand hover:underline"
                      href={
                        "#/sessions/" +
                        encodeURIComponent(o.source.sessionId) +
                        "?anchor=" +
                        encodeURIComponent(o.source.eventId)
                      }
                    >
                      查看原文
                    </a>
                  )}
                </span>
              </span>
            </label>
          ))}
        </fieldset>
      )}
      <p className="whitespace-pre-wrap break-words rounded-lg bg-surface-subtle p-3 text-body">
        {preview}
      </p>
      <div className="flex flex-wrap items-center gap-2">
        <Button
          size="sm"
          leadingIcon={Copy}
          disabled={busy}
          onClick={() => void copy()}
        >
          复制给 {destination}
        </Button>
        <Button size="sm" variant="ghost" disabled={busy} onClick={close}>
          收起预览
        </Button>
        <p className="text-label text-fg-muted" role="status">
          {feedback || "仅复制上方内容，不会自动发起会话。"}
        </p>
      </div>
    </section>
  );
}
