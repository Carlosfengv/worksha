import { TimeRangeFilter } from "@/shared/ui/time-range-filter";
import { timeBounds } from "@/shared/lib/time-range";
import { useLayoutEffect, useMemo, useRef, useState } from "react";
import { Alert, AlertDescription, AlertTitle } from "@/components/ui/alert";
import { Badge } from "@/components/ui/badge";
import { JournalSettings } from "../journal-settings";
import {
  manualWindows,
  reportPeriod,
  reportPeriods,
  scheduleSummary,
  type ReportPeriod,
} from "../journal-schedules";
import { Button } from "@/components/ui/button";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogTitle,
} from "@/components/ui/dialog";
import { Field, FieldLabel } from "@/components/ui/field";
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
import { JournalDocument } from "./journal-document";

const cadenceLabels: Record<JournalCadence, string> = {
  "1h": "每 1 小时",
  "2h": "每 2 小时",
  "4h": "每 4 小时",
  daily: "每天（日报）",
  weekly: "每周（周报）",
  monthly: "每月（月报）",
  manual: "仅手动",
};

const cadenceBadges: Record<JournalCadence, string> = {
  "1h": "1h",
  "2h": "2h",
  "4h": "4h",
  daily: "日报",
  weekly: "周报",
  monthly: "月报",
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

const skipMessages = {
  "no-activity": "所选时段内没有记录到活动。",
  "partial-coverage": "有些记录暂时无法读取，已读取的部分不足以整理成笔记。",
  "insufficient-detail": "这段时间有活动，但现有记录不足以说明做了什么。",
} satisfies Record<NonNullable<JournalStatus["skipped"]>, string>;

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
  slotOrViewId,
  plugin,
  view,
  definition,
  journal,
  grantRevision,
  selectedNoteId,
  onSelectNote,
  onRefresh,
}: {
  slotOrViewId: string;
  plugin: PlatformContribution;
  view: PlatformViewDef;
  definition: JournalDef;
  journal: JournalStatus;
  grantRevision: string;
  selectedNoteId?: string;
  onSelectNote: (noteId: string) => void;
  onRefresh: (cadenceRevision?: string) => Promise<void>;
}) {
  const ChevronDown = useIcon("chevron-down");
  const ChevronRight = useIcon("chevron-right");
  const Folder = useIcon("folder");
  const FileText = useIcon("file-text");
  const Report = useIcon("presentation");
  const Play = useIcon("play");
  const Regenerate = useIcon("rotate-ccw");
  const Copy = useIcon("copy");
  const Check = useIcon("check");
  const Trash = useIcon("trash");
  const Settings = useIcon("settings");

  const [busy, setBusy] = useState(false);
  const [running, setRunning] = useState(false);
  const runInFlight = useRef(false);
  const [error, setError] = useState<string>();
  const [runFailure, setRunFailure] = useState<{
    message: string;
    previous: JournalStatus["lastRunAt"];
  }>();
  const warning =
    error ??
    (running || journal.running
      ? null
      : journal.lastError ||
        (runFailure?.previous === journal.lastRunAt
          ? runFailure?.message
          : null));
  const [copiedNoteId, setCopiedNoteId] = useState<string>();
  const [settingsOpen, setSettingsOpen] = useState(false);
  const [showReport, setShowReport] = useState(false);
  const [deleting, setDeleting] = useState<JournalNoteSummary>();
  const [collapsed, setCollapsed] = useState<Record<string, boolean>>({});

  const allowedCadences =
    definition.cadences && definition.cadences.length > 0
      ? definition.cadences
      : allCadences;

  const [pickedPeriod, setPickedPeriod] = useState<ReportPeriod>();
  const [manualWindow, setManualWindow] = useState<string>();
  const [skipped, setSkipped] = useState<JournalStatus["skipped"]>();
  const calendar = Boolean(journal.schedules);
  // The host falls back to the most recent note if a selection disappeared.
  const selectedMeta =
    journal.notes?.find((note) => note.noteId === selectedNoteId) ??
    journal.notes?.find(
      (note) => note.noteId === journal.selectedNote?.noteId,
    ) ??
    journal.notes?.[0];
  const currentPeriod =
    pickedPeriod ??
    (selectedMeta
      ? reportPeriod(selectedMeta.cadence)
      : allowedCadences.includes("daily")
        ? "daily"
        : reportPeriod(allowedCadences.find((c) => c !== "manual") ?? "1h"));
  const currentCadence =
    currentPeriod === "hourly"
      ? (journal.schedules?.find((c) => reportPeriod(c) === "hourly") ??
        allowedCadences.find(
          (c) => c !== "manual" && reportPeriod(c) === "hourly",
        ) ??
        "1h")
      : currentPeriod;
  const manualValue =
    manualWindow ??
    (currentCadence === "manual" && selectedMeta?.cadence === "manual"
      ? selectedMeta.windowStart + "/" + selectedMeta.windowEnd
      : currentCadence);
  const customWindow =
    calendar && timeBounds(manualValue) ? manualValue : undefined;
  const visibleNotes = useMemo(
    () =>
      (journal.notes ?? []).filter(
        (note) => !calendar || reportPeriod(note.cadence) === currentPeriod,
      ),
    [journal.notes, calendar, currentPeriod],
  );
  const tree = useMemo(() => buildTimeTree(visibleNotes), [visibleNotes]);
  const activeMeta =
    calendar &&
    selectedMeta &&
    reportPeriod(selectedMeta.cadence) !== currentPeriod
      ? undefined
      : selectedMeta;
  const overlapsSelected = (n: JournalNoteSummary) =>
    selectedMeta &&
    Date.parse(n.windowStart) < Date.parse(selectedMeta.windowEnd) &&
    Date.parse(n.windowEnd) > Date.parse(selectedMeta.windowStart);
  const related =
    calendar && activeMeta
      ? reportPeriods
          .slice(
            0,
            reportPeriods.findIndex(([p]) => p === currentPeriod),
          )
          .filter(([p]) =>
            journal.notes?.some(
              (n) => reportPeriod(n.cadence) === p && overlapsSelected(n),
            ),
          )
      : [];
  const switchPeriod = (next: ReportPeriod) => {
    setPickedPeriod(next);
    setSkipped(undefined);
    setManualWindow(undefined);
    setShowReport(false);
    const options =
      journal.notes?.filter((n) => reportPeriod(n.cadence) === next) ?? [];
    const match = options.find(overlapsSelected) ?? options[0];
    if (match) {
      setCollapsed((prev) => ({
        ...prev,
        [`m:${match.dateKey.slice(0, 7)}`]: false,
        [`d:${match.dateKey}`]: false,
      }));
      onSelectNote(match.noteId);
    }
  };
  const activeNoteId = activeMeta?.noteId;
  const currentNote = useRef(activeNoteId);
  useLayoutEffect(() => {
    currentNote.current = activeNoteId;
  }, [activeNoteId]);
  const copied = activeNoteId !== undefined && copiedNoteId === activeNoteId;
  const activeMarkdown =
    journal.selectedNote?.noteId === activeNoteId
      ? journal.selectedNote?.markdown
      : undefined;

  const selectedTargetValue = encodeTarget(
    journal.targetKind,
    journal.targetId,
  );
  const targetOptions = journal.targets ?? [];

  const targetAvailable = targetOptions.some(
    (target) =>
      target.available &&
      encodeTarget(target.kind, target.id) === selectedTargetValue,
  );

  const manage = async (
    operation:
      PlatformManagement | { kind: "set-cadence"; cadence: JournalCadence },
  ) => {
    if (busy || running) return false;
    setBusy(true);
    setError(undefined);
    setRunFailure(undefined);
    try {
      const identity = {
        pluginId: plugin.pluginId,
        digest: plugin.digest,
        expectedGrantRevision: grantRevision,
      };
      if (operation.kind === "set-cadence") {
        const revision = await platformPluginsApi.setJournalCadence(
          identity,
          journal,
          operation.cadence,
        );
        await onRefresh(revision);
      } else {
        await platformPluginsApi.manage({ ...identity, operation });
        await onRefresh();
      }
      return true;
    } catch (reason) {
      setError(reason instanceof Error ? reason.message : String(reason));
      return false;
    } finally {
      setBusy(false);
    }
  };

  const unavailable =
    busy ||
    running ||
    journal.running ||
    !targetAvailable ||
    journal.needsDirectory;
  const needsConsent =
    targetAvailable && !journal.sendAuthorized && !journal.needsDirectory;
  const cannotRun = unavailable || !journal.sendAuthorized;
  const runDigestNow = async (noteId?: string) => {
    if (cannotRun || runInFlight.current) return;
    runInFlight.current = true;
    const originalNoteId = activeNoteId;
    setRunning(true);
    setSkipped(undefined);
    setError(undefined);
    setRunFailure(undefined);
    try {
      const result = (await platformPluginsApi.manage({
        pluginId: plugin.pluginId,
        digest: plugin.digest,
        expectedGrantRevision: grantRevision,
        operation: noteId
          ? { kind: "regenerate-journal", noteId }
          : customWindow
            ? { kind: "run-journal", window: customWindow }
            : {
                kind: "run-journal",
                cadence: calendar
                  ? (manualValue.replace("previous-", "") as JournalCadence)
                  : journal.cadence === "manual"
                    ? "1h"
                    : journal.cadence,
                ...(calendar &&
                  manualValue.startsWith("previous-") && { previous: true }),
              },
      })) as JournalStatus | null;
      if (result?.skipped) {
        if (currentNote.current === originalNoteId) setSkipped(result.skipped);
        return;
      }
      if (
        result?.selectedNote?.noteId &&
        currentNote.current === originalNoteId
      ) {
        const created = result.notes?.find(
          (n) => n.noteId === result.selectedNote?.noteId,
        );
        if (calendar && created) setPickedPeriod(reportPeriod(created.cadence));
        onSelectNote(result.selectedNote.noteId);
      }
      await onRefresh();
    } catch (reason) {
      setRunFailure({
        message: reason instanceof Error ? reason.message : String(reason),
        previous: journal.lastRunAt,
      });
      // Read the persisted error and delivery receipt now, before enabling retry.
      await onRefresh();
    } finally {
      runInFlight.current = false;
      setRunning(false);
    }
  };

  const toggleNode = (key: string) =>
    setCollapsed((previous) => ({ ...previous, [key]: !previous[key] }));

  const handleCopy = async () => {
    if (!activeMarkdown) return;
    try {
      await navigator.clipboard.writeText(activeMarkdown);
      setCopiedNoteId(activeNoteId);
      window.setTimeout(
        () => setCopiedNoteId((id) => (id === activeNoteId ? undefined : id)),
        1800,
      );
    } catch {
      setError("复制 Markdown 失败，请手动选中复制。");
    }
  };

  return (
    <section aria-label={view.title} className="min-w-0 space-y-4">
      <div className="flex flex-wrap items-end justify-between gap-3 rounded-xl border border-border bg-surface p-3.5">
        <div className="flex flex-wrap items-end gap-3">
          {calendar ? (
            <Field className={customWindow ? "w-64" : "w-40"}>
              <FieldLabel htmlFor="journal-range">手动整理范围</FieldLabel>
              <TimeRangeFilter
                label="手动整理范围"
                id="journal-range"
                size="md"
                pastOnly
                value={manualValue}
                disabled={busy || running}
                presets={manualWindows.filter(([value]) =>
                  allowedCadences.includes(
                    value.replace("previous-", "") as JournalCadence,
                  ),
                )}
                onChange={(value) => {
                  setSkipped(undefined);
                  setManualWindow(value);
                }}
              />
            </Field>
          ) : (
            <Field className="w-40">
              <FieldLabel htmlFor="journal-cadence">整理频率</FieldLabel>
              <Select
                value={journal.cadence}
                onValueChange={(next) => {
                  if (!next || next === journal.cadence) return;
                  void manage({
                    kind: "set-cadence",
                    cadence: next as JournalCadence,
                  });
                }}
              >
                <SelectTrigger
                  id="journal-cadence"
                  disabled={busy || running}
                />
                <SelectContent>
                  {allowedCadences.map((cadence) => (
                    <SelectItem key={cadence} value={cadence}>
                      {cadenceLabels[cadence]}
                    </SelectItem>
                  ))}
                </SelectContent>
              </Select>
            </Field>
          )}

          <Field className="w-64">
            <FieldLabel htmlFor="journal-target">
              整理所用模型 / Agent
            </FieldLabel>
            <Select
              value={selectedTargetValue || undefined}
              onValueChange={(next) => {
                if (!next || next === selectedTargetValue) return;
                const parsed = decodeTarget(next);
                if (!parsed) return;
                void manage({
                  kind: "configure-journal",
                  cadence: journal.cadence,
                  ...(journal.schedules && { schedules: journal.schedules }),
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
            disabled={unavailable}
            onClick={() => {
              if (needsConsent) setSettingsOpen(true);
              else void runDigestNow();
            }}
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
            插件设置
          </Button>
        </div>
        {needsConsent && !journal.running && !running && (
          <p className="w-full text-label text-fg-muted">
            发送范围待确认。点击「立即整理」可先查看范围，确认后再点一次开始整理。
          </p>
        )}
      </div>

      {selectedTargetValue && !targetAvailable && (
        <Alert status="warning">
          <AlertTitle>无法确定当前接收引擎，请重新选择</AlertTitle>
          <AlertDescription>
            请选择可用的直接服务商、默认模型明确的模型服务或本机 Agent。
          </AlertDescription>
        </Alert>
      )}
      {!selectedTargetValue && (
        <Alert status="info">
          <AlertTitle>请先选择整理所用模型或本机 Agent</AlertTitle>
          <AlertDescription>
            从上方下拉框直接选择一个已配置的模型服务、Provider 或本机安装的
            Claude Code / OpenCode。确认发送范围后即可整理活动笔记。
          </AlertDescription>
        </Alert>
      )}

      {skipped && (
        <p role="status" className="text-label text-fg-muted">
          {skipMessages[skipped]}本次未调用模型，也没有保存新笔记。
        </p>
      )}

      {warning && (
        <Alert status="warning" role="alert">
          <AlertTitle>活动整理未完成</AlertTitle>
          <AlertDescription>{warning}</AlertDescription>
        </Alert>
      )}

      {journal.schedules && (
        <div className="flex flex-wrap items-center justify-between gap-2">
          <div
            role="group"
            aria-label="回顾周期"
            className="flex flex-wrap gap-1"
          >
            {reportPeriods
              .filter(([period]) =>
                period === "manual"
                  ? journal.notes?.some((note) => note.cadence === "manual")
                  : allowedCadences.some((c) => reportPeriod(c) === period),
              )
              .map(([period, label]) => (
                <Button
                  key={period}
                  size="sm"
                  variant={currentPeriod === period ? "secondary" : "ghost"}
                  leadingIcon={currentPeriod === period ? Check : undefined}
                  active={currentPeriod === period}
                  aria-pressed={currentPeriod === period}
                  onClick={() => {
                    if (currentPeriod !== period) switchPeriod(period);
                  }}
                >
                  {label}
                </Button>
              ))}
          </div>
          <span className="text-label text-fg-muted">
            自动整理　{scheduleSummary(journal.schedules)}
          </span>
        </div>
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
            <Badge variant="plain">
              {calendar ? visibleNotes.length : journal.noteCount} 篇
            </Badge>
          </div>
          <p className="px-1 text-label text-fg-subtle">
            最近整理：{formatDateTime(journal.lastRunAt)}
          </p>

          {tree.length === 0 ? (
            <div className="rounded-lg border border-border-subtle bg-surface-base p-3 text-label text-fg-muted">
              {calendar
                ? `暂时没有${reportPeriods.find(([p]) => p === currentPeriod)?.[1]}。可在上方选择时间范围后立即整理。`
                : "暂无已生成的活动笔记。选择整理引擎后点击「立即整理」，或等待定时周期自动生成。"}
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
                      aria-expanded={!monthClosed}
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
                                aria-expanded={!dateClosed}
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
                                        aria-current={
                                          active ? "page" : undefined
                                        }
                                        className={`flex w-full items-center gap-1.5 rounded-md px-2 py-1.5 text-left text-label transition-colors ${
                                          active
                                            ? "bg-surface-raised font-medium text-fg-default"
                                            : "text-fg-muted hover:bg-surface-base hover:text-fg-default"
                                        }`}
                                        onClick={() => {
                                          if (!active)
                                            onSelectNote(note.noteId);
                                        }}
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
          aria-busy={Boolean(activeMeta && activeMarkdown === undefined)}
          className="min-h-80 min-w-0 flex-1 rounded-xl border border-border bg-surface p-5"
        >
          {activeMeta ? (
            <div className="space-y-4">
              {!showReport && (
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
                        {activeMeta.sessionCount == null
                          ? `历史活动记录 ${activeMeta.requestCount} 条（混合口径）`
                          : `网关请求 ${activeMeta.requestCount} 条 · 活跃会话 ${activeMeta.sessionCount} 个`}
                      </Badge>
                      <span className="font-mono text-label text-fg-subtle">
                        {activeMeta.relativePath}
                      </span>
                    </div>
                  </div>
                  <div className="flex flex-wrap items-center gap-1.5">
                    {plugin.definition?.wasm?.journalDocument && (
                      <Button
                        size="sm"
                        variant="secondary"
                        leadingIcon={Report}
                        disabled={activeMarkdown === undefined}
                        onClick={() => setShowReport(true)}
                      >
                        图文报告
                      </Button>
                    )}
                    <Button
                      size="sm"
                      variant="tertiary"
                      leadingIcon={Regenerate}
                      title="按当前授权把原时段的活动发给所选模型，另存一篇，保留原文和定时进度"
                      disabled={cannotRun || activeMarkdown === undefined}
                      onClick={() => void runDigestNow(activeMeta.noteId)}
                    >
                      重新整理
                    </Button>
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
                      disabled={busy || running || activeMarkdown === undefined}
                      onClick={() => setDeleting(activeMeta)}
                    >
                      删除
                    </Button>
                  </div>
                </header>
              )}

              {!showReport && activeMarkdown !== undefined && (
                <>
                  {journal.selectedNote?.insights?.partial && (
                    <p className="text-label text-fg-muted">
                      这篇笔记只覆盖部分记录，统计仅供参考。
                    </p>
                  )}
                  {related.length > 0 && (
                    <div
                      role="group"
                      aria-label="同一时段的笔记"
                      className="flex flex-wrap items-center gap-1"
                    >
                      <span className="text-label text-fg-muted">
                        查看这段时间的
                      </span>
                      {related.map(([period, label]) => (
                        <Button
                          key={period}
                          size="sm"
                          variant="ghost"
                          onClick={() => switchPeriod(period)}
                        >
                          {label}
                        </Button>
                      ))}
                    </div>
                  )}
                </>
              )}
              {activeMarkdown !== undefined ? (
                <JournalDocument
                  key={JSON.stringify([
                    plugin.digest,
                    plugin.epoch,
                    grantRevision,
                    activeMeta.noteId,
                    journal.imageAccess,
                    journal.sessionAccess,
                    showReport,
                  ])}
                  plugin={plugin}
                  slotOrViewId={slotOrViewId}
                  grantRevision={grantRevision}
                  imageAccess={journal.imageAccess}
                  sessionAccess={journal.sessionAccess}
                  note={activeMeta}
                  markdown={activeMarkdown}
                  onBack={showReport ? () => setShowReport(false) : undefined}
                />
              ) : (
                <p role="status" className="text-body text-fg-muted">
                  正在读取笔记正文…
                </p>
              )}
            </div>
          ) : (
            <div className="flex h-full min-h-64 flex-col items-center justify-center gap-2 text-center">
              <p className="text-body font-medium text-fg-default">
                {calendar && !visibleNotes.length
                  ? "这个周期还没有笔记"
                  : "从左侧时间树选择一篇活动笔记"}
              </p>
              <p className="max-w-md text-label text-fg-muted">
                选择整理引擎并确认发送范围后，即可手动生成笔记或设置定时整理。在「插件设置」中可以更改发送范围和保存位置。
              </p>
            </div>
          )}
        </article>
      </div>

      {settingsOpen && (
        <JournalSettings
          plugin={plugin}
          snapshot={{ journal, grantRevision, refresh: onRefresh }}
          onClose={() => setSettingsOpen(false)}
        />
      )}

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
