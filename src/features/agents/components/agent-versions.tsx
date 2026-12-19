import { useLayoutEffect, useMemo, useRef, useState } from "react";
import type { ColumnDef } from "@tanstack/react-table";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import { DataTable, useDataTable } from "@/shared/ui/data-table";
import { agentVersionsApi } from "../api";
import { useSharedRead } from "@/shared/hooks/use-shared-read";
import { checkReleases, installations } from "../installations";
import { VersionMaintenance } from "./version-maintenance";
import type { AgentInstallation, InstallationGroup } from "../types";

const kinds = {
  cli: "独立 CLI",
  bundled: "内嵌 CLI",
  desktop: "桌面应用",
  managed: "受管 CLI",
  managedDesktop: "受管桌面应用",
};
const updateLabels = {
  current: "与发布版本一致",
  ahead: "高于参考版本",
  stale: "参考版本已过期",
  update: "有更新",
  preview: "有更新 · 预发布版",
};
type Row = {
  group: InstallationGroup;
  item?: AgentInstallation;
  first: boolean;
};

function Installations({
  groups,
  busy,
  select,
  manage,
}: {
  manage: (group: InstallationGroup, initial?: string) => void;
  groups: InstallationGroup[];
  busy: boolean;
  select: (group: InstallationGroup, item?: AgentInstallation) => void;
}) {
  const rows = useMemo(
    () =>
      groups.flatMap((group): Row[] =>
        group.installations.length
          ? group.installations.map((item, index) => ({
              group,
              item,
              first: index === 0,
            }))
          : [{ group, first: true }],
      ),
    [groups],
  );
  const columns = useMemo<ColumnDef<Row>[]>(
    () => [
      {
        id: "agent",
        header: "客户端",
        size: 155,
        cell: ({
          row: {
            original: { group, item, first },
          },
        }) => (
          <div className="space-y-1 whitespace-normal">
            <p className="font-medium">{group.name}</p>
            {item && (
              <p className="text-label text-fg-muted">{kinds[item.kind]}</p>
            )}
            {first && group.installations.length > 1 && (
              <Badge size="sm">{group.installations.length} 处安装</Badge>
            )}
            {first && group.releases?.length ? (
              <div>
                <Button
                  size="sm"
                  variant="tertiary"
                  disabled={busy}
                  onClick={() => manage(group)}
                >
                  {group.activeOperation
                    ? "查看进度"
                    : group.canChoose
                      ? group.taskCli === false
                        ? "安装与升级"
                        : "更新与回滚"
                      : "检查更新"}
                </Button>
                {group.releases.some((r) => r.error) && (
                  <p className="text-label text-fg-muted">部分渠道查新失败</p>
                )}
              </div>
            ) : null}
            {first && group.history && (
              <p className="text-label text-fg-muted">支持原生历史</p>
            )}
          </div>
        ),
      },
      {
        id: "version",
        header: "磁盘版本与来源",
        size: 330,
        cell: ({
          row: {
            original: { item },
          },
        }) =>
          item ? (
            <div className="min-w-0 space-y-1 whitespace-normal wrap-anywhere">
              <div className="flex flex-wrap items-center gap-1.5">
                <span className="font-mono">{item.version ?? "版本未知"}</span>
                <span className="text-label text-fg-muted">{item.channel}</span>
                {item.onPath && (
                  <Badge size="sm" title="后台继承的 PATH 中首先命中的入口">
                    PATH 首选
                  </Badge>
                )}
              </div>
              {item.update && (
                <div className="text-label text-fg-muted">
                  <Badge
                    size="sm"
                    status={
                      item.update.status === "update" ? "success" : "neutral"
                    }
                  >
                    {updateLabels[item.update.status]} {item.update.version}
                  </Badge>
                </div>
              )}
              {!item.executable && (
                <Badge status="warning" size="sm">
                  不可执行
                </Badge>
              )}
              {item.belowBaseline && (
                <Badge status="warning" size="sm">
                  低于验证基线 {item.baseline}
                </Badge>
              )}
              <p className="font-mono text-label text-fg-muted">{item.path}</p>
              <p className="text-label text-fg-muted">
                {item.matchedProcesses === null
                  ? "运行状态未知"
                  : item.matchedProcesses > 0
                    ? "匹配到 " + item.matchedProcesses + " 个进程"
                    : "未匹配到进程"}
              </p>
              {item.target !== item.path && (
                <p className="text-label text-fg-muted">
                  实际目标 {item.target}
                </p>
              )}
              {item.aliases.map((alias) => (
                <p key={alias} className="text-label text-fg-muted">
                  同一入口 {alias}
                </p>
              ))}
              {item.parent && (
                <p className="text-label text-fg-muted">
                  所属应用 {item.parent}
                </p>
              )}
              {item.version && (
                <p className="text-label text-fg-subtle">
                  依据 {item.evidence}
                </p>
              )}
              {item.bridges.map((bridge) => (
                <p key={bridge.name} className="text-label text-fg-muted">
                  {bridge.matches === false && (
                    <Badge status="warning" size="sm">
                      版本不匹配
                    </Badge>
                  )}{" "}
                  随附{bridge.name} {bridge.version} 要求 DSH{" "}
                  {bridge.requirement}
                </p>
              ))}
            </div>
          ) : (
            <span className="text-fg-subtle">未发现安装</span>
          ),
      },
      {
        id: "workbench",
        header: "首选版本",
        size: 130,
        cell: ({
          row: {
            original: { group, item, first },
          },
        }) => {
          const missing =
            group.preferredId &&
            !group.installations.some(
              (i) => i.id === group.preferredId && i.selectable,
            );
          const showPreference =
            group.preferredId && !missing
              ? item?.id === group.preferredId
              : first;
          return (
            <div className="flex flex-col items-start gap-1 whitespace-normal">
              {first && missing && (
                <p role="alert" className="text-label">
                  首选版本已失效
                </p>
              )}
              {item?.selectable && group.canChoose ? (
                item.id === group.preferredId ? (
                  <Badge size="sm" status="success">
                    已选用
                  </Badge>
                ) : (
                  <Button
                    variant="secondary"
                    size="sm"
                    disabled={busy || !!group.activeOperation}
                    onClick={() =>
                      item.kind === "managed" || item.kind === "managedDesktop"
                        ? manage(group, item.version ?? "")
                        : select(group, item)
                    }
                  >
                    {item.kind === "managed" || item.kind === "managedDesktop"
                      ? "预览切换"
                      : "设为首选"}
                  </Button>
                )
              ) : (
                <span className="text-label text-fg-subtle">仅查看</span>
              )}
              {showPreference &&
                group.canChoose &&
                (group.preferredId ? (
                  <Button
                    variant="tertiary"
                    size="sm"
                    disabled={busy || !!group.activeOperation}
                    onClick={() => select(group)}
                  >
                    恢复自动
                  </Button>
                ) : (
                  <p className="text-label text-fg-muted">自动选择</p>
                ))}
            </div>
          );
        },
      },
    ],
    [busy, select, manage],
  );
  const { table } = useDataTable({
    data: rows,
    columns,
    getRowId: ({ group, item }) => group.agentId + "-" + (item?.id ?? "empty"),
    manualPagination: true,
    enableRowSelection: false,
    enableSorting: false,
    enableHiding: false,
  });
  return (
    <DataTable
      table={table}
      aria-label="本机安装清单"
      showPagination={false}
      emptyMessage="未发现匹配的客户端"
    />
  );
}

export function AgentVersions({
  agentId,
  shortcut,
}: {
  agentId?: string;
  shortcut?: { label?: string; version?: string };
}) {
  const [open, setOpen] = useState(false);
  const {
    data: inventory,
    error: listError,
    loading,
    invalidate,
  } = useSharedRead(installations, open);
  const [all, setAll] = useState(!agentId);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const gate = useRef(false);
  const [panel, setPanel] = useState<{
    id: string;
    initial: string;
    quick?: boolean;
  } | null>(null);
  const [checking, setChecking] = useState(false);
  const [failedChecks, setFailedChecks] = useState<string[]>([]);
  const dialog = useRef<HTMLDivElement>(null);
  useLayoutEffect(() => {
    if (panel) dialog.current?.scrollTo({ top: 0 });
  }, [panel]);
  const groups =
    inventory?.groups.filter((g) => all || g.agentId === agentId) ?? [];
  const selected = groups.find((g) => g.agentId === panel?.id);
  const load = async (
    group?: InstallationGroup,
    item?: AgentInstallation,
    online = false,
  ) => {
    if (gate.current) return;
    gate.current = true;
    setBusy(true);
    setError("");
    setFailedChecks([]);
    try {
      if (online) {
        setChecking(true);
        setFailedChecks(
          await checkReleases(groups.filter((g) => g.releases?.length)),
        );
      }
      if (group)
        await agentVersionsApi.select({
          agentId: group.agentId,
          expectedId: group.preferredId,
          installationId: item?.id ?? null,
        });
      await invalidate();
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e));
    } finally {
      gate.current = false;
      setChecking(false);
      setBusy(false);
    }
  };
  return (
    <>
      {(!shortcut || shortcut.label) && (
        <Button
          size="sm"
          variant={agentId ? "tertiary" : "secondary"}
          onClick={(event) => {
            event.stopPropagation();
            setAll(!agentId);
            setError("");
            setFailedChecks([]);
            setPanel(
              shortcut && agentId
                ? {
                    id: agentId,
                    initial: shortcut.version ?? "",
                    quick: true,
                  }
                : null,
            );
            setOpen(true);
          }}
        >
          {shortcut?.label ?? "版本管理"}
        </Button>
      )}
      <Dialog
        open={open}
        onOpenChange={(next) => {
          setOpen(next);
          if (!next) void installations.invalidate();
        }}
      >
        <DialogContent
          ref={dialog}
          size="lg"
          className="max-h-[85vh] max-w-4xl overflow-y-auto"
        >
          <DialogHeader>
            <DialogTitle>Agent 版本管理</DialogTitle>
            <DialogDescription>
              受管版本单独安装到 Worksha 数据目录，保留原有安装、Shell
              和运行中的进程。不同客户端的使用范围见变更预览。运行中版本尚未核验。
            </DialogDescription>
          </DialogHeader>
          {selected && panel ? (
            <VersionMaintenance
              key={selected.agentId}
              group={selected}
              initial={panel.initial}
              quick={panel.quick}
              back={() => {
                if (shortcut) {
                  setOpen(false);
                  void invalidate();
                  return;
                }
                setPanel(null);
                void load();
              }}
              reload={() => load()}
            />
          ) : (
            <>
              <div className="flex flex-wrap items-center gap-2">
                {agentId && (
                  <Button
                    variant="tertiary"
                    size="sm"
                    onClick={() => setAll(!all)}
                  >
                    {all ? "仅当前 Agent" : "查看全部"}
                  </Button>
                )}
                <span className="flex-1 text-label text-fg-muted" role="status">
                  {checking
                    ? "正在查询发布渠道…"
                    : busy || loading
                      ? "正在核对本机安装…"
                      : inventory
                        ? "上次核对 " +
                          new Date(inventory.checkedAt).toLocaleTimeString()
                        : "尚未读取"}
                </span>
                {groups.some((g) => g.releases?.length) && (
                  <Button
                    size="sm"
                    disabled={busy}
                    onClick={() => void load(undefined, undefined, true)}
                  >
                    在线查新
                  </Button>
                )}
                <Button
                  variant="secondary"
                  size="sm"
                  disabled={busy}
                  onClick={() => void load()}
                >
                  重新检测
                </Button>
              </div>
              {failedChecks.length > 0 && (
                <p className="text-label text-fg-muted" role="alert">
                  {failedChecks.join("、")} 查新失败，请单独重试。
                </p>
              )}
              {inventory && (
                <Installations
                  groups={groups}
                  manage={(group, initial = "") =>
                    setPanel({ id: group.agentId, initial })
                  }
                  busy={busy || !!error || !!listError || loading}
                  select={(group, item) => void load(group, item)}
                />
              )}
            </>
          )}
          {(error || listError) && (
            <p role="alert" className="text-label text-fg-muted">
              {error || listError}{" "}
              {inventory ? "当前为上次结果，请重新检测。" : ""}
            </p>
          )}
        </DialogContent>
      </Dialog>
    </>
  );
}
