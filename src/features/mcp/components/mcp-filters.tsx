import { useAgentDirectory } from "@/shared/hooks/use-agent-directory";
import { useIcon } from "@/lib/icon-context";
import { Button } from "@/components/ui/button";
import {
  Combobox,
  ComboboxContent,
  ComboboxEmpty,
  ComboboxInput,
  ComboboxItem,
  ComboboxList,
  ComboboxTrigger,
} from "@/components/ui/combobox";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
} from "@/components/ui/select";
import {
  InputGroup,
  InputGroupAddon,
  InputGroupButton,
  InputGroupInput,
} from "@/components/ui/input-group";
import { TimeRangeFilter } from "@/shared/ui/time-range-filter";
import { number } from "@/features/sessions/display";
import { defaultFilters, serviceFilters } from "../directory";
import type { McpFilters, McpSnapshot } from "../types";

type ScopeProps = {
  filters: McpFilters;
  change: (patch: Partial<McpFilters>) => void;
};

export function NativeFilters({ filters, change }: ScopeProps) {
  const { agentProducts, familyNames } = useAgentDirectory();
  const products = agentProducts.filter((p) => !p.sourceId);
  return (
    <>
      <Select
        value={filters.agent}
        onValueChange={(agent) => change({ agent })}
      >
        <SelectTrigger aria-label="MCP Agent" wrapperClassName="max-w-full" />
        <SelectContent>
          <SelectItem value="all">全部本机 Agent</SelectItem>
          {familyNames[filters.agent] &&
            !products.some((p) => p.id === filters.agent) && (
              <SelectItem value={filters.agent}>
                {familyNames[filters.agent]}
              </SelectItem>
            )}
          {products.map(({ id, name }) => (
            <SelectItem key={id} value={id}>
              {name}
            </SelectItem>
          ))}
          <SelectItem value="unknown">客户端未知</SelectItem>
          <SelectItem value="claude-unknown">Claude · 客户端未知</SelectItem>
          <SelectItem value="codex-unknown">Codex · 客户端未知</SelectItem>
          <SelectItem value="opencode-unknown">
            OpenCode · 客户端未知
          </SelectItem>
        </SelectContent>
      </Select>
      <TimeRangeFilter
        label="MCP 会话开始范围"
        size="md"
        value={filters.days}
        onChange={(days) => change({ days })}
        presets={[
          ["all", "全部会话"],
          ["7", "最近 7 天开始的会话"],
          ["30", "最近 30 天开始的会话"],
        ]}
      />
    </>
  );
}

export function DirectoryFilters({
  filters,
  change,
  search,
  setSearch,
  filter,
  setFilter,
  reset,
}: ScopeProps & {
  search: string;
  setSearch: (text: string) => void;
  filter: string;
  setFilter: (filter: string) => void;
  reset: () => void;
}) {
  const Search = useIcon("search");
  const Clear = useIcon("x");
  return (
    <div className="flex flex-wrap items-center gap-2">
      <InputGroup className="min-w-60 flex-1">
        <InputGroupAddon>
          <Search />
        </InputGroupAddon>
        <InputGroupInput
          aria-label="搜索 MCP"
          placeholder="搜索服务、工具、Agent 或项目"
          value={search}
          onChange={(event) => setSearch(event.target.value)}
          onKeyDown={(event) => {
            if (event.key === "Escape") setSearch("");
          }}
        />
        {search && (
          <InputGroupAddon align="inline-end">
            <InputGroupButton
              iconOnly
              aria-label="清空关键词"
              onClick={() => setSearch("")}
            >
              <Clear size={14} />
            </InputGroupButton>
          </InputGroupAddon>
        )}
      </InputGroup>
      <Select value={filter} onValueChange={setFilter}>
        <SelectTrigger aria-label="筛选服务" className="min-w-32" />
        <SelectContent>
          {Object.entries(serviceFilters).map(([value, label]) => (
            <SelectItem key={value} value={value}>
              {label}
            </SelectItem>
          ))}
        </SelectContent>
      </Select>
      <NativeFilters filters={filters} change={change} />
      {(filter !== "all" ||
        Object.values(filters).some((value) => value !== "all")) && (
        <Button variant="ghost" size="sm" onClick={reset}>
          重置筛选
        </Button>
      )}
    </div>
  );
}

function FacetFilter({
  label,
  items,
  value,
  onChange,
}: {
  label: string;
  items: {
    id: string;
    label: string;
    callCount?: number;
    errorCount?: number;
  }[];
  value: string;
  onChange: (id: string) => void;
}) {
  const options = new Map(items.map((item) => [item.id, item]));
  const name = (id: string) =>
    id === "all"
      ? `全部${label}`
      : (options.get(id)?.label ?? `所选${label} · 当前范围无记录`);
  return (
    <Combobox<string>
      items={["all", ...options.keys()]}
      limit={200}
      value={value}
      itemToStringLabel={name}
      onValueChange={(id) => {
        if (id) onChange(id);
      }}
    >
      <ComboboxTrigger
        className="min-w-32 max-w-48"
        aria-label={`筛选 MCP ${label}`}
        title={name(value)}
      >
        {name(value)}
      </ComboboxTrigger>
      <ComboboxContent className="w-80">
        <ComboboxInput
          aria-label={`搜索${label}`}
          placeholder={`搜索${label}`}
          showTrigger={false}
        />
        <ComboboxEmpty>没有匹配的{label}</ComboboxEmpty>
        <ComboboxList>
          {(id: string) => {
            const item = options.get(id);
            return (
              <ComboboxItem key={id} value={id}>
                <span
                  className="flex min-w-0 items-center justify-between gap-2"
                  title={name(id)}
                >
                  <span className="truncate">{name(id)}</span>
                  {item?.callCount != null && (
                    <span className="shrink-0 text-label text-fg-muted">
                      {number(item.callCount)} 次
                      {item.errorCount
                        ? ` · ${number(item.errorCount)} 次报错`
                        : ""}
                    </span>
                  )}
                </span>
              </ComboboxItem>
            );
          }}
        </ComboboxList>
      </ComboboxContent>
    </Combobox>
  );
}

export function CallFilters({
  filters,
  change,
  facets,
}: ScopeProps & { facets: McpSnapshot["facets"] }) {
  return (
    <div className="flex min-w-0 flex-wrap items-center gap-2">
      <FacetFilter
        label="工具"
        value={filters.tool}
        items={facets.tools ?? []}
        onChange={(tool) => change({ tool })}
      />
      <Select
        value={filters.outcome}
        onValueChange={(outcome) => change({ outcome })}
      >
        <SelectTrigger aria-label="筛选 MCP 结果" className="min-w-28" />
        <SelectContent>
          <SelectItem value="all">全部结果</SelectItem>
          <SelectItem value="error">仅报错</SelectItem>
          <SelectItem value="returned">已返回</SelectItem>
        </SelectContent>
      </Select>
      <FacetFilter
        label="模型"
        value={filters.model}
        items={facets.models}
        onChange={(model) => change({ model })}
      />
      <FacetFilter
        label="项目"
        value={filters.project}
        items={facets.projects}
        onChange={(project) => change({ project })}
      />
      {Object.values(filters).some((value) => value !== "all") && (
        <Button
          variant="ghost"
          size="sm"
          onClick={() => change(defaultFilters)}
        >
          清除调用筛选
        </Button>
      )}
    </div>
  );
}
