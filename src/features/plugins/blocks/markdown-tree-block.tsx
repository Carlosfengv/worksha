import { useMemo, useState } from "react";
import { Alert, AlertDescription, AlertTitle } from "@/components/ui/alert";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import { Field, FieldLabel } from "@/components/ui/field";
import { Markdown } from "@/components/ui/markdown";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
} from "@/components/ui/select";
import { useIcon } from "@/lib/icon-context";
import type {
  JournalCadence,
  JournalDef,
  JournalNoteSummary,
  JournalStatus,
  JournalTargetKind,
  PlatformContribution,
  PlatformManagement,
  PlatformViewDef,
} from "../../../../contracts/plugins/platform/types";
import { platformPluginsApi } from "../api";

const cadenceLabels: Record<JournalCadence, string> = {
  "1h": "每 1 小时",
  "2h": "每 2 小时",
  "4h": "每 4 小时",
  daily: "每天（日报）",
  weekly: "每周（周报）",
  manual: "仅手动",
};

const cadenceBadges: Record<JournalCadence, string> = {
  "1h": "1h",
  "2h": "2h",
  "4h": "4h",
  daily: "日报",
  weekly: "周报",
  manual: "手动",
};

const allCadences: JournalCadence[] = [
  "1h",
  "2h",
  "4h",
  "daily",
  "weekly",
  "manual",
];

function encodeTarget(
  kind: JournalTargetKind | null | undefined,
  id: string | null | undefined,
): string {
  return kind && id ? `${kind}:${id}` : "";
}

function decodeTarget(
  encoded: string,
): { kind: JournalTargetKind; id: string } | null {
  const index = encoded.indexOf(":");
  if (index <= 0) return null;
  const kind = encoded.slice(0, index);
  const id = encoded.slice(index + 1);
  if (
    !id ||
    (kind !== "model-service" && kind !== "provider" && kind !== "local-agent")
  )
    return null;
  return { kind, id };
}

type DateGroup = {
  dateKey: string;
  notes: JournalNoteSummary[];
};

type MonthGroup = {
  monthKey: string;
  label: string;
  dates: DateGroup[];
};

function buildTimeTree(notes: JournalNoteSummary[]): MonthGroup[] {
  const months = new Map<string, Map<string, JournalNoteSummary[]>>();
  for (const note of notes) {
    const monthKey = note.dateKey.slice(0, 7) || "未知月份";
    let byDate = months.get(monthKey);
    if (!byDate) {
      byDate = new Map();
      months.set(monthKey, byDate);
    }
    const list = byDate.get(note.dateKey) ?? [];
    list.push(note);
    byDate.set(note.dateKey, list);
  }
  return [...months.entries()].map(([monthKey, byDate]) => {
    const parts = monthKey.split("-");
    const label =
      parts.length === 2 ? `${parts[0]} 年 ${parts[1]} 月` : monthKey;
    const dates = [...byDate.entries()].map(([dateKey, items]) => ({
      dateKey,
      notes: items,
    }));
    return { monthKey, label, dates };
  });
}

function formatDateTime(value: string | null | undefined) {
  if (!value) return "尚未整理";
  const date = new Date(value);
  return Number.isNaN(date.getTime()) ? value : date.toLocaleString("zh-CN");
}

export function MarkdownTreeBlock({
  plugin,
  view,
  definition,
  journal,
  grantRevision,
  selectedNoteId,
  onSelectNote,
  onRefresh,
}: {
  plugin: PlatformContribution;
  view: PlatformViewDef;
  definition: JournalDef;
  journal: JournalStatus;
  grantRevision: string;
  selectedNoteId?: string;
  onSelectNote: (noteId: string) => void;
  onRefresh: () => Promise<void>;
}) {
  const ChevronDown = useIcon("chevron-down");
  const ChevronRight = useIcon("chevron-right");
  const Folder = useIcon("folder");
  const FileText = useIcon("file-text");
  const Play = useIcon("play");
  const Copy = useIcon("copy");
  const Check = useIcon("check");
  const Trash = useIcon("trash");
  const Settings = useIcon("settings");

  const [busy, setBusy] = useState(false);
  const [running, setRunning] = useState(false);
  const [error, setError] = useState<string>();
  const [copied, setCopied] = useState(false);
  const [settingsOpen, setSettingsOpen] = useState(false);
  const [deleting, setDeleting] = useState<JournalNoteSummary>();
  const [collapsed, setCollapsed] = useState<Record<string, boolean>>({});

  const allowedCadences =
    definition.cadences && definition.cadences.length > 0
      ? definition.cadences
      : allCadences;

  const tree = useMemo(
    () => buildTimeTree(journal.notes ?? []),
    [journal.notes],
  );
  const activeNoteId =
    selectedNoteId ??
    journal.selectedNote?.noteId ??
    journal.notes?.[0]?.noteId;
  const activeMeta = journal.notes?.find((n) => n.noteId === activeNoteId);
  const activeMarkdown =
    journal.selectedNote?.noteId === activeNoteId
      ? journal.selectedNote?.markdown
      : undefined;

  const selectedTargetValue = encodeTarget(
    journal.targetKind,
    journal.targetId,
  );
  const targetOptions = journal.targets ?? [];

  const manage = async (operation: PlatformManagement) => {
    if (busy || running) return false;
    setBusy(true);
    setError(undefined);
    try {
      await platformPluginsApi.manage({
        pluginId: plugin.pluginId,
        digest: plugin.digest,
        expectedGrantRevision: grantRevision,
        operation,
      });
      await onRefresh();
      return true;
    } catch (reason) {
      setError(reason instanceof Error ? reason.message : String(reason));
      return false;
    } finally {
      setBusy(false);
    }
  };

  const runDigestNow = async () => {
    if (busy || running) return;
    setRunning(true);
    setError(undefined);
    try {
      const result = (await platformPluginsApi.manage({
        pluginId: plugin.pluginId,
        digest: plugin.digest,
        expectedGrantRevision: grantRevision,
        operation: {
          kind: "run-journal",
          cadence: journal.cadence === "manual" ? "1h" : journal.cadence,
        },
      })) as JournalStatus | null;
      if (result?.selectedNote?.noteId) {
        onSelectNote(result.selectedNote.noteId);
      }
      await onRefresh();
    } catch (reason) {
      setError(reason instanceof Error ? reason.message : String(reason));
    } finally {
      setRunning(false);
    }
  };

  const chooseCustomDirectory = async () => {
    if (busy || running) return;
    setBusy(true);
    setError(undefined);
    try {
      await platformPluginsApi.chooseDirectory({
        pluginId: plugin.pluginId,
        digest: plugin.digest,
        purpose: "journal-output",
      });
      await onRefresh();
    } catch (reason) {
      setError(reason instanceof Error ? reason.message : String(reason));
    } finally {
      setBusy(false);
    }
  };

  const toggleNode = (key: string) =>
    setCollapsed((previous) => ({ ...previous, [key]: !previous[key] }));

  const handleCopy = async () => {
    if (!activeMarkdown) return;
    try {
      await navigator.clipboard.writeText(activeMarkdown);
      setCopied(true);
      window.setTimeout(() => setCopied(false), 1800);
    } catch {
      setError("复制 Markdown 失败，请手动选中复制。");
    }
  };

  return (
    <section aria-label={view.title} className="min-w-0 space-y-4">
      <div className="flex flex-wrap items-end justify-between gap-3 rounded-xl border border-border bg-surface p-3.5">
        <div className="flex flex-wrap items-end gap-3">
          <Field className="w-40">
            <FieldLabel htmlFor="journal-cadence">整理频率</FieldLabel>
            <Select
              value={journal.cadence}
              onValueChange={(next) => {
                if (!next || next === journal.cadence) return;
                void manage({
                  kind: "configure-journal",
                  cadence: next as JournalCadence,
                  targetKind: journal.targetKind ?? null,
                  targetId: journal.targetId ?? null,
                });
              }}
            >
              <SelectTrigger id="journal-cadence" disabled={busy || running} />
              <SelectContent>
                {allowedCadences.map((cadence) => (
                  <SelectItem key={cadence} value={cadence}>
                    {cadenceLabels[cadence]}
                  </SelectItem>
                ))}
              </SelectContent>
            </Select>
          </Field>

          <Field className="w-64">
            <FieldLabel htmlFor="journal-target">
              整理所用模型 / Agent
            </FieldLabel>
            <Select
              value={selectedTargetValue || undefined}
              onValueChange={(next) => {
                if (!next) return;
                const parsed = decodeTarget(next);
                if (!parsed) return;
                void manage({
                  kind: "configure-journal",
                  cadence: journal.cadence,
                  targetKind: parsed.kind,
                  targetId: parsed.id,
                });
              }}
            >
              <SelectTrigger
                id="journal-target"
                placeholder="选择模型服务或本机 Agent"
                disabled={busy || running}
              />
              <SelectContent>
                {targetOptions.length === 0 ? (
                  <SelectItem value="__none__" disabled>
                    暂无可用模型服务或本机 Agent
                  </SelectItem>
                ) : (
                  targetOptions.map((target) => {
                    const value = encodeTarget(target.kind, target.id);
                    return (
                      <SelectItem
                        key={value}
                        value={value}
                        disabled={!target.available}
                      >
                        {target.label}
                        {target.available ? "" : "（未检测到）"}
                      </SelectItem>
                    );
                  })
                )}
              </SelectContent>
            </Select>
          </Field>
        </div>

        <div className="flex flex-wrap items-center gap-2">
          <Button
            size="sm"
            leadingIcon={Play}
            loading={running || journal.running}
            disabled={
              busy || running || journal.running || !selectedTargetValue
            }
            onClick={() => void runDigestNow()}
          >
            立即整理
          </Button>
          <Button
            size="sm"
            variant="secondary"
            leadingIcon={Settings}
            disabled={busy || running}
            onClick={() => setSettingsOpen(true)}
          >
            目录设置
          </Button>
        </div>
      </div>

      {!selectedTargetValue && (
        <Alert status="info">
          <AlertTitle>请先选择整理所用模型或本机 Agent</AlertTitle>
          <AlertDescription>
            从上方下拉框直接选择一个已配置的模型服务、Provider 或本机安装的
            Claude Code / OpenCode，随后即可按设定频率自动整理跨 Agent
            网关日志与已观测会话活动，或点击「立即整理」生成首篇 Markdown 笔记。
          </AlertDescription>
        </Alert>
      )}

      {(error || journal.lastError) && (
        <Alert status="warning" role="alert">
          <AlertTitle>活动整理未完成</AlertTitle>
          <AlertDescription>
            {error ?? `最近一次整理返回错误（${journal.lastError}）`}
          </AlertDescription>
        </Alert>
      )}

      <div className="flex min-w-0 flex-col gap-4 lg:flex-row">
        <aside
          aria-label="活动笔记时间树"
          className="w-full shrink-0 space-y-2 rounded-xl border border-border bg-surface p-3 lg:w-72"
        >
          <div className="flex items-center justify-between gap-2 px-1">
            <span className="text-label font-medium text-fg-default">
              时间目录
            </span>
            <Badge variant="plain">{journal.noteCount} 篇</Badge>
          </div>
          <p className="px-1 text-label text-fg-subtle">
            最近整理：{formatDateTime(journal.lastRunAt)}
          </p>

          {tree.length === 0 ? (
            <div className="rounded-lg border border-border-subtle bg-surface-base p-3 text-label text-fg-muted">
              暂无已生成的活动笔记。选择整理引擎后点击「立即整理」，或等待定时周期自动生成。
            </div>
          ) : (
            <nav className="max-h-[calc(100dvh-18rem)] space-y-1.5 overflow-y-auto pr-1">
              {tree.map((month) => {
                const monthClosed = !!collapsed[`m:${month.monthKey}`];
                const MonthIcon = monthClosed ? ChevronRight : ChevronDown;
                return (
                  <div key={month.monthKey} className="space-y-1">
                    <button
                      type="button"
                      className="flex w-full items-center gap-1.5 rounded-md px-1.5 py-1 text-left text-label font-medium text-fg-muted hover:bg-surface-raised hover:text-fg-default"
                      onClick={() => toggleNode(`m:${month.monthKey}`)}
                    >
                      <MonthIcon className="size-3.5 shrink-0" />
                      <span className="truncate">{month.label}</span>
                    </button>
                    {!monthClosed && (
                      <div className="space-y-1 pl-3">
                        {month.dates.map((group) => {
                          const dateKey = `d:${group.dateKey}`;
                          const dateClosed = !!collapsed[dateKey];
                          const DateIcon = dateClosed
                            ? ChevronRight
                            : ChevronDown;
                          return (
                            <div key={group.dateKey} className="space-y-0.5">
                              <button
                                type="button"
                                className="flex w-full items-center gap-1.5 rounded-md px-1.5 py-1 text-left text-label text-fg-default hover:bg-surface-raised"
                                onClick={() => toggleNode(dateKey)}
                              >
                                <DateIcon className="size-3.5 shrink-0 text-fg-subtle" />
                                <Folder className="size-3.5 shrink-0 text-fg-muted" />
                                <span className="truncate font-medium">
                                  {group.dateKey}
                                </span>
                                <span className="ml-auto text-label text-fg-subtle">
                                  {group.notes.length}
                                </span>
                              </button>
                              {!dateClosed && (
                                <div className="space-y-0.5 pl-4">
                                  {group.notes.map((note) => {
                                    const active = note.noteId === activeNoteId;
                                    return (
                                      <button
                                        key={note.noteId}
                                        type="button"
                                        className={`flex w-full items-center gap-1.5 rounded-md px-2 py-1.5 text-left text-label transition-colors ${
                                          active
                                            ? "bg-surface-raised font-medium text-fg-default"
                                            : "text-fg-muted hover:bg-surface-base hover:text-fg-default"
                                        }`}
                                        onClick={() =>
                                          onSelectNote(note.noteId)
                                        }
                                      >
                                        <FileText className="size-3.5 shrink-0 text-fg-subtle" />
                                        <span className="min-w-0 flex-1 truncate">
                                          {note.timeLabel}
                                        </span>
                                        <Badge variant="plain" size="sm">
                                          {cadenceBadges[note.cadence]}
                                        </Badge>
                                      </button>
                                    );
                                  })}
                                </div>
                              )}
                            </div>
                          );
                        })}
                      </div>
                    )}
                  </div>
                );
              })}
            </nav>
          )}
        </aside>

        <article
          aria-label="活动笔记内容"
          className="min-h-80 min-w-0 flex-1 rounded-xl border border-border bg-surface p-5"
        >
          {activeMeta ? (
            <div className="space-y-4">
              <header className="flex flex-wrap items-start justify-between gap-3 border-b border-border-subtle pb-3">
                <div className="min-w-0 space-y-1.5">
                  <h3 className="break-words text-title font-semibold text-fg-default">
                    {activeMeta.title}
                  </h3>
                  <div className="flex flex-wrap items-center gap-2 text-label text-fg-muted">
                    <Badge variant="plain">
                      {cadenceLabels[activeMeta.cadence]}
                    </Badge>
                    <Badge variant="plain">{activeMeta.generatorLabel}</Badge>
                    <Badge variant="plain">
                      覆盖 {activeMeta.requestCount} 条活动记录
                    </Badge>
                    <span className="font-mono text-label text-fg-subtle">
                      {activeMeta.relativePath}
                    </span>
                  </div>
                </div>
                <div className="flex items-center gap-1.5">
                  <Button
                    size="sm"
                    variant="tertiary"
                    leadingIcon={copied ? Check : Copy}
                    disabled={!activeMarkdown}
                    onClick={() => void handleCopy()}
                  >
                    {copied ? "已复制" : "复制"}
                  </Button>
                  <Button
                    size="sm"
                    variant="tertiary"
                    leadingIcon={Trash}
                    disabled={busy || running}
                    onClick={() => setDeleting(activeMeta)}
                  >
                    删除
                  </Button>
                </div>
              </header>

              {activeMarkdown ? (
                <div className="min-w-0 text-body text-fg-default">
                  <Markdown text={activeMarkdown} />
                </div>
              ) : (
                <p role="status" className="text-body text-fg-muted">
                  正在读取笔记正文…
                </p>
              )}
            </div>
          ) : (
            <div className="flex h-full min-h-64 flex-col items-center justify-center gap-2 text-center">
              <p className="text-body font-medium text-fg-default">
                从左侧时间树选择一篇活动笔记
              </p>
              <p className="max-w-md text-label text-fg-muted">
                系统将不分 Agent
                汇总本机网关及已观测会话的近期活动，按你设定的频率输出 Markdown
                小时报、日报与周报，默认保存在 App
                内，也可在「目录设置」中指定到 Obsidian 笔记目录。
              </p>
            </div>
          )}
        </article>
      </div>

      <Dialog open={settingsOpen} onOpenChange={setSettingsOpen}>
        <DialogContent>
          <DialogHeader>
            <DialogTitle>活动笔记保存目录</DialogTitle>
            <DialogDescription>
              默认保存在 App
              内部受管目录，开箱即用；你也可以指定自定义文件夹（例如你的
              Obsidian 笔记库）以便直接同步阅读。
            </DialogDescription>
          </DialogHeader>
          <div className="space-y-3">
            <div className="flex items-center gap-2">
              <span className="text-label text-fg-muted">当前模式</span>
              <Badge variant="plain">
                {journal.storageMode === "custom-directory"
                  ? "自定义目录"
                  : "App 默认目录"}
              </Badge>
            </div>
            <div className="rounded-lg border border-border-subtle bg-surface-base p-3 font-mono text-label break-all text-fg-default">
              {journal.storagePath}
            </div>
          </div>
          <DialogFooter>
            {journal.storageMode === "custom-directory" && (
              <Button
                variant="tertiary"
                disabled={busy || running}
                onClick={() => {
                  void manage({ kind: "reset-journal-directory" });
                }}
              >
                恢复 App 默认目录
              </Button>
            )}
            <Button
              variant="secondary"
              disabled={busy || running}
              onClick={() => void chooseCustomDirectory()}
            >
              选择自定义目录
            </Button>
            <Button onClick={() => setSettingsOpen(false)}>完成</Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>

      {deleting && (
        <Dialog
          open
          onOpenChange={(open) => {
            if (!open && !busy) setDeleting(undefined);
          }}
        >
          <DialogContent>
            <DialogTitle>删除活动笔记</DialogTitle>
            <DialogDescription>
              从应用索引中删除「{deleting.title}」（已写入本地目录的 `.md`
              文件会保留，不会被强行抹除）。
            </DialogDescription>
            <DialogFooter>
              <Button
                variant="secondary"
                disabled={busy}
                onClick={() => setDeleting(undefined)}
              >
                取消
              </Button>
              <Button
                variant="destructive"
                loading={busy}
                onClick={async () => {
                  if (
                    await manage({
                      kind: "delete-journal-note",
                      noteId: deleting.noteId,
                    })
                  ) {
                    setDeleting(undefined);
                  }
                }}
              >
                删除
              </Button>
            </DialogFooter>
          </DialogContent>
        </Dialog>
      )}
    </section>
  );
}
