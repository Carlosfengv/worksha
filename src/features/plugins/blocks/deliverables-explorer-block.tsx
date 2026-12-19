import { useMemo, useState, type Dispatch, type SetStateAction } from "react";
import { Alert, AlertDescription, AlertTitle } from "@/components/ui/alert";
import { Button } from "@/components/ui/button";
import { Checkbox } from "@/components/ui/checkbox";
import { Input } from "@/components/ui/input";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
} from "@/components/ui/select";
import { TabItem, Tabs, TabsList } from "@/components/ui/tabs";
import { useIcon } from "@/lib/icon-context";
import { DataTable, useDataTable } from "@/shared/ui/data-table";
import { formatDateTime } from "@/shared/lib/date-time";
import type {
  DeliverableFileCategory,
  DeliverablesSnapshot,
  PlatformContribution,
  PlatformSlotView,
  PlatformViewDef,
  SourceWriteReport,
} from "../../../../contracts/plugins/platform/types";
import { platformPluginsApi } from "../api";
import { refreshPlatformDirectory } from "../platform-directory";
import { DeliverablesTree } from "./deliverables-tree";
import {
  ClassificationContext,
  matchedPurpose,
  PurposeFilters,
  type Scope,
} from "./deliverables-purpose";
import type { GitRequest } from "./deliverables-git";

export type DeliverablesFilterState = {
  purpose?: Scope;
  days: number;
  agent: string;
  arrangement: "outcome" | "directory" | "file";
  category: "all" | "project" | DeliverableFileCategory;
  query: string;
  onlyExisting: boolean;
};

export function deliveryFilters(filter: DeliverablesFilterState) {
  return {
    ...filter,
    purpose:
      filter.purpose ??
      (filter.arrangement === "outcome" && !filter.query ? "main" : "all"),
  };
}

const categories: Record<DeliverablesFilterState["category"], string> = {
  all: "全部类型",
  project: "代码项目",
  document: "文档",
  data: "表格与数据",
  presentation: "演示文稿",
  media: "图片与设计",
  "audio-video": "音视频",
  code: "代码文件",
  config: "配置",
  archive: "压缩与归档",
  other: "其他",
};

function SourceReports({ reports }: { reports: SourceWriteReport[] }) {
  const columns = useMemo(
    () => [
      {
        id: "path",
        header: "来源声明的路径",
        accessorFn: (r: SourceWriteReport) => r.path,
      },
      {
        id: "agent",
        header: "客户端",
        accessorFn: (r: SourceWriteReport) => r.agentLabel,
      },
      {
        id: "disk",
        header: "本机核验",
        accessorFn: (r: SourceWriteReport) =>
          r.diskState === "exists"
            ? "存在"
            : r.diskState === "missing"
              ? "已缺失"
              : "未核验",
      },
      {
        id: "time",
        header: "写入时间",
        accessorFn: (r: SourceWriteReport) =>
          r.occurredAt ? formatDateTime(r.occurredAt) : "未知",
      },
      {
        id: "session",
        header: "关联会话",
        cell: ({ row }: { row: { original: SourceWriteReport } }) => {
          const report = row.original;
          return (
            <Button asChild size="sm" variant="tertiary">
              <a
                href={`#/sessions/${encodeURIComponent(report.sessionId)}?scope=unified&source=${encodeURIComponent(report.sourceId)}`}
              >
                {report.title || "查看会话"}
              </a>
            </Button>
          );
        },
      },
    ],
    [],
  );
  const { table } = useDataTable<SourceWriteReport>({
    data: reports,
    columns,
    manualPagination: true,
    enableSorting: false,
  });
  return (
    <DataTable
      table={table}
      showPagination={false}
      emptyMessage="暂无来源报告"
    />
  );
}

export function DeliverablesExplorerBlock({
  plugin,
  view,
  deliverables,
  grantRevision,
  filter,
  onChangeFilter,
  onRefresh,
  nextCursor,
  loadPage,
  expansion,
  onExpansion,
}: {
  plugin: PlatformContribution;
  view: PlatformViewDef;
  deliverables: DeliverablesSnapshot;
  grantRevision: string;
  filter: DeliverablesFilterState;
  onChangeFilter: (next: DeliverablesFilterState) => void;
  onRefresh: () => Promise<void>;
  nextCursor?: string | null;
  loadPage: (
    cursor?: string,
    gitDetail?: GitRequest & { revision: string },
  ) => Promise<PlatformSlotView>;
  expansion: Record<string, boolean>;
  onExpansion: Dispatch<SetStateAction<Record<string, boolean>>>;
}) {
  const Refresh = useIcon("rotate-ccw");
  const [busy, setBusy] = useState<string>();
  const [error, setError] = useState<string>();
  const [stale, setStale] = useState(false);
  const [query, setQuery] = useState(filter.query);
  const [nodes, setNodes] = useState(() => deliverables.nodes ?? []);
  const [reports, setReports] = useState(
    () => deliverables.sourceReports ?? [],
  );
  const [next, setNext] = useState(nextCursor);
  const [searchExpansion, setSearchExpansion] = useState<
    Record<string, boolean>
  >({});
  const { stats, availableAgents = [] } = deliverables;
  const issues = (deliverables.issues ?? []).filter(
    (message) =>
      deliverables.coverage !== "partial" ||
      message !== "部分来源未就绪或索引不完整",
  );
  const { inventory } = stats;
  const fields = deliveryFilters(filter);
  const matched =
    filter.query && inventory && matchedPurpose(inventory, fields.purpose);
  const files = useMemo(
    () => nodes.flatMap((node) => (node.file ? [node.file] : [])),
    [nodes],
  );
  const hasDirectory = plugin.directoryGrants.includes("deliverable-project");
  const partial = deliverables.coverage === "partial";
  const apply = (change: Partial<DeliverablesFilterState>) =>
    onChangeFilter({ ...filter, ...change });
  const identity = { pluginId: plugin.pluginId, digest: plugin.digest };
  async function run(key: string, work: () => Promise<void>) {
    if (busy) return;
    setBusy(key);
    setError(undefined);
    try {
      await work();
    } catch (reason) {
      setError(reason instanceof Error ? reason.message : "操作失败，请重试");
    } finally {
      setBusy(undefined);
    }
  }
  function more(cursor: string, parent?: string) {
    void run(cursor, async () => {
      try {
        const page = await loadPage(cursor);
        const additions = page.deliverables;
        if (page.grantRevision !== grantRevision || !additions?.nodes)
          throw Error("需要重新读取交付物");
        const batch = additions.nodes;
        setNodes((previous) => [
          ...previous.map((node) =>
            node.id === parent
              ? { ...node, childrenCursor: page.nextCursor }
              : node,
          ),
          ...batch,
        ]);
        if (!parent) {
          setNext(page.nextCursor);
          setReports((previous) =>
            previous.concat(additions.sourceReports ?? []),
          );
        }
      } catch {
        setStale(true);
      }
    });
  }
  if (stale)
    return (
      <Alert status="warning">
        <AlertTitle>无法继续读取交付物</AlertTitle>
        <AlertDescription>
          数据或授权可能已变化。
          <Button
            size="sm"
            variant="secondary"
            onClick={() => void onRefresh()}
          >
            重新读取
          </Button>
        </AlertDescription>
      </Alert>
    );
  const units =
    filter.arrangement === "file"
      ? "个文件"
      : filter.arrangement === "directory"
        ? "个顶层项目或文件"
        : "个分组";
  const grouped = filter.arrangement !== "file";
  return (
    <section aria-label={view.title} className="min-w-0 space-y-3">
      <div className="flex flex-wrap items-center gap-2">
        <Tabs
          variant="segment"
          value={filter.arrangement}
          onValueChange={(value) => {
            if (
              value === "outcome" ||
              value === "directory" ||
              value === "file"
            )
              apply({ arrangement: value, purpose: undefined });
          }}
        >
          <TabsList aria-label="交付物排列方式">
            <TabItem value="outcome" label="按成果" />
            <TabItem value="directory" label="按目录" />
            <TabItem value="file" label="按文件" />
          </TabsList>
        </Tabs>
        <form
          className="flex min-w-56 flex-1 items-center gap-1.5"
          onSubmit={(event) => {
            event.preventDefault();
            apply({ query: query.trim(), purpose: undefined });
          }}
        >
          <Input
            aria-label="搜索交付物"
            placeholder="搜索文件、路径或会话"
            maxLength={128}
            value={query}
            onChange={(e) => setQuery(e.target.value)}
            onKeyDown={(e) => {
              if (e.key === "Escape") {
                setQuery("");
                if (filter.query) apply({ query: "", purpose: undefined });
              }
            }}
          />
          {filter.query && (
            <Button
              size="sm"
              variant="tertiary"
              onClick={() => apply({ query: "", purpose: undefined })}
              type="button"
            >
              清除
            </Button>
          )}
          <Button size="sm" variant="secondary" type="submit">
            搜索
          </Button>
        </form>
        <Button
          size="sm"
          variant="tertiary"
          leadingIcon={Refresh}
          loading={busy === "refresh"}
          disabled={!!busy}
          onClick={() =>
            void run("refresh", async () => {
              await platformPluginsApi.manage({
                ...identity,
                expectedGrantRevision: grantRevision,
                operation: { kind: "refresh-deliverables" },
              });
              await onRefresh();
            })
          }
        >
          刷新
        </Button>
      </div>
      <div className="flex flex-wrap items-center gap-2">
        <Select
          size="sm"
          value={filter.category}
          onValueChange={(value) => {
            if (Object.hasOwn(categories, value))
              apply({ category: value as DeliverablesFilterState["category"] });
          }}
        >
          <SelectTrigger aria-label="交付物类型" contentSized />
          <SelectContent>
            {Object.entries(categories).map(([id, label]) => (
              <SelectItem key={id} value={id}>
                {label}
              </SelectItem>
            ))}
          </SelectContent>
        </Select>
        <Select
          size="sm"
          value={String(filter.days)}
          onValueChange={(value) => {
            if (value) apply({ days: Number(value) });
          }}
        >
          <SelectTrigger aria-label="时间范围" contentSized />
          <SelectContent>
            {[1, 7, 30, 0].map((d) => (
              <SelectItem key={d} value={String(d)}>
                {d === 0 ? "全部时间" : d === 1 ? "今天" : `近 ${d} 天`}
              </SelectItem>
            ))}
          </SelectContent>
        </Select>
        <Select
          size="sm"
          value={filter.agent}
          onValueChange={(agent) => {
            if (agent) apply({ agent });
          }}
        >
          <SelectTrigger
            aria-label="Agent 来源"
            contentSized
            wrapperClassName="max-w-48"
          />
          <SelectContent>
            <SelectItem value="all">全部 Agent</SelectItem>
            {filter.agent !== "all" &&
              !availableAgents.some((a) => a.id === filter.agent) && (
                <SelectItem value={filter.agent}>所选来源当前不可用</SelectItem>
              )}
            {availableAgents.map((a) => (
              <SelectItem key={a.id} value={a.id}>
                {a.label}
              </SelectItem>
            ))}
          </SelectContent>
        </Select>
        <label
          className="flex items-center gap-1.5 text-label text-fg-muted"
          title={hasDirectory ? "仅包含已核验存在的文件" : "选择核验目录后可用"}
        >
          <Checkbox
            disabled={!hasDirectory}
            checked={filter.onlyExisting}
            onCheckedChange={(checked) =>
              apply({ onlyExisting: checked === true })
            }
          />
          仅看本机存在
        </label>
        <Button
          size="sm"
          variant="tertiary"
          className="ml-auto"
          disabled={!!busy}
          onClick={() =>
            void run("grant", async () => {
              await platformPluginsApi.chooseDirectory({
                ...identity,
                purpose: "deliverable-project",
              });
            })
          }
        >
          {hasDirectory ? "更换核验目录" : "选择核验目录"}
        </Button>
      </div>
      {inventory && !(partial && !inventory.pathCount) && (
        <PurposeFilters
          scope={fields.purpose}
          inventory={inventory}
          select={(purpose) => apply({ purpose })}
        />
      )}
      <div
        className="flex flex-wrap items-center justify-between gap-1 text-label text-fg-muted"
        role="status"
      >
        <span>
          {partial && !stats.totalFilesTouched && !inventory?.pathCount ? (
            "来源或索引尚未完整，暂时无法确认结果"
          ) : (
            <>
              {partial && (
                <span
                  className="text-fg-warning"
                  title="部分来源尚未就绪或索引不完整，可稍后刷新"
                >
                  已读取部分数据 ·{" "}
                </span>
              )}
              {matched ? (
                <>
                  {matched}
                  {grouped && ` · ${stats.totalDeliverables} ${units}`}
                </>
              ) : (
                <>
                  {filter.query ? "匹配 " : ""}
                  {stats.totalDeliverables} {units}
                  {grouped ? ` · ${stats.totalFilesTouched} 个文件` : ""}
                </>
              )}{" "}
              · {deliverables.writeCount ?? "未知"} 次确认写入
              {filter.arrangement === "outcome" &&
                stats.gitCommitCount > 0 &&
                ` · ${stats.gitCommitCount} 条相关提交`}
              {inventory &&
                (inventory.pathCount !== stats.totalFilesTouched ||
                  inventory.writeCount !== deliverables.writeCount) &&
                `（全部用途共 ${inventory.pathCount} 个路径 · ${inventory.writeCount} 次写入）`}
            </>
          )}
        </span>
        <span>更新于 {formatDateTime(deliverables.asOf)}</span>
      </div>
      {issues.length > 0 && (
        <p className="break-words text-label text-fg-warning">
          {issues.join("。")}
        </p>
      )}
      {error && (
        <Alert status="warning" role="alert">
          <AlertTitle>操作未完成</AlertTitle>
          <AlertDescription>{error}</AlertDescription>
        </Alert>
      )}
      <ClassificationContext.Provider
        value={{
          files,
          busy: !!busy,
          showDeliveries: (path) =>
            apply({
              arrangement: "file",
              query: path + "/",
              purpose: "delivery",
            }),
          change: (targetId, choice) =>
            void run("classify", async () => {
              await platformPluginsApi.manage({
                ...identity,
                expectedGrantRevision: grantRevision,
                operation: {
                  kind: "set-deliverable",
                  expectedEpoch: plugin.epoch,
                  targetId,
                  choice,
                  filter: fields,
                },
              });
              await Promise.all([onRefresh(), refreshPlatformDirectory()]);
            }),
        }}
      >
        {inventory && !nodes.length && inventory.pathCount > 0 ? (
          <p role="status" className="text-body text-fg-muted">
            {fields.purpose === "main" && inventory.purposes.pending
              ? "有文件待核验，可在「待核验」查看原因或手动标记为交付。"
              : fields.purpose === "main" && inventory.purposes.process
                ? "当前只找到过程文件或历史记录，切换用途即可查看。"
                : "当前用途下没有文件，可切换到「全部文件」查看其他记录。"}
          </p>
        ) : (
          <DeliverablesTree
            nodes={nodes}
            outcome={filter.arrangement === "outcome"}
            readGit={async (request) => {
              const page = await loadPage(undefined, {
                ...request,
                revision: grantRevision,
              });
              if (
                page.grantRevision !== grantRevision ||
                !page.deliverables?.gitDetail
              )
                throw Error("授权已变化，请刷新");
              return page.deliverables.gitDetail;
            }}
            onMore={more}
            busy={busy}
            expansion={filter.query ? searchExpansion : expansion}
            onExpansion={filter.query ? setSearchExpansion : onExpansion}
            search={!!filter.query}
            flat={!grouped}
            partial={partial}
          />
        )}
      </ClassificationContext.Provider>
      {reports.length > 0 && (
        <section aria-label="来源报告" className="space-y-2">
          <h3 className="text-body font-medium">
            来源报告（{reports.length}）
          </h3>
          <p className="text-label text-fg-muted">
            以下写入仅由来源声明，未计入已确认的成果。
          </p>
          <SourceReports reports={reports} />
        </section>
      )}
      {deliverables.nodes && next && (
        <Button
          size="sm"
          variant="secondary"
          disabled={!!busy}
          loading={busy === next}
          onClick={() => more(next)}
        >
          加载更多结果
        </Button>
      )}
    </section>
  );
}
