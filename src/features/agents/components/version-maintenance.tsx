import { useEffect, useEffectEvent, useRef, useState } from "react";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { agentVersionsApi } from "../api";
import { checkRelease, expired, installations } from "../installations";
import type {
  InstallationGroup,
  VersionPreview,
  VersionProgress,
} from "../types";

const message = (reason: unknown) =>
  reason instanceof Error ? reason.message : String(reason);
const time = (s: string) =>
  new Date(s).toLocaleString("zh-CN", { hour12: false });
const mib = (n: number) => (n / 1048576).toFixed(1) + " MiB";
const results = {
  pending: "执行中",
  interrupted: "已中断",
  succeeded: "成功",
  failed: "失败",
  cancelled: "已取消",
};

function scope(group: InstallationGroup) {
  switch (group.agentId) {
    case "codex":
      return "安装独立 Codex CLI 和运行资源。可从访达定位并在终端使用该路径。安装校验不会启动 Codex，也不改变桌面应用或终端默认版本。";
    case "dsh":
      return "安装完整的 DeepSeek Harness 应用，可从访达打开。保留原应用和已有数据，不启用桥接插件。不同版本可能共用用户数据。";
    case "antigravity":
      return "安装独立 agy。已授权的额度查询将使用所选 CLI。保留桌面应用和原有登录配置，安装不会授予查询权限。";
    default:
      return "仅更改 Worksha 下次任务的首选。保留旧程序，不修改全局安装、Shell 或已运行的进程。版本变更后，活动笔记可能需要重新授权。";
  }
}

function Confirmation({
  group,
  view,
  busy,
  confirm,
  cancel,
}: {
  group: InstallationGroup;
  view: VersionPreview;
  busy: boolean;
  confirm: () => void;
  cancel: () => void;
}) {
  return (
    <section
      className="space-y-3 rounded-lg border border-border p-4"
      aria-label="版本变更预览"
    >
      <h3 className="text-title font-medium">{view.action}预览</h3>
      <dl className="grid grid-cols-[auto_1fr] gap-x-4 gap-y-2 wrap-anywhere text-label">
        <dt className="text-fg-muted">当前首选</dt>
        <dd>
          {view.from}
          {view.fromPath && (
            <p className="font-mono text-fg-muted">{view.fromPath}</p>
          )}
        </dd>
        <dt className="text-fg-muted">目标</dt>
        <dd>
          {view.to}
          {view.path && <p className="font-mono text-fg-muted">{view.path}</p>}
        </dd>
        <dt className="text-fg-muted">来源</dt>
        <dd>
          {view.source}
          {view.size !== null && " · 解包约 " + mib(view.size)}
        </dd>
        {view.integrity && (
          <>
            <dt className="text-fg-muted">包摘要</dt>
            <dd className="font-mono">{view.integrity}</dd>
          </>
        )}
        <dt className="text-fg-muted">预览有效至</dt>
        <dd>{time(view.expiresAt)}</dd>
      </dl>
      {view.warnings.map((note) => (
        <p key={note} className="text-label font-medium">
          {note}
        </p>
      ))}
      <p className="text-label text-fg-muted">{scope(group)}</p>
      <div className="flex flex-wrap justify-end gap-2">
        <Button size="sm" variant="tertiary" disabled={busy} onClick={cancel}>
          取消预览
        </Button>
        <Button size="sm" disabled={busy} onClick={confirm}>
          确认{view.action}
        </Button>
      </div>
    </section>
  );
}

export function VersionMaintenance({
  group,
  initial,
  quick,
  back,
  reload,
}: {
  group: InstallationGroup;
  initial: string;
  quick?: boolean;
  back: () => void;
  reload: () => Promise<void>;
}) {
  const [target, setTarget] = useState(initial);
  const [view, setView] = useState<VersionPreview | null>(null);
  const [pending, setPending] = useState("");
  const [error, setError] = useState("");
  const [job, setJob] = useState(group.activeOperation ?? "");
  const [progress, setProgress] = useState<VersionProgress | null>(null);
  const [retry, setRetry] = useState(0);
  const gate = useRef(false);
  const busy = !!pending || !!job;
  const id = group.agentId;
  const selected = group.installations.find((v) => v.id === group.preferredId);
  const managed =
    selected?.kind === "managed" || selected?.kind === "managedDesktop";
  const latestOnly = group.releases?.some((r) => r.managed && r.latestOnly);
  const refresh = useEffectEvent(reload);
  useEffect(() => {
    if (!job) return;
    let active = true;
    let timer: number | undefined;
    const poll = async () => {
      try {
        const p = await agentVersionsApi.status(id, job);
        if (!active) return;
        setProgress(p);
        if (p.status === "running" || p.status === "cancelling") {
          timer = window.setTimeout(() => void poll(), 750);
        } else {
          setJob("");
          await refresh();
        }
      } catch (reason) {
        if (active)
          setError("状态读取失败，请重新检测以核对结果。" + message(reason));
      }
    };
    void poll();
    return () => {
      active = false;
      window.clearTimeout(timer);
    };
  }, [id, job, retry]);

  const run = async (label: string, fn: () => Promise<void>) => {
    if (gate.current) return;
    gate.current = true;
    setError("");
    setPending(label);
    try {
      await fn();
    } catch (reason) {
      setError(message(reason));
    } finally {
      setPending("");
      gate.current = false;
    }
  };
  const preview = (version: string | null) =>
    void run("正在核对目标版本…", async () => {
      setProgress(null);
      setView(await agentVersionsApi.preview(id, group.preferredId, version));
    });
  const started = useRef(false);
  const beginShortcut = useEffectEvent(() => {
    if (started.current || !quick || job) return;
    started.current = true;
    if (initial) {
      preview(initial);
      return;
    }
    void run("正在查询发布渠道…", async () => {
      await checkRelease(id);
      await reload();
      const current = installations.getSnapshot();
      if (current.error) return;
      const feeds = current.data?.groups
        .find((g) => g.agentId === id)
        ?.releases?.filter((r) => r.managed);
      // OpenCode has two active release lines. Let the user choose one.
      if (feeds?.length === 1 && feeds[0].latest && !expired(feeds[0])) {
        setView(
          await agentVersionsApi.preview(
            id,
            group.preferredId,
            feeds[0].latest,
          ),
        );
      }
    });
  });
  useEffect(() => {
    beginShortcut();
  }, []);
  const apply = (p: VersionPreview) =>
    void run("正在提交…", async () => {
      setView(null);
      try {
        const res = await agentVersionsApi.apply(id, p.id);
        setProgress(res);
        setJob(p.id);
      } catch (reason) {
        await reload();
        throw reason;
      }
    });
  return (
    <div className="space-y-4">
      <div className="flex flex-wrap items-center gap-2">
        <Button
          variant="tertiary"
          size="sm"
          disabled={!!pending}
          onClick={back}
        >
          {quick ? "返回列表" : "返回清单"}
        </Button>
        <h3 className="flex-1 text-title font-medium">{group.name}</h3>
        {!view && (
          <Button
            variant="secondary"
            size="sm"
            disabled={busy}
            onClick={() =>
              void run("正在查询发布渠道…", async () => {
                await checkRelease(id);
                await reload();
              })
            }
          >
            在线查新
          </Button>
        )}
      </div>
      {pending && (
        <p role="status" className="text-label text-fg-muted">
          {pending}
        </p>
      )}
      {error && (
        <p role="alert" className="text-label">
          {error}
        </p>
      )}
      {job && error && (
        <Button
          size="sm"
          variant="secondary"
          onClick={() => {
            setError("");
            setRetry((n) => n + 1);
          }}
        >
          重新读取状态
        </Button>
      )}
      {progress && (
        <div className="flex flex-wrap items-center gap-2 rounded-lg border border-border p-3 text-label">
          <Badge
            status={
              progress.status === "succeeded"
                ? "success"
                : progress.status === "failed"
                  ? "warning"
                  : "neutral"
            }
          >
            {progress.status === "succeeded"
              ? "已完成"
              : progress.status === "failed"
                ? "未完成"
                : progress.status === "cancelled"
                  ? "已取消"
                  : "执行中"}
          </Badge>
          <span className="flex-1" role="status">
            {progress.message}
            {job && progress.bytes > 0
              ? " · 已下载 " + mib(progress.bytes)
              : ""}
          </span>
          {progress.cancellable && job && (
            <Button
              size="sm"
              variant="secondary"
              disabled={!!pending}
              onClick={() =>
                void run("正在取消…", async () => {
                  setProgress(await agentVersionsApi.cancel(id, job));
                })
              }
            >
              取消操作
            </Button>
          )}
        </div>
      )}
      {view ? (
        <Confirmation
          group={group}
          view={view}
          busy={busy}
          confirm={() => apply(view)}
          cancel={() => setView(null)}
        />
      ) : (
        <>
          {group.canChoose && (
            <div className="space-y-3 rounded-lg border border-border p-3">
              <div className="flex flex-wrap items-center gap-2">
                <span className="flex-1 text-label">
                  {group.taskCli === false ? "受管首选" : "任务首选"} ·{" "}
                  {selected
                    ? selected.channel + " " + (selected.version ?? "版本未知")
                    : group.preferredId
                      ? "首选已失效"
                      : "自动选择"}
                </span>
                {managed && (
                  <Button
                    size="sm"
                    variant="secondary"
                    disabled={busy}
                    onClick={() =>
                      void run("正在复核受管版本…", () =>
                        agentVersionsApi.reveal(id, selected.id),
                      )
                    }
                  >
                    在访达中显示
                  </Button>
                )}
                {group.rollback && (
                  <Button
                    size="sm"
                    variant="secondary"
                    disabled={busy}
                    onClick={() => preview(null)}
                  >
                    回滚至{group.rollback}
                  </Button>
                )}
              </div>
              {managed && (
                <p className="font-mono text-label wrap-anywhere text-fg-muted">
                  {selected.path}
                </p>
              )}
              {group.taskCli === false && (
                <p className="text-label text-fg-muted">{scope(group)}</p>
              )}
              {latestOnly ? (
                initial &&
                selected?.version !== initial && (
                  <Button
                    size="sm"
                    disabled={busy}
                    onClick={() => preview(initial)}
                  >
                    预览切换至 {initial}
                  </Button>
                )
              ) : (
                <form
                  className="flex flex-wrap items-center gap-2"
                  onSubmit={(e) => {
                    e.preventDefault();
                    if (!busy && target.trim()) preview(target.trim());
                  }}
                >
                  <label className="text-label" htmlFor="managed-version">
                    指定版本
                  </label>
                  <div className="min-w-36 flex-1">
                    <Input
                      id="managed-version"
                      placeholder={
                        id === "codex"
                          ? "例如 0.177.4"
                          : id === "claude"
                            ? "例如 2.1.310"
                            : "例如 1.18.13 或 2.4.5"
                      }
                      value={target}
                      onChange={(e) => setTarget(e.target.value)}
                      disabled={busy}
                      maxLength={40}
                      autoComplete="off"
                    />
                  </div>
                  <Button
                    type="submit"
                    size="sm"
                    disabled={busy || !target.trim()}
                  >
                    预览安装或切换
                  </Button>
                </form>
              )}
              <p className="text-label text-fg-muted">
                {latestOnly
                  ? "在线查新后可安装当前发布版。"
                  : id === "codex"
                    ? "可指定带有完整运行清单的 0.x 正式版。"
                    : "可升级或降级到指定正式版。未安装的版本需要联网核对。"}
                已受管的版本可离线切换。
              </p>
            </div>
          )}
          <section
            aria-label="发布渠道"
            className="divide-y divide-border-subtle"
          >
            {group.releases?.map((r) => (
              <div key={r.source} className="space-y-1 py-3">
                <div className="flex flex-wrap items-center gap-2">
                  <span className="font-medium">{r.label}</span>
                  <span className="font-mono">
                    {r.latest ?? (r.error ? "版本未知" : "尚未查新")}
                  </span>
                  {r.stale && r.latest && (
                    <Badge size="sm" status="warning">
                      已过期
                    </Badge>
                  )}
                  {r.managed && r.latest && !r.stale && (
                    <Button
                      className="ml-auto"
                      variant="secondary"
                      size="sm"
                      disabled={
                        busy || (managed && selected.version === r.latest)
                      }
                      onClick={() => preview(r.latest)}
                    >
                      {group.taskCli === false && !managed
                        ? "预览安装"
                        : "预览"}{" "}
                      {r.latest}
                    </Button>
                  )}
                </div>
                <p className="text-label text-fg-muted">
                  {r.source}
                  {r.checkedAt && " · 上次成功 " + time(r.checkedAt)}
                </p>
                {r.error && (
                  <p className="text-label" role="alert">
                    {r.error}
                  </p>
                )}
                {r.warnings.map((note) => (
                  <p key={note} className="text-label text-fg-muted">
                    {note}
                  </p>
                ))}
                {!r.managed && (
                  <p className="text-label text-fg-muted">
                    {id === "dsh"
                      ? "受管安装仅支持 Apple 芯片的 Mac。"
                      : r.desktop
                        ? "通过桌面应用更新，内嵌 CLI 随应用维护。"
                        : "仅供核对，请通过原安装渠道维护。"}
                  </p>
                )}
              </div>
            ))}
          </section>
          {!!group.operations?.length && (
            <section aria-label="操作记录" className="space-y-2">
              <h4 className="text-label font-medium">最近操作</h4>
              {group.operations.map((op) => (
                <div key={op.id} className="text-label">
                  <p>
                    {op.action} · {op.from} → {op.to} · {results[op.result]}
                  </p>
                  <p className="text-fg-muted">
                    {time(op.at)} · {op.message}
                  </p>
                </div>
              ))}
            </section>
          )}
        </>
      )}
    </div>
  );
}
