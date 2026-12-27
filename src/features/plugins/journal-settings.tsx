import { useCallback, useState } from "react";
import { Alert, AlertDescription } from "@/components/ui/alert";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Checkbox } from "@/components/ui/checkbox";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import { usePollingResource } from "@/shared/hooks/use-polling-resource";
import type {
  JournalCadence,
  JournalStatus,
  PlatformContribution,
  PlatformManagement,
} from "../../../contracts/plugins/platform/types";
import { platformPluginsApi } from "./api";
import { JournalSchedules } from "./journal-schedules";

type JournalSnapshot = {
  journal: JournalStatus;
  grantRevision: string;
  refresh: (revision?: string) => Promise<void>;
};

export function JournalSettings({
  plugin,
  snapshot,
  onClose,
}: {
  plugin: PlatformContribution;
  snapshot?: JournalSnapshot;
  onClose: () => void;
}) {
  const { pluginId, digest, epoch, grantRevision } = plugin;
  // The plugin center has only a count and storage summary. Fetch the live
  // review on demand and never treat a catalog summary as an authorization.
  const viewId = Object.entries(plugin.definition?.views ?? {}).find(
    ([, view]) => view.kind === "markdown-tree",
  )?.[0];
  const load = useCallback(async () => {
    if (!viewId) throw Error("插件未声明笔记视图。");
    const slot = await platformPluginsApi.query({
      pluginId,
      digest,
      slotOrViewId: viewId,
    });
    if (!slot.journal || slot.epoch !== epoch)
      throw Error("笔记状态已变化，请重新打开设置。");
    return { journal: slot.journal, grantRevision: slot.grantRevision };
  }, [pluginId, digest, epoch, viewId]);
  const resource = usePollingResource(
    `journal-settings:${digest}:${epoch}:${grantRevision}`,
    load,
    !snapshot && plugin.enabled,
    8000,
  );
  const current = snapshot ?? resource.data;
  return (
    <Dialog
      open
      onOpenChange={(open) => {
        if (!open) onClose();
      }}
    >
      <DialogContent size="lg" className="max-h-[85vh] overflow-y-auto">
        <DialogHeader>
          <DialogTitle>活动笔记设置</DialogTitle>
          <DialogDescription>
            手动和自动整理共用一次授权。接收方和数据范围不变时，更新 App
            或同一发布者的日报插件会保留授权。
          </DialogDescription>
        </DialogHeader>
        {resource.error ? (
          <Alert status="warning" role="alert">
            <AlertDescription>{resource.error}</AlertDescription>
            <Button
              variant="secondary"
              size="sm"
              onClick={() => void resource.reload()}
            >
              重新读取
            </Button>
          </Alert>
        ) : current ? (
          <JournalSettingsForm
            key={JSON.stringify([
              digest,
              current.grantRevision,
              current.journal.sendReview,
              current.journal.sendAuthorized,
            ])}
            plugin={plugin}
            journal={current.journal}
            grantRevision={current.grantRevision}
            refresh={snapshot?.refresh ?? resource.invalidate}
            onClose={onClose}
          />
        ) : (
          <p role="status" className="text-body text-fg-muted">
            正在读取设置…
          </p>
        )}
      </DialogContent>
    </Dialog>
  );
}

function JournalSettingsForm({
  plugin,
  journal,
  grantRevision,
  refresh,
  onClose,
}: JournalSnapshot & { plugin: PlatformContribution; onClose: () => void }) {
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string>();
  const [excerpts, setExcerpts] = useState(!!journal.excerpts);
  const [diagnostics, setDiagnostics] = useState(!!journal.diagnostics);
  const saveSchedules = async (next: JournalCadence[]) => {
    if (busy) return;
    setBusy(true);
    setError(undefined);
    try {
      const revision = await platformPluginsApi.setJournalCadence(
        {
          pluginId: plugin.pluginId,
          digest: plugin.digest,
          expectedGrantRevision: grantRevision,
        },
        journal,
        next[0] ?? "manual",
        next,
      );
      await refresh(revision);
    } catch (reason) {
      setError(reason instanceof Error ? reason.message : String(reason));
    } finally {
      setBusy(false);
    }
  };
  const target = journal.targets?.find(
    (item) => item.kind === journal.targetKind && item.id === journal.targetId,
  );
  const changed =
    excerpts !== !!journal.excerpts || diagnostics !== !!journal.diagnostics;
  const canSave =
    !busy &&
    !journal.running &&
    !journal.needsDirectory &&
    target?.available &&
    !!journal.sendReview &&
    (!journal.sendAuthorized || changed);
  const perform = async (
    operation:
      | PlatformManagement
      | "choose-directory"
      | "choose-images"
      | "append-images",
  ) => {
    if (busy) return;
    setBusy(true);
    setError(undefined);
    const { pluginId, digest } = plugin;
    try {
      if (typeof operation === "string") {
        if (
          (await platformPluginsApi.chooseDirectory({
            pluginId,
            digest,
            ...(operation !== "choose-directory" && { saveSnapshots: true }),
            ...(operation === "append-images" && { appendImages: true }),
            purpose:
              operation !== "choose-directory"
                ? "journal-images"
                : "journal-output",
          })) === null
        )
          return;
      } else {
        await platformPluginsApi.manage({
          pluginId,
          digest,
          expectedGrantRevision: grantRevision,
          operation,
        });
      }
      await refresh();
      if (
        typeof operation !== "string" &&
        (operation.kind === "authorize-journal" ||
          operation.kind === "revoke-journal")
      )
        onClose();
    } catch (reason) {
      setError(reason instanceof Error ? reason.message : String(reason));
    } finally {
      setBusy(false);
    }
  };
  return (
    <>
      {journal.schedules && (
        <JournalSchedules
          active={journal.schedules}
          allowed={plugin.definition?.journal?.cadences ?? []}
          disabled={busy || !!journal.running || changed}
          onSave={(next) => void saveSchedules(next)}
        />
      )}
      <section aria-label="笔记发送范围" className="space-y-3">
        <div className="flex flex-wrap items-center gap-2">
          <h3 className="text-body font-medium">发送范围</h3>
          <Badge
            variant="plain"
            status={journal.sendAuthorized ? "success" : "neutral"}
          >
            {journal.sendAuthorized ? "已授权发送" : "待确认"}
          </Badge>
        </div>
        {target ? (
          <>
            <p className="break-words text-body">
              App 在本机按时段筛选网关请求和已授权的会话，将摘要发送给{" "}
              <strong>{target.label}</strong>
              。摘要包括项目名、会话标题和事件类型。标题可能取自第一条提问。
            </p>
            <p className="break-all text-label text-fg-muted">
              会话来源为 {journal.sources?.join("、") || "暂无可用来源"}。
            </p>
            {!journal.sendAuthorized &&
              journal.lastError &&
              !journal.needsDirectory && (
                <Alert status="warning">
                  <AlertDescription>{journal.lastError}</AlertDescription>
                </Alert>
              )}
            <label className="flex items-center gap-2 text-label">
              <Checkbox
                checked={excerpts}
                disabled={busy || journal.running}
                onCheckedChange={(checked) => setExcerpts(checked === true)}
              />
              附上原生对话摘录（提问和回复）
            </label>
            <label className="flex items-center gap-2 text-label">
              <Checkbox
                checked={diagnostics}
                disabled={busy || journal.running}
                onCheckedChange={(checked) => setDiagnostics(checked === true)}
              />
              附上网关诊断摘录（带时间的用户请求片段）
            </label>
          </>
        ) : null}
        {(!target?.available || !journal.sendReview) &&
          !journal.needsDirectory && (
            <p className="text-body text-fg-muted">
              请先在活动笔记页选择可用的模型或 Agent。
            </p>
          )}
        {journal.sendAuthorized && (
          <div className="flex flex-wrap items-center gap-2">
            <Button
              size="sm"
              variant="tertiary"
              disabled={busy}
              onClick={() => void perform({ kind: "revoke-journal" })}
            >
              撤销发送授权
            </Button>
            <span className="text-label text-fg-muted">
              撤销后停止整理，已发送的内容无法撤回。
            </span>
          </div>
        )}
      </section>
      {plugin.definition?.wasm?.journalDocument && (
        <section
          aria-label="产物快照"
          className="mt-4 space-y-2 border-t border-border pt-4"
        >
          <h3 className="text-body font-medium">产物快照</h3>
          <p className="text-label text-fg-muted">
            主目录支持截图、效果图、二进制 STL 和带缩略图的
            3MF。项目里的图片可单独添加目录，只读取会话中交付的图片。每篇最多四张。
          </p>
          <p className="text-label text-fg-muted">
            预览只保存在本机，导出 HTML
            时会一并嵌入。不会截取桌面或把图片发给模型。重新选择原目录或添加图片目录会保留快照。换到其他主目录或撤权会清除原有目录和快照。
          </p>
          {journal.imageDirectory && (
            <p className="break-all text-label text-fg-muted">
              {!journal.imageAccess
                ? "暂时无法读取产物目录。请重新选择原目录以保留快照。原目录为 "
                : journal.snapshotEnabled
                  ? "已开启快照，目录为 "
                  : "目前仅在查看时读取图片，重新选择目录即可保存快照。"}
              {journal.imageDirectory}
            </p>
          )}
          {journal.additionalImageDirectories?.map((folder) => (
            <p key={folder} className="break-all text-label text-fg-muted">
              图片目录 {folder}
            </p>
          ))}
          <div className="flex flex-wrap gap-2">
            {journal.snapshotEnabled && journal.imageAccess && (
              <Button
                size="sm"
                variant="secondary"
                disabled={
                  busy ||
                  journal.running ||
                  (journal.additionalImageDirectories?.length ?? 0) >= 7
                }
                onClick={() => void perform("append-images")}
              >
                添加图片目录
              </Button>
            )}
            <Button
              size="sm"
              variant="secondary"
              disabled={busy || journal.running}
              onClick={() => void perform("choose-images")}
            >
              {journal.imageDirectory
                ? journal.imageAccess
                  ? "更换主目录"
                  : "重新选择原目录"
                : "选择产物目录"}
            </Button>
            {journal.imageDirectory && (
              <Button
                size="sm"
                variant="tertiary"
                disabled={busy}
                onClick={() =>
                  void perform({
                    kind: "revoke-directory",
                    purpose: "journal-images",
                  })
                }
              >
                撤销全部读取并清除快照
              </Button>
            )}
          </div>
        </section>
      )}
      <section
        aria-label="活动笔记保存目录"
        className="mt-4 space-y-2 border-t border-border pt-4"
      >
        <h3 className="text-body font-medium">笔记保存目录</h3>
        <p className="break-all text-label text-fg-muted">
          {journal.needsDirectory
            ? "旧目录授权已失效，请重新选择保存目录。"
            : journal.storagePath}
        </p>
        <div className="flex flex-wrap gap-2">
          <Button
            size="sm"
            variant="secondary"
            disabled={busy || journal.running}
            onClick={() => void perform("choose-directory")}
          >
            选择自定义目录
          </Button>
          {(journal.needsDirectory ||
            journal.storageMode === "custom-directory") && (
            <Button
              size="sm"
              variant="tertiary"
              disabled={busy || journal.running}
              onClick={() => void perform({ kind: "reset-journal-directory" })}
            >
              恢复 App 默认目录
            </Button>
          )}
        </div>
      </section>
      {error && (
        <Alert className="mt-3" status="warning" role="alert">
          <AlertDescription>{error}</AlertDescription>
        </Alert>
      )}
      <DialogFooter>
        <Button variant="secondary" disabled={busy} onClick={onClose}>
          {changed ? "取消" : "关闭"}
        </Button>
        {target && (!journal.sendAuthorized || changed) && (
          <Button
            disabled={!canSave}
            onClick={() => {
              if (canSave && journal.sendReview)
                void perform({
                  kind: "authorize-journal",
                  reviewRef: journal.sendReview,
                  excerpts,
                  diagnostics,
                });
            }}
          >
            {journal.sendAuthorized ? "保存发送范围" : "确认发送范围"}
          </Button>
        )}
      </DialogFooter>
    </>
  );
}
