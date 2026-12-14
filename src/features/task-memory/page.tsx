import { useState, useCallback, useMemo, useEffect, useRef } from "react";
import type { ColumnDef } from "@tanstack/react-table";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { useIcon } from "@/lib/icon-context";
import { DataTable, useDataTable } from "@/shared/ui/data-table";
import { dataTablePagination } from "@/shared/ui/data-table-labels";
import { formatDateTime as date } from "@/shared/lib/date-time";
import { usePollingResource } from "@/shared/hooks/use-polling-resource";
import { subscribeBackendRecovery } from "@/shared/lib/backend-recovery";
import { subscribeCapabilityAccess } from "@/shared/lib/capability-access";
import { memoryApi } from "./api";
import { Editor } from "./editor";
import { Reader } from "./reader";
import { AutomationPanel } from "./automation";
import type { Summary, Detail, Source, Ref } from "./types";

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
  const [automate, setAutomate] = useState(false);
  const [screen, setScreen] = useState<Screen>({ view: "list" });
  const [message, setMessage] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const runId = useRef(0);
  const Back = useIcon("arrow-left");
  const Plus = useIcon("plus");
  useEffect(() => {
    let live = true;
    if (from) {
      setBusy(true);
      memoryApi
        .sources("", undefined, from)
        .then(({ scope, data }) => {
          if (!live) return;
          if (data.items.length)
            setScreen({ view: "editor", scope, sources: data.items });
          else setError("该会话暂不可用，请先核对项目和来源授权。");
        })
        .catch((e: unknown) => {
          if (live) setError(String(e));
        })
        .finally(() => {
          if (live) setBusy(false);
        });
    }
    return () => {
      live = false;
      runId.current = 0;
    };
  }, [from]);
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
      aria-label="任务记忆"
      className="mx-auto w-full max-w-6xl space-y-4"
    >
      <div className="flex flex-wrap items-center justify-between gap-3">
        {screen.view === "list" ? (
          <>
            <div className="space-y-1">
              <h2 className="text-title font-medium">任务交接</h2>
              <p className="text-body text-fg-muted">
                汇集同一项目中的决定、约束和待办。可以手动核对，或授权模型服务定期整理。
              </p>
            </div>
            <Button
              leadingIcon={Plus}
              disabled={busy}
              onClick={() =>
                run(async () => {
                  const { scope } = await memoryApi.list("");
                  go({ view: "editor", scope, sources: [] });
                })
              }
            >
              整理会话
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
          <AutomationPanel
            expanded={automate}
            toggle={() => setAutomate(!automate)}
            busy={busy}
            run={run}
            message={setMessage}
          />
          <Library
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
        </>
      ) : screen.view === "editor" ? (
        <Editor
          {...screen}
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
          scope={screen.scope}
          taskRef={screen.ref}
          busy={busy}
          run={run}
          message={setMessage}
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

function Library({
  busy,
  open,
  forget,
}: {
  busy: boolean;
  open: (scope: string, ref: Ref) => void;
  forget: (scope: string, ref: Ref, reload: () => Promise<void>) => void;
}) {
  const [query, setQuery] = useState("");
  const [pending, setPending] = useState<Ref | null>(null);
  const load = useCallback(() => memoryApi.list(query), [query]);
  const list = usePollingResource(query, load);
  const scope = list.data?.scope;
  const items = useMemo(
    () => (list.error ? [] : (list.data?.data.items ?? [])),
    [list.data, list.error],
  );
  const columns = useMemo<ColumnDef<Summary>[]>(
    () => [
      {
        id: "title",
        header: "任务",
        cell: ({ row: { original: t } }) =>
          t.unavailable ? (
            <span>来源不可用 · {t.id.slice(0, 8)}</span>
          ) : (
            <span className="block max-w-96 truncate font-medium">
              {t.title}
            </span>
          ),
      },
      {
        id: "project",
        header: "项目与来源",
        cell: ({ row: { original: t } }) =>
          t.unavailable ? (
            "待重新授权或索引"
          ) : (
            <>
              {t.project}
              <p className="text-label text-fg-muted">
                {[...new Set(t.sources.map((s) => s.agent))].join(" · ")}
              </p>
            </>
          ),
      },
      {
        id: "notes",
        header: "记忆",
        cell: ({ row: { original: t } }) =>
          !t.unavailable && (
            <>
              {t.count} 条 · {t.automatic ? "自动整理" : "已核对"}
              {t.share ? " · 已导出" : ""}
            </>
          ),
      },
      {
        id: "updated",
        header: "最近整理",
        cell: ({ row: { original: t } }) => !t.unavailable && date(t.updatedAt),
      },
      {
        id: "open",
        header: "操作",
        cell: ({ row: { original: t } }) => (
          <Button
            size="sm"
            disabled={busy || !scope}
            variant="tertiary"
            onClick={(e) => {
              e.stopPropagation();
              if (scope) {
                if (t.unavailable) setPending(t);
                else open(scope, t);
              }
            }}
          >
            {t.unavailable ? "忘记" : "查看"}
          </Button>
        ),
      },
    ],
    [scope, busy, open],
  );
  const { table } = useDataTable({
    data: items,
    columns,
    getRowId: (t) => t.id,
    enableRowSelection: false,
    initialState: { pagination: { pageSize: 10, pageIndex: 0 } },
  });
  return (
    <>
      <div className="flex items-center gap-3">
        <Input
          aria-label="搜索任务记忆"
          placeholder="搜索任务、记忆内容、检索词、项目或 Agent"
          value={query}
          onChange={(e) => setQuery(e.target.value)}
        />
        <Button
          variant="secondary"
          disabled={busy || list.loading}
          onClick={() => void list.reload()}
        >
          刷新
        </Button>
      </div>
      {list.error ? (
        <p role="alert">{list.error}</p>
      ) : (
        <DataTable
          table={table}
          role="region"
          aria-label="已保存的任务"
          onRowActivate={({ original: t }) => {
            if (!busy && scope && !t.unavailable) open(scope, t);
          }}
          isLoading={list.loading && !list.data}
          loadingMessage="正在核对来源…"
          emptyMessage={
            query
              ? "没有匹配的任务"
              : "还没有保存的任务。选择「整理会话」开始。"
          }
          paginationProps={{ labels: dataTablePagination }}
        />
      )}
      {pending && scope && (
        <div className="flex flex-wrap items-center gap-2">
          <p>
            忘记任务 {pending.id.slice(0, 8)}{" "}
            的本地记忆并撤销分享？此操作无法撤回。
          </p>
          <Button
            disabled={busy}
            variant="secondary"
            onClick={() => setPending(null)}
          >
            取消
          </Button>
          <Button
            disabled={busy}
            variant="destructive"
            onClick={() => {
              forget(scope, pending, list.invalidate);
              setPending(null);
            }}
          >
            确认忘记
          </Button>
        </div>
      )}
    </>
  );
}
