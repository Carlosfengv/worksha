import { useState, useMemo, useCallback } from "react";
import type { ColumnDef } from "@tanstack/react-table";
import { useTablePagination } from "@/shared/hooks/use-table-pagination";
import { Button } from "@/components/ui/button";
import { Checkbox } from "@/components/ui/checkbox";
import { Input } from "@/components/ui/input";
import { Textarea } from "@/components/ui/textarea";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
} from "@/components/ui/select";
import { DataTable, useDataTable } from "@/shared/ui/data-table";
import { dataTablePagination } from "@/shared/ui/data-table-labels";
import { formatDateTime as date } from "@/shared/lib/date-time";
import { usePollingResource } from "@/shared/hooks/use-polling-resource";
import { useAgentDirectory } from "@/shared/hooks/use-agent-directory";
import { memoryApi } from "./api";
import {
  labels,
  type Kind,
  type Detail,
  type Source,
  type Entry,
  type Draft,
  type Preview,
} from "./types";

type Props = {
  scope: string;
  sources: Source[];
  previous?: Detail;
  projectId?: string;
  busy: boolean;
  save: (draft: Draft) => void;
};

export function Editor(props: Props) {
  const [selected, setSelected] = useState(props.sources);
  const [title, setTitle] = useState(props.previous?.task.title);
  const [draft, setDraft] = useState(
    () => new Map((props.previous?.task.entries ?? []).map((e) => [e.key, e])),
  );
  const [review, setReview] = useState(
    Boolean(props.previous) || props.sources.length === 1,
  );
  const ids = useMemo(() => selected.map((s) => s.id), [selected]);
  const fetch = useCallback(
    () => memoryApi.preview(props.scope, ids),
    [props.scope, ids],
  );
  const preview = usePollingResource(JSON.stringify(ids), fetch, review, 0);
  if (review)
    return (
      <>
        <Button
          variant="secondary"
          disabled={props.busy}
          onClick={() => setReview(false)}
        >
          重新选会话
        </Button>
        {preview.error ? (
          <p role="alert">{preview.error}</p>
        ) : preview.data ? (
          <Review
            {...props}
            sources={selected}
            preview={preview.data.data}
            title={title ?? ""}
            setTitle={setTitle}
            draft={draft}
            setDraft={setDraft}
          />
        ) : (
          <p role="status">正在本机整理所选会话…</p>
        )}
      </>
    );
  return (
    <Picker
      scope={props.scope}
      project={props.previous?.sources[0]?.projectId ?? props.projectId}
      selected={selected}
      select={(items) => {
        if (items.length === 0 && !props.previous) {
          setTitle(undefined);
          setDraft(new Map());
        }
        setSelected(items);
      }}
      review={() => setReview(true)}
    />
  );
}

function Picker({
  scope,
  project,
  selected,
  select,
  review,
}: {
  scope: string;
  project?: string;
  selected: Source[];
  select: (items: Source[]) => void;
  review: () => void;
}) {
  const [search, setSearch] = useState("");
  const { sourceName } = useAgentDirectory();
  const projectId = project ?? selected[0]?.projectId;
  const [page, setPage] = useState({ pageSize: 10, pageIndex: 0 });
  const load = useCallback(
    () => memoryApi.sources(search, projectId, undefined, scope, page),
    [search, projectId, scope, page],
  );
  const { data, error, loading } = usePollingResource(
    JSON.stringify([search, projectId, page]),
    load,
    true,
    0,
  );
  const items = useMemo(() => data?.data.items ?? [], [data]);
  const toggle = useCallback(
    (s: Source) => {
      if (
        !project &&
        (selected.length === 0 ||
          (selected.length === 1 && selected[0].id === s.id))
      )
        setPage((p) => ({ ...p, pageIndex: 0 }));
      if (selected.some((item) => item.id === s.id))
        select(selected.filter((item) => item.id !== s.id));
      else if (selected.length < 8) select([...selected, s]);
    },
    [project, selected, select],
  );
  const cols = useMemo<ColumnDef<Source>[]>(
    () => [
      {
        // Selection spans server pages. Only the task header knows the full count.
        id: "includeSession",
        header: "选择",
        cell: ({ row: { original: s } }) => {
          const chosen = selected.some((item) => item.id === s.id);
          return (
            <Checkbox
              checked={chosen}
              disabled={!chosen && selected.length >= 8}
              aria-label={`选择 ${s.title}`}
              onClick={(e) => e.stopPropagation()}
              onCheckedChange={() => toggle(s)}
            />
          );
        },
      },
      {
        id: "title",
        header: "会话",
        cell: ({ row: { original: s } }) => (
          <span className="block max-w-96 truncate">
            {s.title || "未命名会话"}
          </span>
        ),
      },
      {
        id: "agent",
        header: "来源",
        cell: ({ row: { original: s } }) => sourceName(s.agent),
      },
      { accessorKey: "project", header: "项目" },
      {
        id: "time",
        header: "最近活动",
        cell: ({ row: { original: s } }) => date(s.updatedAt),
      },
    ],
    [sourceName, selected, toggle],
  );
  const { table } = useDataTable({
    data: items,
    columns: cols,
    enableSorting: false,
    getRowId: (s) => s.id,
    enableRowSelection: false,
    manualPagination: true,
    rowCount: data?.data.total ?? 0,
    state: { pagination: page },
    onPaginationChange: setPage,
  });
  return (
    <>
      <div className="flex flex-wrap items-center justify-between gap-3">
        <h2 className="text-title font-medium">
          {selected[0]?.project ?? "选择会话"} · 已选 {selected.length} / 8
        </h2>
        <Button
          onClick={review}
          disabled={!selected.length || !!error || loading}
        >
          选择要记住的内容
        </Button>
      </div>
      <p className="text-body text-fg-muted">
        可选同一项目的多个会话。仅在本机读取。
      </p>
      {selected.length > 0 && (
        <div className="flex flex-wrap gap-2">
          {selected.map((s) => (
            <Button
              key={s.id}
              size="sm"
              variant="secondary"
              onClick={() => toggle(s)}
              aria-label={`移除 ${s.title}`}
            >
              {sourceName(s.agent)} · {s.title.slice(0, 14)} ×
            </Button>
          ))}
        </div>
      )}
      <Input
        aria-label="搜索可整理的会话"
        placeholder="搜索会话标题、项目或 Agent"
        value={search}
        onChange={(e) => {
          setPage((p) => ({ ...p, pageIndex: 0 }));
          setSearch(e.target.value);
        }}
      />
      {error ? (
        <p role="alert">{error}</p>
      ) : (
        <>
          {data && (
            <p className="text-label text-fg-muted">
              匹配 {data.data.total} 项。
              {data.data.coverage === "partial"
                ? " 部分来源仍在索引或不可读。"
                : ""}
            </p>
          )}
          <DataTable
            table={table}
            role="region"
            aria-label="会话来源"
            onRowActivate={(row) => toggle(row.original)}
            isLoading={loading && !data}
            loadingMessage="正在核对会话…"
            emptyMessage="暂时没有匹配的可用项目会话，请检查来源授权和项目归属。"
            paginationProps={{ labels: dataTablePagination }}
          />
        </>
      )}
    </>
  );
}

function Review({
  previous,
  sources,
  busy,
  save,
  preview,
  draft,
  setDraft,
  title,
  setTitle,
}: Props & {
  preview: Preview;
  draft: Map<string, Entry>;
  setDraft: React.Dispatch<React.SetStateAction<Map<string, Entry>>>;
  title: string;
  setTitle: (s: string) => void;
}) {
  const { sourceName } = useAgentDirectory();
  const [id] = useState(() => previous?.task.id ?? crypto.randomUUID());
  type ReviewRow = Entry & { edit?: Entry };
  const [filter, setFilter] = useState(Boolean(previous?.task.topic));
  const entries = useMemo(() => {
    // A verified historical citation can lie outside the rolling preview.
    // Saving still reopens the original messages and validates every key.
    if (!previous?.task.topic || !previous.handoff) return preview.candidates;
    const keys = new Set(preview.candidates.map((c) => c.key));
    const selectedIds = new Set(sources.map((s) => s.id));
    return [
      ...previous.task.entries.filter(
        (e) => !keys.has(e.key) && selectedIds.has(e.sessionId),
      ),
      ...preview.candidates,
    ];
  }, [previous, preview.candidates, sources]);
  const lost = (previous?.task.entries ?? []).filter(
    (e) => !entries.some((c) => c.key === e.key),
  );
  const selected = entries.filter((e) => draft.has(e.key));
  const items = useMemo(
    () =>
      (filter ? entries.filter((e) => draft.has(e.key)) : entries).map((e) => ({
        ...e,
        edit: draft.get(e.key),
      })),
    [entries, draft, filter],
  );
  const pagination = useTablePagination(items.length, 5);
  const columns = useMemo<ColumnDef<ReviewRow>[]>(() => {
    function update(key: string, value?: Entry) {
      setDraft((old) => {
        const next = new Map(old);
        if (value) next.set(key, value);
        else next.delete(key);
        return next;
      });
    }
    return [
      {
        id: "keep",
        header: "保留",
        cell: ({ row: { original: c } }) => (
          <Checkbox
            aria-label={`保留 ${c.text.slice(0, 30)}`}
            checked={Boolean(c.edit)}
            disabled={busy}
            onCheckedChange={(v) => update(c.key, v === true ? c : undefined)}
          />
        ),
      },
      {
        id: "type",
        header: "分类",
        cell: ({ row: { original: c } }) => {
          const edit = c.edit;
          return (
            <div className="space-y-1">
              <Select
                value={edit?.kind ?? c.kind}
                disabled={!edit || busy || c.author !== "用户"}
                onValueChange={(v) => {
                  if (edit && v && Object.hasOwn(labels, v))
                    update(c.key, { ...edit, kind: v as Kind });
                }}
              >
                <SelectTrigger
                  aria-label="记忆分类"
                  placeholder={labels[c.kind]}
                />
                <SelectContent>
                  {Object.entries(labels)
                    .filter(([key]) =>
                      c.author === "用户"
                        ? !["failure", "report"].includes(key)
                        : key === c.kind,
                    )
                    .map(([kind, text]) => (
                      <SelectItem key={kind} value={kind}>
                        {text}
                      </SelectItem>
                    ))}
                </SelectContent>
              </Select>
              <p className="text-label text-fg-muted">
                {c.author} ·{" "}
                {sourceName(
                  sources.find((s) => s.id === c.sessionId)?.agent ?? "",
                )}
              </p>
            </div>
          );
        },
      },
      {
        id: "text",
        header: "内容",
        cell: ({ row: { original: c } }) => {
          const edit = c.edit;
          return (
            <div className="min-w-64 max-w-xl space-y-2 whitespace-normal break-words">
              {edit ? (
                <Textarea
                  aria-label="核对记忆内容"
                  disabled={busy}
                  rows={3}
                  maxLength={480}
                  value={edit.text}
                  onChange={(e) =>
                    update(c.key, { ...edit, text: e.target.value })
                  }
                />
              ) : (
                c.text
              )}
              <a
                className="text-label text-fg-muted underline"
                href={`#/sessions/${encodeURIComponent(c.sessionId)}?anchor=${encodeURIComponent(c.eventId)}`}
              >
                {date(c.at)} · 查看原文{c.truncated ? " · 摘录已截断" : ""}
              </a>
            </div>
          );
        },
      },
    ];
  }, [busy, setDraft, sourceName, sources]);
  const { table } = useDataTable({
    data: items,
    columns,
    getRowId: (e) => e.key,
    enableRowSelection: false,
    enableSorting: false,
    autoResetPageIndex: false,
    state: { pagination: pagination.value },
    onPaginationChange: pagination.onChange,
  });
  return (
    <>
      <div className="flex flex-wrap items-center justify-between gap-2">
        <h2 className="text-title font-medium">
          保存记忆 · 已选 {selected.length} / 32 条
        </h2>
        <div className="flex items-center gap-2">
          <Button
            variant="tertiary"
            aria-pressed={filter}
            onClick={() => setFilter(!filter)}
          >
            {filter ? "显示全部" : "仅看已选"}
          </Button>
          <Button
            disabled={
              busy ||
              !title.trim() ||
              !selected.length ||
              selected.length > 32 ||
              selected.some((e) => !draft.get(e.key)?.text.trim())
            }
            onClick={() =>
              save({
                id,
                revision: previous?.task.revision ?? 0,
                replaces: previous?.previous
                  ? {
                      id: previous.previous.id,
                      revision: previous.previous.revision,
                    }
                  : undefined,
                title,
                sessionIds: sources.map((s) => s.id),
                entries: selected.map((c) => {
                  const { key, kind, text } = draft.get(c.key)!;
                  return { key, kind, text };
                }),
              })
            }
          >
            {previous?.previous ? "保存并替换原决定" : "确认保存"}
          </Button>
        </div>
      </div>
      {previous?.previous && (
        <p role="status" className="text-body text-fg-muted">
          保存后会撤销「{previous.previous.title}」的原决定及旧分享。原内容为{" "}
          {previous.previous.text.join(" · ")}
        </p>
      )}
      <Input
        aria-label="任务标题"
        placeholder="为这项任务命名"
        value={title}
        disabled={busy}
        maxLength={100}
        onChange={(e) => setTitle(e.target.value)}
      />
      <p className="text-body text-fg-muted">
        {previous
          ? "取消勾选会移除原有内容。"
          : "勾选要保存的内容，可直接修改。"}
        保存前请核实进度并移除敏感信息。
      </p>
      {preview.partial && (
        <p role="status">
          部分会话或摘录有省略，请查看原文。每个会话最多显示 40 条。
        </p>
      )}
      {lost.length > 0 && (
        <p role="alert">
          有 {lost.length} 条旧记忆不在所选会话或可核对范围内，保存后将移除。
        </p>
      )}
      <DataTable
        table={table}
        role="region"
        aria-label="候选记忆"
        emptyMessage={
          filter ? "尚未选择记忆" : "这批会话中没有可用的提问或回复。"
        }
        paginationProps={{ labels: dataTablePagination }}
      />
    </>
  );
}
