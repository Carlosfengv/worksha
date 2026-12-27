import { useState } from "react";
import { Button } from "@/components/ui/button";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
} from "@/components/ui/select";
import {
  PublishedSources,
  sourceProvides,
} from "@/features/domain/published-sources";
import type { AgentProduct } from "@/shared/types/agent";

export function McpPluginRecords({
  products,
  initialAgent,
}: {
  products: AgentProduct[];
  initialAgent?: string;
}) {
  const [agent, setAgent] = useState(initialAgent ?? "all");
  const [kind, setKind] = useState<"mcp-catalog" | "mcp-execution">(
    "mcp-execution",
  );
  const selected = products.filter((p) => agent === "all" || agent === p.id);
  const missing = selected.filter((p) => !sourceProvides(p, "mcp"));
  return (
    <section aria-label="插件 MCP 记录" className="space-y-3">
      <div className="flex flex-wrap items-center gap-2">
        <Select value={agent} onValueChange={setAgent}>
          <SelectTrigger aria-label="插件 Agent" />
          <SelectContent>
            <SelectItem value="all">全部插件 Agent</SelectItem>
            {products.map((p) => (
              <SelectItem key={p.id} value={p.id}>
                {p.name}
              </SelectItem>
            ))}
          </SelectContent>
        </Select>
        <Select
          value={kind}
          onValueChange={(value) =>
            setKind(value === "mcp-catalog" ? value : "mcp-execution")
          }
        >
          <SelectTrigger aria-label="插件记录类型" />
          <SelectContent>
            <SelectItem value="mcp-execution">工具调用</SelectItem>
            <SelectItem value="mcp-catalog">服务与工具清单</SelectItem>
          </SelectContent>
        </Select>
        <Button asChild size="sm" variant="tertiary">
          <a href="#/plugins?scene=agents">管理来源</a>
        </Button>
      </div>
      <p className="text-label text-fg-muted">
        这里只显示插件提供的记录，单独统计，不计入本机服务目录和调用分析。
      </p>
      {!!missing.length && (
        <p role="status" className="text-body text-fg-muted">
          {missing.map((p) => p.name).join("、")} 的来源插件未提供 MCP
          记录，调用次数未知。
        </p>
      )}
      {selected.length > missing.length && (
        <PublishedSources
          key={agent + kind}
          mode="mcp"
          mcpKind={kind}
          productId={agent === "all" ? undefined : agent}
        />
      )}
    </section>
  );
}
