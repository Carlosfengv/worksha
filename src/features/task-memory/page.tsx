import { useState, useCallback, useEffect, useRef } from "react";
import { Button } from "@/components/ui/button";
import { useIcon } from "@/lib/icon-context";
import { usePollingResource } from "@/shared/hooks/use-polling-resource";
import { useAgentDirectory } from "@/shared/hooks/use-agent-directory";
import { subscribeBackendRecovery } from "@/shared/lib/backend-recovery";
import { subscribeCapabilityAccess } from "@/shared/lib/capability-access";
import { memoryApi } from "./api";
import { Editor } from "./editor";
import { Reader } from "./reader";
import { AutomationPanel, Choice } from "./automation";
import { SessionMemory } from "./session-memory";
import { LocalModelStatus } from "./local-model-status";
import { Library, type Tab } from "./library";
import type { Detail, Source, Ref } from "./types";

type Screen =
  | { view: "list" }
  | { view: "editor"; scope: string; sources: Source[]; previous?: Detail }
  | { view: "reader"; scope: string; ref: Ref };

export function MemoryPage({ from }: { from?: string }) {
  const [epoch, setEpoch] = useState(0);
  useEffect(() => {
    const reset = () => setEpoch((v) => v + 1);
    const off = subscribeCapabilityAccess(reset);
    const end = subscribeBackendRecovery(reset);
    return () => {
      off();
      end();
    };
  }, []);
  return <Workspace key={epoch} from={from} />;
}

function Workspace({ from }: { from?: string }) {
  const { sourceName } = useAgentDirectory();
  const [selected, select] = useState<string>();
  const [tab, changeTab] = useState<Tab>("overview");
  const [guideProject, setGuideProject] = useState<string>();
  const [usageRevision, refreshUsage] = useState(0);
  const [screen, setScreen] = useState<Screen>({ view: "list" });
  const [message, setMessage] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const runId = useRef(0);
  const Back = useIcon("arrow-left");
  const Plus = useIcon("plus");
  const load = useCallback(() => memoryApi.automation(from), [from]);
  const view = usePollingResource(
    from ?? "memory-projects",
    load,
    screen.view === "list",
    7000,
  );
  const options = view.error ? undefined : view.data?.data;
  const session = options?.session;
  const scope = view.data?.scope;
  const project = options?.projects.find(
    (p) =>
      p.id ===
      (session?.source.projectId ?? selected ?? options.projects[0]?.id),
  );
  const pendingSources = options?.pendingSources?.filter(
    (s) => !project || s.projectId === project.id,
  );
  useEffect(() => {
    if (selected === undefined && project) select(project.id);
  }, [project, selected]);
  useEffect(
    () => () => {
      runId.current = 0;
    },
    [],
  );
  function go(next: Screen, note = "") {
    setError("");
    setMessage(note);
    setScreen(next);
  }
  function run(action: () => Promise<void>) {
    if (busy) return;
    setError("");
    setMessage("");
    setBusy(true);
    const id = ++runId.current;
    void action()
      .catch((e: unknown) => {
        if (id === runId.current)
          setError(e instanceof Error ? e.message : String(e));
      })
      .finally(() => {
        if (id === runId.current) setBusy(false);
      });
  }
  const back = () => go({ view: "list" });
  const read = (scope: string, ref: Ref, note = "") =>
    go({ view: "reader", scope, ref }, note);
  return (
    <section
      aria-label="项目记忆"
      className="mx-auto w-full max-w-6xl space-y-4"
    >
      <div className="flex flex-wrap items-center justify-between gap-3">
        {screen.view === "list" ? (
          <>
            <div className="flex flex-1 flex-wrap items-center gap-3">
              <h2 className="text-title font-medium">项目记忆</h2>
              {options && !from && options.projects.length > 0 && (
                <div className="min-w-48 max-w-sm flex-1">
                  <Choice
                    inline
                    label="记忆项目"
                    choices={[
                      ...options.projects.map((p) => ({
                        id: p.id,
                        label:
                          p.name +
                          (options.projects.some(
                            (other) =>
                              other.id !== p.id && other.name === p.name,
                          )
                            ? " · " + p.id.slice(-8)
                            : ""),
                      })),
                      { id: "*", label: "全部项目" },
                    ]}
                    value={project?.id ?? "*"}
                    disabled={busy}
                    onChange={(id) => {
                      select(id || "*");
                      changeTab("overview");
                      setGuideProject(undefined);
                      setMessage("");
                      setError("");
                    }}
                  />
                </div>
              )}

              <LocalModelStatus />
            </div>
            <Button
              leadingIcon={Plus}
              variant="secondary"
              disabled={
                busy || !scope || !!session?.temporary || (!!from && !session)
              }
              onClick={() => {
                if (scope)
                  go({
                    view: "editor",
                    scope,
                    sources: session ? [session.source] : [],
                  });
              }}
            >
              {session ? "手动整理此会话" : "手动整理"}
            </Button>
          </>
        ) : (
          <Button
            disabled={busy}
            leadingIcon={Back}
            variant="ghost"
            onClick={back}
          >
            {screen.view === "editor" ? "取消整理" : "全部记忆"}
          </Button>
        )}
        {busy && (
          <span role="status" className="text-label text-fg-muted">
            正在处理…
          </span>
        )}
      </div>
      {error && (
        <p role="alert" className="text-body text-fg-danger">
          {error}
        </p>
      )}
      {message && (
        <p role="status" className="text-body">
          {message}
        </p>
      )}
      {screen.view === "list" ? (
        <>
          {from && (
            <Button variant="ghost" size="sm" leadingIcon={Back} asChild>
              <a href={`#/sessions/${encodeURIComponent(from)}`}>返回原会话</a>
            </Button>
          )}
          {view.error ? (
            <div role="alert">
              {view.error}{" "}
              <Button variant="secondary" onClick={() => void view.reload()}>
                重试
              </Button>
            </div>
          ) : !options || !scope ? (
            <p role="status">正在识别项目、Agent 和服务…</p>
          ) : (
            <>
              {session && (
                <SessionMemory
                  session={session}
                  services={options.services}
                  busy={busy}
                  open={(ref) => read(scope, ref)}
                  retry={(token) =>
                    run(async () => {
                      try {
                        await memoryApi.retryRemember(
                          scope,
                          session.source.id,
                          token,
                        );
                      } finally {
                        refreshUsage((n) => n + 1);
                        await view.invalidate();
                      }
                    })
                  }
                  mark={(usage) =>
                    run(async () => {
                      try {
                        await memoryApi.markUnrelated(
                          scope,
                          session.source.id,
                          usage,
                        );
                      } finally {
                        await view.invalidate();
                      }
                    })
                  }
                  toggle={(row) =>
                    run(async () => {
                      try {
                        await memoryApi.toggleAutomaticUse(scope, row);
                      } finally {
                        refreshUsage((n) => n + 1);
                        await view.invalidate();
                      }
                    })
                  }
                  rate={(usage, rating) =>
                    run(async () => {
                      try {
                        await memoryApi.feedback(
                          scope,
                          session.source.id,
                          usage,
                          rating,
                        );
                      } finally {
                        await view.invalidate();
                      }
                    })
                  }
                  makeTemporary={() =>
                    run(async () => {
                      await memoryApi.makeTemporary(scope, session.source.id);
                      await view.invalidate();
                      setMessage("此会话已设为临时。之前发送的内容无法收回。");
                    })
                  }
                />
              )}
              {from && !session && (
                <p role="alert">
                  无法核对此会话的项目，请返回原会话检查来源授权。
                </p>
              )}
              {!from && !!pendingSources?.length && (
                <nav aria-label="待补存会话" className="space-y-2 text-body">
                  <h3 className="font-medium">待补存的会话</h3>
                  <p className="text-fg-muted">
                    打开会话核对原文。补存只在本机进行，不会开启自动记忆。
                  </p>
                  <ul className="max-h-40 space-y-2 overflow-y-auto">
                    {pendingSources.map((s) => (
                      <li key={s.id}>
                        <a
                          className="break-words text-fg-brand hover:underline"
                          href={
                            "#/task-memory?from=" + encodeURIComponent(s.id)
                          }
                        >
                          {sourceName(s.agent)} · {s.title || "未命名会话"}
                        </a>
                      </li>
                    ))}
                  </ul>
                </nav>
              )}
              {!options.projects.length && (
                <p role="status">暂无可用项目，请先核对会话来源授权和索引。</p>
              )}
              {!session?.temporary && (!from || !!session) && project && (
                <AutomationPanel
                  key={JSON.stringify(["automation", scope, project.id])}
                  project={project}
                  options={options}
                  scope={scope}
                  reload={view.invalidate}
                  busy={busy}
                  run={run}
                  message={setMessage}
                />
              )}
              {!session?.temporary && (!from || !!session) && (
                <Library
                  key={JSON.stringify(["library", scope, project?.id])}
                  scope={scope}
                  usageRevision={usageRevision}
                  tab={tab}
                  changeTab={changeTab}
                  guides={guideProject === JSON.stringify([scope, project?.id])}
                  setGuides={(on) =>
                    setGuideProject(
                      on ? JSON.stringify([scope, project?.id]) : undefined,
                    )
                  }
                  rules={options.rules}
                  projectId={project?.id}
                  busy={busy}
                  open={read}
                  forget={(scope, ref, reload) =>
                    run(async () => {
                      await memoryApi.forget(scope, ref);
                      await reload();
                      setMessage("已忘记该任务，原生会话保持不变。");
                    })
                  }
                />
              )}
            </>
          )}
        </>
      ) : screen.view === "editor" ? (
        <Editor
          {...screen}
          projectId={selected === "*" ? undefined : selected}
          busy={busy}
          save={(draft) =>
            run(async () => {
              const saved = await memoryApi.save(screen.scope, draft);
              read(
                screen.scope,
                saved,
                "已保存到本机。修改前导出的连接已失效。",
              );
            })
          }
        />
      ) : (
        <Reader
          key={screen.ref.id + ":" + screen.ref.revision}
          scope={screen.scope}
          taskRef={screen.ref}
          busy={busy}
          run={run}
          message={setMessage}
          saved={(ref, note) =>
            read(screen.scope, ref, note ?? "已确认并记住。旧版分享已失效。")
          }
          edit={(detail) =>
            go({
              view: "editor",
              scope: screen.scope,
              sources: detail.sources,
              previous: detail,
            })
          }
          forgotten={() =>
            go({ view: "list" }, "已忘记该任务，原生会话保持不变。")
          }
        />
      )}
    </section>
  );
}
