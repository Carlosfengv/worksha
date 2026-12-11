import { useMemo, useState } from "react";
import type { ColumnDef } from "@tanstack/react-table";
import { Button } from "@/components/ui/button";
import { Checkbox } from "@/components/ui/checkbox";
import { DataTable, useDataTable } from "@/shared/ui/data-table";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import { useSharedRead } from "@/shared/hooks/use-shared-read";
import { useTablePagination } from "@/shared/hooks/use-table-pagination";
import { dataTablePagination } from "@/shared/ui/data-table-labels";
import { domainApi } from "@/features/domain/api";
import { domainDirectoryResource } from "@/features/domain/queries";
import { fullPluginsApi } from "./api";
import { SourceAccessControls } from "./source-access-controls";
import { useOnboardingPreview } from "./agent-onboarding-dialog";
import { OnboardingPathList } from "./onboarding-paths";
import { PackageFacts } from "./plugin-facts";
import {
  bundledSourceAgentHref,
  isGrokSource,
  matchesBundledSource,
  sourceCatalogEntries,
  sourcePluginName,
  type SourceCatalogEntry,
} from "./bundled-sources";
import {
  fullPluginDirectoryResource,
  pluginDirectoryResource,
} from "./queries";
import type {
  Review,
  StateAction,
} from "../../../contracts/plugins/sources/types";

const actions: Record<StateAction, string> = {
  enable: "启用此版本",
  disable: "停用",
  remove: "卸载此版本",
  rollback: "回退上一版本",
  "revoke-grants": "撤销资源授权",
  "revoke-publisher": "撤销发布者信任",
};
const columns: ColumnDef<SourceCatalogEntry>[] = [
  {
    id: "name",
    header: "完整只读来源",
    cell: ({ row }) => (
      <div className="max-w-64 whitespace-normal break-words">
        <p>{row.original.name}</p>
        <p className="text-label text-fg-muted">
          {row.original.manifest.version}
        </p>
      </div>
    ),
  },
  {
    id: "state",
    header: "状态",
    cell: ({ row }) => (
      <span>
        {row.original.runtimeActive
          ? "已启用"
          : row.original.enabled
            ? "待重新启用"
            : "已停用"}{" "}
        · {row.original.sourceAuthorized ? "来源已授权" : "来源未授权"}
      </span>
    ),
  },
];
export function FullPluginManager({
  selectedDigest,
  detailsOnly = false,
}: { selectedDigest?: string; detailsOnly?: boolean } = {}) {
  const resource = useSharedRead(fullPluginDirectoryResource);
  const [selected, setSelected] = useState<string | null>(
    selectedDigest ?? null,
  );
  const [review, setReview] = useState<Review | null>(null);
  const grokInstallPreview = useOnboardingPreview(
    { kind: "grok" },
    !!review && isGrokSource(review),
  );
  const [approve, setApprove] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [confirmation, setConfirmation] = useState<{
    digest: string;
    pluginId: string;
    name: string;
    action: StateAction;
  } | null>(null);
  const items = useMemo(
    () =>
      resource.error || !resource.data
        ? []
        : sourceCatalogEntries(resource.data.items).filter(
            ({ installed }) => detailsOnly || installed,
          ),
    [detailsOnly, resource.error, resource.data],
  );
  const current = items.find((p) => p.digest === selected);
  const systemSource = !!current && matchesBundledSource(current);
  const pagination = useTablePagination(items.length, 10);
  const { table } = useDataTable({
    data: items,
    columns,
    getRowId: (p) => p.digest,
    enableSorting: false,
    enableRowSelection: false,
    enableHiding: false,
    state: { pagination: pagination.value },
    onPaginationChange: pagination.onChange,
    autoResetPageIndex: false,
  });
  const run = async (operation: () => Promise<unknown>) => {
    if (busy) return;
    setBusy(true);
    setError(null);
    try {
      await operation();
      await Promise.all([
        resource.invalidate(),
        pluginDirectoryResource.invalidate(),
        domainDirectoryResource.invalidate(),
      ]);
    } catch (reason) {
      setError(reason instanceof Error ? reason.message : String(reason));
    } finally {
      setBusy(false);
    }
  };
  return (
    <section className="space-y-4" aria-label="插件数据管理">
      {!detailsOnly && (
        <div className="flex flex-wrap items-center justify-between gap-3">
          <p className="max-w-xl text-label text-fg-muted">
            选择已安装的插件以管理会话来源和授权。
          </p>
          <Button
            variant="tertiary"
            disabled={busy}
            onClick={() =>
              void run(async () => {
                setApprove(false);
                setReview(await fullPluginsApi.inspect());
              })
            }
          >
            选择插件包
          </Button>
        </div>
      )}
      {(error || resource.error) && (
        <p role="alert" className="break-words text-label text-fg-muted">
          {error ?? resource.error}
        </p>
      )}
      {!detailsOnly && (
        <DataTable
          table={table}
          isLoading={resource.loading && !resource.data}
          emptyMessage={resource.error ? "插件目录暂不可用" : "尚未安装插件"}
          aria-label="数据插件"
          onRowActivate={(row) => setSelected(row.original.digest)}
          activeRowId={selected}
          paginationProps={{ labels: dataTablePagination }}
        />
      )}
      {!detailsOnly && (
        <Button
          variant="tertiary"
          disabled={busy || resource.loading}
          onClick={() => void resource.invalidate()}
        >
          重新读取插件目录
        </Button>
      )}
      {current && (
        <article
          className={
            detailsOnly
              ? "space-y-3"
              : "space-y-3 rounded-xl border border-border p-4"
          }
          aria-label="插件数据详情"
        >
          <h3
            className={
              detailsOnly
                ? "truncate pe-8 text-body font-medium"
                : "text-title font-medium"
            }
            title={`${current.name} · ${current.manifest.version}`}
          >
            {current.name} · {current.manifest.version}
          </h3>
          <p className="break-all text-label text-fg-muted">
            发布者：{current.manifest.publisher}
            <br />
            公钥：{current.signingKey}
            <br />
            包摘要：{current.digest}
            <br />
            会话来源：{current.sourceLabel ?? "未授权"}
          </p>
          {detailsOnly && (
            <PackageFacts
              manifest={current.manifest}
              signingKey={current.signingKey}
            />
          )}
          <p className="text-label text-fg-muted">
            {current.freshness === "current"
              ? current.manifest.source?.refreshSeconds
                ? `已读取 · 每 ${current.manifest.source.refreshSeconds} 秒更新`
                : "已手动读取"
              : current.freshness === "failed"
                ? "读取失败，保留上一完整代次"
                : current.freshness === "stale"
                  ? "元数据已过期"
                  : "尚未读取"}
          </p>
          {current.problem && (
            <p role="alert" className="text-label text-fg-muted">
              {current.problem === "source_stalled"
                ? "来源暂未发布新数据，已有记录保留。"
                : "当前能力不可用，请核查授权、插件包或重新启用。"}
            </p>
          )}
          <div className="flex flex-wrap gap-2">
            {systemSource && (
              <Button variant="tertiary" asChild>
                <a href={bundledSourceAgentHref(current.manifest)}>
                  连接与观测
                </a>
              </Button>
            )}
            {(current.installed
              ? ([
                  current.runtimeActive ? "disable" : "enable",
                  "revoke-grants",
                  "rollback",
                  "remove",
                  "revoke-publisher",
                ] as const)
              : (["enable"] as const)
            )
              .filter((action) => action !== "enable" || !isGrokSource(current))
              .map((action) => (
                <Button
                  key={action}
                  variant="tertiary"
                  disabled={busy}
                  onClick={() =>
                    setConfirmation({
                      pluginId: current.manifest.id,
                      digest: current.digest,
                      name: current.name,
                      action,
                    })
                  }
                >
                  {actions[action]}
                </Button>
              ))}
          </div>
          {!systemSource && (
            <SourceAccessControls
              status={current}
              busy={busy}
              run={run}
              onConsentChanged={() => void resource.invalidate()}
            />
          )}
          {!isGrokSource(current) &&
            current.manifest.capabilities.includes("agent.connection@1") && (
              <p className="text-label text-fg-muted">
                模型连接需要另行授权。可在 Agents
                的「连接与观测」中预览和确认变更。
              </p>
            )}
        </article>
      )}
      <Dialog
        open={review !== null}
        onOpenChange={(open) => !open && !busy && setReview(null)}
      >
        <DialogContent>
          <DialogHeader>
            <DialogTitle>检查数据插件</DialogTitle>
            <DialogDescription>
              核对发布者公钥并确认本次安装的权限。
            </DialogDescription>
          </DialogHeader>
          {review && (
            <div className="max-h-96 space-y-3 overflow-y-auto">
              <p>
                {sourcePluginName(review)} · {review.manifest.version}
              </p>
              <p className="break-all text-label text-fg-muted">
                发布者：{review.manifest.publisher}
                <br />
                公钥：{review.signingKey}
                <br />
                摘要：{review.digest}
              </p>
              <p className="text-label">
                {isGrokSource(review)
                  ? "安装并授权后，LocalAgent 会读取 Grok CLI 的本机会话正文、统一展示并在重启后继续同步。选择 Provider 并确认预览后，LocalAgent 会更新 Grok 的默认模型。可随时撤销授权。"
                  : "授权后读取所选 JSONL，包括会话正文。项目、会话、响应、活动和 MCP 事实按声明能力接受核查。"}
              </p>
              {isGrokSource(review) && grokInstallPreview.preview && (
                <OnboardingPathList
                  preview={grokInstallPreview.preview}
                  loading={grokInstallPreview.loading}
                  error={grokInstallPreview.error}
                  onRecheck={() => void grokInstallPreview.reload()}
                  compact
                />
              )}
              {!isGrokSource(review) &&
                review.manifest.capabilities.includes("agent.connection@1") && (
                  <p className="text-label">
                    此包还声明了模型连接能力。启用连接桥接并单独授权后，可在
                    Agent 详情中确认默认模型变更。
                  </p>
                )}
              {!review.trustedPublisher && (
                <label className="flex items-start gap-2 text-label">
                  <Checkbox
                    checked={approve}
                    disabled={busy}
                    onCheckedChange={(v) => setApprove(v === true)}
                  />
                  我已核对并信任此发布者公钥
                </label>
              )}
            </div>
          )}
          <DialogFooter>
            <Button
              variant="tertiary"
              disabled={busy}
              onClick={() => setReview(null)}
            >
              取消
            </Button>
            <Button
              disabled={
                busy || !review || (!review.trustedPublisher && !approve)
              }
              onClick={() =>
                void run(async () => {
                  if (!review) return;
                  const installed = await fullPluginsApi.install({
                    packageRef: review.packageRef,
                    digest: review.digest,
                    approvePublisher: approve,
                    expectedSigningKey: review.signingKey,
                  });
                  setSelected(installed.digest);
                  setReview(null);
                  if (isGrokSource(installed)) {
                    try {
                      await domainApi.connectGrok({
                        pluginId: installed.manifest.id,
                        digest: installed.digest,
                      });
                    } catch (reason) {
                      await Promise.all([
                        resource.invalidate(),
                        pluginDirectoryResource.invalidate(),
                        domainDirectoryResource.invalidate(),
                      ]);
                      throw reason;
                    }
                  }
                })
              }
            >
              {review && isGrokSource(review)
                ? "安装并授权接入"
                : "安装数据插件"}
            </Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>
      <Dialog
        open={confirmation !== null}
        onOpenChange={(open) => !open && !busy && setConfirmation(null)}
      >
        <DialogContent>
          <DialogHeader>
            <DialogTitle>
              {confirmation
                ? `确认${actions[confirmation.action]}「${confirmation.name}」`
                : "确认操作"}
            </DialogTitle>
            <DialogDescription>
              启用只进行无资源预检。停用、回退或撤权会使统一查询失效；卸载仅删除受管插件副本，保留所选原文件。撤销发布者信任同时影响该发布者的其他插件。
            </DialogDescription>
          </DialogHeader>
          <DialogFooter>
            <Button
              variant="tertiary"
              disabled={busy}
              onClick={() => setConfirmation(null)}
            >
              取消
            </Button>
            <Button
              disabled={busy || !confirmation}
              onClick={() =>
                void run(async () => {
                  if (!confirmation) return;
                  await fullPluginsApi.change({
                    package: {
                      pluginId: confirmation.pluginId,
                      digest: confirmation.digest,
                    },
                    action: confirmation.action,
                  });
                  setConfirmation(null);
                })
              }
            >
              确认操作
            </Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>
    </section>
  );
}
