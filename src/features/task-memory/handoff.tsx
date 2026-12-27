import { useCallback, useState } from "react";
import { Button } from "@/components/ui/button";
import { Checkbox } from "@/components/ui/checkbox";
import { useIcon } from "@/lib/icon-context";
import { usePollingResource } from "@/shared/hooks/use-polling-resource";
import { backendReadEpoch } from "@/shared/lib/backend-recovery";
import { capabilityAccessEpoch } from "@/shared/lib/capability-access";
import { memoryApi } from "./api";
import { copyVerified } from "./clipboard";
import { sourceKinds, type Ref } from "./types";
import { checklist, citationId, compose, section } from "./brief";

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
  const checks = checklist(data.progress.projectFacts);
  const allChecks = checks.every((k) => included.has(k));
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
    ...(data.progress.reports ?? []).map((report) => ({
      key: report.key,
      label: "Agent 自述，尚未核实",
      text: report.text,
      source: report,
    })),
    ...(data.progress.projectFacts?.sources ?? []).map((s) => ({
      key: citationId(s),
      label:
        (s.neighbor ? "同一节待办 · " : "") +
        (s.nextPhase ? "相邻阶段的待办 · " : "") +
        section(s) +
        " · " +
        sourceKinds[s.kind] +
        " · " +
        s.path +
        "#L" +
        s.line,
      text: s.text,
    })),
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
          {!!checks.length && (
            <Button
              size="sm"
              variant="secondary"
              disabled={busy}
              onClick={() => {
                const next = new Set(included);
                for (const key of checks) {
                  if (allChecks) next.delete(key);
                  else next.add(key);
                }
                setIncluded(next);
                setFeedback("");
              }}
            >
              {allChecks ? "取消选取检查清单" : "选取未验证项和检查清单"} ·{" "}
              {checks.length}
            </Button>
          )}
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
      <p
        aria-label="将要复制的交接内容"
        className="whitespace-pre-wrap break-words rounded-lg bg-surface-subtle p-3 text-body"
      >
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
