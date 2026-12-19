import { createContext, useContext, useState } from "react";
import { Button } from "@/components/ui/button";
import {
  Combobox,
  ComboboxInput,
  ComboboxContent,
  ComboboxList,
  ComboboxItem,
  ComboboxEmpty,
} from "@/components/ui/combobox";
import { formatDateTime } from "@/shared/lib/date-time";
import type {
  DeliverableChoice,
  DeliverableFileItem,
  DeliverableInventory,
  DeliverablePurpose,
} from "../../../../contracts/plugins/platform/types";

const labels: Record<DeliverablePurpose, string> = {
  delivery: "交付文件",
  project: "项目变更",
  process: "过程文件",
  pending: "待核验",
  history: "历史记录",
};
export type Scope = "main" | "all" | DeliverablePurpose;

export function PurposeFilters({
  scope,
  inventory,
  select,
}: {
  scope: Scope;
  inventory: DeliverableInventory;
  select: (scope: Scope) => void;
}) {
  const counts = inventory.purposes;
  const options: [Scope, string, number][] = [
    ["main", "交付与项目", (counts.delivery ?? 0) + (counts.project ?? 0)],
    ...Object.keys(labels).map((key): [Scope, string, number] => {
      const role = key as DeliverablePurpose;
      return [role, labels[role], counts[role] ?? 0];
    }),
    ["all", "全部文件", Object.values(counts).reduce((n, i) => n + i, 0)],
  ];
  return (
    <div
      role="group"
      aria-label="按文件用途筛选"
      className="flex flex-wrap items-center gap-1"
    >
      {options.map(([id, label, count]) => (
        <Button
          key={id}
          size="sm"
          variant={scope === id ? "primary" : "ghost"}
          aria-pressed={scope === id}
          title={
            id === "main"
              ? "交付文件与项目变更，按不同文件计数"
              : `${label} · ${count} 个文件`
          }
          onClick={() => select(id)}
        >
          {label} {count}
        </Button>
      ))}
    </div>
  );
}

export const ClassificationContext = createContext<{
  files: DeliverableFileItem[];
  busy: boolean;
  showDeliveries: (path: string) => void;
  change: (targetId: string, choice: DeliverableChoice) => void;
} | null>(null);

export function DeliveryShortcut({
  path,
  name,
  count,
}: {
  path: string;
  name?: string | null;
  count: number;
}) {
  const context = useContext(ClassificationContext);
  if (!context || !count) return null;
  return (
    <button
      type="button"
      className="min-w-0 max-w-64 truncate rounded-sm text-left text-label font-medium text-fg-brand hover:underline focus-visible:ring-2 focus-visible:ring-focus-ring"
      title={name ?? path}
      onClick={() => context.showDeliveries(path)}
    >
      {name && count === 1 ? name : `查看 ${count} 份交付文件`}
    </button>
  );
}

export function matchedPurpose(inventory: DeliverableInventory, scope: Scope) {
  const present = Object.entries(inventory.purposes).filter(
    ([key, n]) =>
      n > 0 &&
      (scope === "all" ||
        scope === key ||
        (scope === "main" && (key === "project" || key === "delivery"))),
  );
  if (present.length !== 1) return null;
  const [purpose, n] = present[0];
  return `匹配 ${n} ${purpose === "delivery" ? "份" : "个"}${labels[purpose as DeliverablePurpose]}`;
}

export function PurposeLabel({ file }: { file: DeliverableFileItem }) {
  const info = file.classification;
  if (!info) return null;
  return (
    <span
      className={
        info.purpose === "delivery"
          ? "text-label font-medium text-fg-brand"
          : "text-label text-fg-muted"
      }
      title={info.reason}
    >
      {labels[info.purpose]}
      {info.updatedSinceShare && " · 交付后有更新"}
    </span>
  );
}

export function ClassificationDetails({ file }: { file: DeliverableFileItem }) {
  const context = useContext(ClassificationContext);
  const [next, setNext] = useState<string | null>(null);
  const info = file.classification;
  if (!info) return null;
  const { purpose, targetId, choice } = info;
  const options = new Map<string, string>();
  if (purpose !== "history")
    for (const item of context?.files ?? []) {
      const other = item.classification;
      if (
        other &&
        other.targetId !== targetId &&
        other.purpose === "delivery" &&
        item.parentDir === file.parentDir &&
        item.extension === file.extension
      ) {
        options.set(other.targetId, item.fileName);
      }
    }
  const editable = purpose !== "history";
  return (
    <div className="space-y-2">
      <div className="break-words">
        {info.reason}
        {info.sharedAt && (
          <span className="text-fg-muted">
            {" "}
            · {purpose === "delivery" ? "最近交付线索" : "回复或导出时间"}{" "}
            {formatDateTime(info.sharedAt)}
          </span>
        )}
        {choice?.kind === "separate" && " · 已单独展示"}
      </div>
      {info.previousPaths.map((p) => (
        <div className="select-text break-all text-fg-muted" key={p}>
          原路径 · {p}
        </div>
      ))}
      {editable &&
        /(?:^|[\s._-])(?:v\d+(?:\.\d+)*|final|终稿|最终版)(?=[\s._-]|$)/i.test(
          file.fileName,
        ) && (
          <div className="text-fg-muted">
            文件名含版本标记。确认后续版本后，旧版会保留在历史记录中。
          </div>
        )}
      {context && (
        <div className="flex flex-wrap items-center gap-1">
          {editable && purpose !== "delivery" && (
            <Button
              size="sm"
              variant="secondary"
              disabled={context.busy}
              onClick={() => context.change(targetId, { kind: "deliver" })}
            >
              标记为交付
            </Button>
          )}
          {editable && purpose !== "process" && (
            <Button
              size="sm"
              variant="tertiary"
              disabled={context.busy}
              onClick={() => context.change(targetId, { kind: "process" })}
            >
              移至过程文件
            </Button>
          )}
          {editable && !choice && (
            <Button
              size="sm"
              variant="tertiary"
              disabled={context.busy}
              onClick={() => context.change(targetId, { kind: "separate" })}
            >
              单独展示
            </Button>
          )}
          {choice && (
            <Button
              size="sm"
              variant="secondary"
              disabled={context.busy}
              onClick={() => context.change(targetId, { kind: "automatic" })}
            >
              恢复自动归类
            </Button>
          )}
        </div>
      )}
      {context && options.size > 0 && (
        <div className="flex flex-wrap items-center gap-2">
          <div className="min-w-32 flex-1">
            <Combobox<string>
              items={[...options.keys()]}
              value={next}
              onValueChange={setNext}
              itemToStringLabel={(key) => options.get(key) ?? key}
              limit={100}
            >
              <ComboboxInput
                aria-label="后续版本"
                placeholder="选择同目录的交付文件"
                triggerAriaLabel="选择后续版本"
              />
              <ComboboxContent>
                <ComboboxEmpty>没有匹配的文件</ComboboxEmpty>
                <ComboboxList>
                  {(key: string) => (
                    <ComboboxItem key={key} value={key}>
                      {options.get(key)}
                    </ComboboxItem>
                  )}
                </ComboboxList>
              </ComboboxContent>
            </Combobox>
          </div>
          <Button
            size="sm"
            variant="secondary"
            disabled={context.busy || !next || !options.has(next)}
            onClick={() => {
              if (next)
                context.change(targetId, {
                  kind: "superseded",
                  currentId: next,
                });
            }}
          >
            将本文件归入旧版
          </Button>
        </div>
      )}
    </div>
  );
}
