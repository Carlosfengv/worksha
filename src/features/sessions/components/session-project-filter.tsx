import { useCallback, useState, useSyncExternalStore } from "react";
import { Button } from "@/components/ui/button";
import {
  Combobox,
  ComboboxContent,
  ComboboxInput,
  ComboboxItem,
  ComboboxList,
} from "@/components/ui/combobox";
import {
  capabilityAccessEpoch,
  subscribeCapabilityAccess,
} from "@/shared/lib/capability-access";
import { sessionsApi } from "../api";
import { useNativePage } from "../hooks/use-native-page";

export function SessionProjectFilter({
  value,
  onChange,
  label,
}: {
  value: string | null;
  onChange: (id: string | null) => void;
  label: string;
}) {
  // Text edits search the directory. Only a committed selection filters history.
  const [input, setInput] = useState<string | null>(null);
  const search = input?.trim() ?? "";
  const access = useSyncExternalStore(
    subscribeCapabilityAccess,
    capabilityAccessEpoch,
  );
  const loader = useCallback(
    async (cursor?: string) => {
      const { selected, ...page } = await sessionsApi.projects({
        query: search || undefined,
        selectedId: value ?? undefined,
        cursor,
      });
      return { ...page, summary: { selected, access }, missingCounts: 0 };
    },
    [access, search, value],
  );
  const resource = useNativePage(JSON.stringify([search, value]), loader);
  const data =
    !resource.error && resource.data?.summary?.access === access
      ? resource.data
      : null;
  const selected = data?.summary?.selected;
  const options = new Map(data?.items.map((item) => [item.id, item]));
  const selection = value
    ? (selected?.name ??
      (resource.loading ? "正在读取项目…" : "所选项目暂不可用"))
    : "";
  const message = resource.error
    ? "项目读取失败"
    : !data || (resource.loading && !options.size)
      ? "正在读取项目…"
      : data.coverage === "not_connected"
        ? "暂无已授权的会话来源"
        : !options.size
          ? search
            ? "没有匹配的项目"
            : "暂无可筛选的项目"
          : null;
  return (
    <div className="min-w-32 max-w-48">
      <Combobox<string>
        size="sm"
        items={search ? [...options.keys()] : ["all", ...options.keys()]}
        filter={null}
        value={value}
        inputValue={input ?? selection}
        itemToStringLabel={(id) =>
          id === "all" ? "全部项目" : (options.get(id)?.name ?? selection)
        }
        onOpenChange={(open) => {
          if (!open) setInput(null);
        }}
        onInputValueChange={(text, details) => {
          if (details.reason === "input-change") setInput(text);
        }}
        onValueChange={(id, details) => {
          if (details.reason === "input-change") return;
          setInput(null);
          onChange(id === "all" ? null : id);
        }}
      >
        <ComboboxInput
          aria-label={label}
          title={selected?.path ?? selected?.name ?? "按项目名称或路径搜索"}
          placeholder="全部项目"
          maxLength={2048}
          showClear={Boolean(value)}
          clearAriaLabel="清除项目筛选"
          triggerAriaLabel="展开项目筛选"
        />
        <ComboboxContent className="w-96">
          <ComboboxList>
            {(id: string) => {
              const project = options.get(id);
              return (
                <ComboboxItem
                  key={id}
                  value={id}
                  title={project?.path ?? project?.name}
                >
                  {project ? (
                    <>
                      <span className="block truncate">{project.name}</span>
                      <span className="block truncate font-mono text-label text-fg-subtle">
                        {project.path ?? project.id}
                      </span>
                    </>
                  ) : (
                    "全部项目"
                  )}
                </ComboboxItem>
              );
            }}
          </ComboboxList>
          {(message || data?.coverage === "partial") && (
            <p role="status" className="px-2.5 py-1.5 text-label text-fg-muted">
              {message ?? "部分来源读取不完整，仅显示已识别的项目"}
            </p>
          )}
          {(resource.error || data?.nextCursor) && (
            <Button
              size="sm"
              variant="tertiary"
              loading={resource.loading}
              onMouseDown={(event) => event.preventDefault()}
              onClick={() =>
                void (resource.error ? resource.reload() : resource.loadMore())
              }
            >
              {resource.error ? "重新读取项目" : "加载更多项目"}
            </Button>
          )}
        </ComboboxContent>
      </Combobox>
    </div>
  );
}
