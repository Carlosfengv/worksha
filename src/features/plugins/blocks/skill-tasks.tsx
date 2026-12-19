import { useMemo, useRef, useState } from "react";
import type { ColumnDef } from "@tanstack/react-table";
import { Button } from "@/components/ui/button";
import {
  Dialog,
  DialogContent,
  DialogHeader,
  DialogTitle,
  DialogDescription,
} from "@/components/ui/dialog";
import { sessionLink } from "@/features/sessions/display";
import { formatDateTime } from "@/shared/lib/date-time";
import { DataTable, useDataTable } from "@/shared/ui/data-table";
import type {
  SkillProcess,
  SkillTask,
} from "../../../../contracts/plugins/platform/types";
import { agentName } from "./skill-records";

export type SaveTask = (
  task: SkillTask,
  satisfied: boolean | null,
) => Promise<void>;

function TaskVote({ task, save }: { task: SkillTask; save: SaveTask }) {
  const [busy, setBusy] = useState(false);
  const [failed, setFailed] = useState(false);
  const pending = useRef(false);
  const previous = task.feedback?.satisfied;
  async function vote(choice: boolean | null) {
    if (pending.current || choice === previous) return;
    pending.current = true;
    setFailed(false);
    setBusy(true);
    try {
      await save(task, choice);
    } catch {
      setFailed(true);
    } finally {
      pending.current = false;
      setBusy(false);
    }
  }
  return (
    <div
      className="space-y-1"
      role="group"
      aria-label={"评价任务 " + task.sessionTitle}
    >
      <div className="flex flex-wrap items-center gap-1">
        {[true, false].map((choice) => (
          <Button
            key={String(choice)}
            size="xs"
            variant={previous === choice ? "primary" : "secondary"}
            aria-pressed={previous === choice}
            disabled={busy}
            onClick={(event) => {
              event.stopPropagation();
              void vote(choice);
            }}
          >
            {choice ? "满意" : "不满意"}
          </Button>
        ))}
        {previous != null && (
          <Button
            size="xs"
            variant="ghost"
            disabled={busy}
            onClick={(event) => {
              event.stopPropagation();
              void vote(null);
            }}
          >
            撤销
          </Button>
        )}
      </div>
      {busy && (
        <p role="status" className="text-label text-fg-muted">
          正在保存…
        </p>
      )}
      {failed && (
        <p role="alert" className="text-label text-fg-danger">
          未确认保存，请刷新后核对。
        </p>
      )}
    </div>
  );
}

function processText(row: SkillProcess) {
  const attempts = row.returned + row.errors + row.unknown;
  const outputs = [
    row.subsequentReply && "最终回复",
    row.subsequentFiles && " " + row.subsequentFiles + " 个文件改动",
  ].filter(Boolean);
  return [
    row.observed && "仅确认读取或注入指令，执行情况未知",
    attempts > 1 && "调用 " + attempts + " 次",
    row.recovered
      ? "报错后再次调用已返回"
      : row.errors && "报错 " + row.errors + " 次",
    row.returned && !row.recovered && !outputs.length && "工具已返回",
    row.unknown && "结果未知 " + row.unknown + " 次",
    outputs.length
      ? (row.observed ? "观测后有" : "返回后有") + outputs.join("和")
      : "未确认后续交付",
  ]
    .filter(Boolean)
    .join(" · ");
}

function TaskDialog({
  task,
  save,
  close,
}: {
  task: SkillTask;
  save: SaveTask;
  close: () => void;
}) {
  const link = (id: string, label: string) => (
    <Button size="xs" variant="tertiary" asChild>
      <a
        href={`#${sessionLink(task.sessionId, { anchor: id })}`}
        data-workspace-resource
        data-workspace-title={task.sessionTitle}
        onClick={close}
      >
        {label}
      </a>
    </Button>
  );
  return (
    <Dialog
      open
      onOpenChange={(open) => {
        if (!open) close();
      }}
    >
      <DialogContent className="max-h-[85vh] overflow-auto sm:max-w-2xl">
        <DialogHeader>
          <DialogTitle className="wrap-anywhere">
            {task.sessionTitle}
          </DialogTitle>
          <DialogDescription>
            {agentName(task.agent)} · {formatDateTime(task.occurredAt, "full")}
            {task.project && " · " + task.project}
          </DialogDescription>
        </DialogHeader>
        <div className="space-y-4 text-body">
          <div className="space-y-2">
            <div className="flex flex-wrap items-center gap-2">
              <h3 className="font-medium">本轮成果</h3>
              {task.replyId ? (
                link(task.replyId, "查看最终回复")
              ) : (
                <span className="text-label text-fg-muted">未找到最终回复</span>
              )}
            </div>
            {task.fileCount != null && task.fileCount > 0 && (
              <details>
                <summary className="cursor-pointer">
                  {task.fileCount} 个文件有改动
                  {task.rewrittenFiles
                    ? "，其中 " + task.rewrittenFiles + " 个改动多次"
                    : ""}
                </summary>
                <ul className="divide-y divide-border">
                  {task.files.map((file) => (
                    <li
                      key={file.path + file.writeId}
                      className="flex items-center gap-2 py-2 text-label"
                    >
                      <span className="min-w-0 flex-1 font-mono wrap-anywhere">
                        {file.path}
                      </span>
                      <span className="text-fg-muted">{file.changes} 次</span>
                      {link(file.writeId, "定位写入")}
                    </li>
                  ))}
                </ul>
                {task.fileCount > task.files.length && (
                  <p className="text-label text-fg-muted">
                    仅展示前 {task.files.length} 个文件，其余可在会话中查看。
                  </p>
                )}
              </details>
            )}
            {task.fileCount == null && (
              <p className="text-label text-fg-muted">
                当前插件未启用文件关联。
              </p>
            )}
          </div>
          <div className="space-y-2 border-t border-border pt-3">
            <h3 className="font-medium">对这次任务的最终成果满意吗？</h3>
            <div className="flex flex-wrap items-center gap-2">
              <TaskVote task={task} save={save} />
              {task.feedback == null && (
                <Button size="xs" variant="ghost" onClick={close}>
                  跳过
                </Button>
              )}
            </div>
            <p className="text-label text-fg-muted">
              整轮任务只评一次，评价不会计作单个 Skill 的得分。
            </p>
          </div>
          <div className="space-y-2 border-t border-border pt-3">
            <h3 className="font-medium">系统分析</h3>
            <p className="text-label text-fg-muted">
              {task.skillCount > 1
                ? "同轮涉及 " +
                  task.skillCount +
                  " 个 Skill，无法拆分各自的贡献。"
                : "仅发现一个 Skill，时间顺序无法证明它独立完成了任务。"}
            </p>
            {task.processes.map((p) => (
              <div key={p.eventId} className="space-y-1">
                <div className="flex flex-wrap items-center gap-2">
                  <span className="font-medium wrap-anywhere">{p.name}</span>
                  {link(p.eventId, p.errors ? "查看报错" : "查看记录")}
                </div>
                <p className="text-label text-fg-muted">{processText(p)}</p>
              </div>
            ))}
            {task.skillCount > task.processes.length && (
              <p className="text-label text-fg-muted">
                仅展开前 {task.processes.length} 个 Skill。
              </p>
            )}
          </div>
        </div>
      </DialogContent>
    </Dialog>
  );
}

export function SkillTasks({
  tasks,
  save,
  selected,
  open,
}: {
  tasks: SkillTask[];
  save: SaveTask;
  selected?: string;
  open: (id?: string) => void;
}) {
  const columns = useMemo<ColumnDef<SkillTask>[]>(
    () => [
      {
        id: "task",
        header: "任务 / 来源",
        cell: ({ row: { original: t } }) => (
          <div className="max-w-64 space-y-1">
            <p className="truncate font-medium" title={t.sessionTitle}>
              {t.sessionTitle}
            </p>
            <p className="text-label text-fg-muted">
              {agentName(t.agent)} · {formatDateTime(t.occurredAt)}
            </p>
          </div>
        ),
      },
      {
        id: "skills",
        header: "涉及的 Skill",
        cell: ({ row: { original: t } }) => (
          <div className="max-w-48">
            <p
              className="truncate"
              title={t.processes.map((p) => p.name).join("、")}
            >
              {t.processes.map((p) => p.name).join("、")}
            </p>
            <p className="text-label text-fg-muted">
              {t.skillCount > 1
                ? "同轮 " + t.skillCount + " 个 Skill"
                : t.processes[0]?.observed
                  ? "仅观测到指令"
                  : "显式调用"}
            </p>
          </div>
        ),
      },
      {
        id: "delivery",
        header: "关联成果",
        cell: ({ row: { original: t } }) => (
          <div className="space-y-1">
            <p>
              {[t.replyId && "回复", t.fileCount && t.fileCount + " 个文件"]
                .filter(Boolean)
                .join(" · ")}
            </p>
            {t.files.length > 0 && (
              <p
                className="max-w-44 truncate text-label text-fg-muted"
                title={t.files[0].path}
              >
                {t.files[0].path.split(/[\\/]/).pop()}
                {t.fileCount && t.fileCount > 1 ? " 等" : ""}
              </p>
            )}
          </div>
        ),
      },
      {
        id: "rating",
        header: "对本次成果满意吗？",
        cell: ({ row }) => (
          <TaskVote
            key={row.original.targetId}
            task={row.original}
            save={save}
          />
        ),
      },
    ],
    [save],
  );
  const { table } = useDataTable({
    data: tasks,
    columns,
    manualPagination: true,
    enableSorting: false,
  });
  const task = tasks.find((t) => t.targetId === selected);
  return (
    <>
      <DataTable
        table={table}
        showPagination={false}
        onRowActivate={(row) => open(row.original.targetId)}
      />
      {task && (
        <TaskDialog
          key={task.targetId}
          task={task}
          save={save}
          close={() => open()}
        />
      )}
    </>
  );
}
