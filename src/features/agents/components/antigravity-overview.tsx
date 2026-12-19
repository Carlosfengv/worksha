import { useRef, useState } from "react";
import { Button } from "@/components/ui/button";
import { domainApi } from "@/features/domain/api";
import { unifiedFactsResource } from "@/features/domain/queries";
import { agentOnboardingApi } from "@/features/plugins/api";
import { ANTIGRAVITY_PLUGIN_ID } from "@/features/plugins/bundled-sources";
import { useBackendReadEpoch } from "@/shared/hooks/use-backend-read-epoch";
import { useSharedQuery } from "@/shared/hooks/use-shared-read";
import { formatDateTime } from "@/shared/lib/date-time";
import type {
  FactPage,
  ResponseCandidate,
} from "../../../../contracts/domain/facts/types";
import { Stat } from "./agent-detail-layout";
import { AntigravityCli } from "./antigravity-cli";

type Client = { sourceId: string; productId: string };
const count = (value?: string | null) =>
  value == null ? "未知" : BigInt(value).toLocaleString("zh-CN");
const scopeFor = (sourceId: string) => ({
  kind: "external" as const,
  sourceIds: [sourceId],
});

function currentPage(page: FactPage, { sourceId, productId }: Client) {
  const state = page.sourceStates.find((s) => s.sourceId === sourceId);
  return (
    page.appliedQuery.productId === productId &&
    state?.authorization === "authorized" &&
    state.freshness === "current" &&
    state.coverage !== "unavailable"
  );
}

function Models({ page }: { page: FactPage }) {
  const models = new Map<string, ResponseCandidate[]>();
  for (const row of page.items) {
    if (row.value.kind !== "response") continue;
    const call = row.value.value;
    if (!call.occurredAt) continue;
    const name = call.model || "模型未知";
    const group = models.get(name) ?? [];
    group.push(call);
    models.set(name, group);
  }
  if (!models.size)
    return (
      <p className="text-label text-fg-muted">
        暂无带时间的模型调用，无法比较用量。
      </p>
    );
  return (
    <section className="space-y-2" aria-label="模型用量趋势">
      <h3 className="text-body font-medium">模型用量趋势</h3>
      <dl className="space-y-1.5 text-label">
        {Array.from(models, ([model, calls]) => {
          const [latest, before] = calls;
          const a = latest.usage.totalTokens,
            b = before?.usage.totalTokens;
          const delta =
            a != null &&
            b != null &&
            latest.model &&
            Date.parse(latest.occurredAt!) > Date.parse(before.occurredAt!)
              ? BigInt(a) - BigInt(b)
              : null;
          const total = calls.every((c) => c.usage.totalTokens != null)
            ? calls
                .reduce((n, c) => n + BigInt(c.usage.totalTokens!), 0n)
                .toLocaleString("zh-CN")
            : "未知";
          return (
            <div
              key={model}
              className="flex flex-wrap justify-between gap-x-3 gap-y-1"
            >
              <dt className="break-all">{model}</dt>
              <dd className="flex flex-wrap gap-x-3 text-fg-muted tabular-nums">
                <span>
                  {calls.length} 次 · 合计 {total} Token
                </span>
                <span>最近一次 {count(a)} Token</span>
                <span>
                  {delta === null
                    ? "暂无可比用量"
                    : delta === 0n
                      ? "与上次持平"
                      : "较上次 " +
                        (delta > 0n ? "+" : "") +
                        delta.toLocaleString("zh-CN") +
                        " Token"}
                </span>
              </dd>
            </div>
          );
        })}
      </dl>
      <p className="text-label text-fg-subtle">
        趋势取本端最近一页的带时间记录，最多 40 次。只比较同一模型相邻两次调用。
      </p>
    </section>
  );
}

function ClientSummary(client: Client) {
  const read = useSharedQuery(unifiedFactsResource, {
    scope: scopeFor(client.sourceId),
    productId: client.productId,
    kind: "response",
  });
  const page = read.data;
  const summary = page?.sourceSummaries.find(
    (s) => s.sourceId === client.sourceId,
  );
  if (read.loading) return <p role="status">正在核对当前客户端…</p>;
  if (read.error || !page || !summary || !currentPage(page, client))
    return (
      <p role="status" className="text-label text-fg-muted">
        {read.error ||
          "当前客户端的快照尚未就绪或已过期，请在连接与观测中刷新。归属不明的会话不计入本端。"}
      </p>
    );
  return (
    <>
      <div className="flex flex-wrap items-center justify-between gap-2">
        <span className="text-label text-fg-muted">
          本端统计 · 查询于 {formatDateTime(page.asOf)}
        </span>
        <Button
          size="sm"
          variant="tertiary"
          onClick={() => void read.invalidate()}
        >
          刷新统计
        </Button>
      </div>
      <dl className="grid grid-cols-2 gap-3 lg:grid-cols-4">
        <Stat label="本端会话" value={count(summary.sessions.records)} />
        <Stat label="模型调用" value={count(summary.responses.records)} />
        <Stat
          label="调用 Token"
          value={count(summary.responses.usage.totalTokens)}
        />
        <Stat label="MCP 执行" value={count(summary.mcpExecutions)} />
      </dl>
      <p className="text-label text-fg-muted">
        已关联 {count(summary.projects)} 个项目，来源报告成功写入{" "}
        {count(summary.successfulWriteReports)} 次。交付物另行核验写入回执。
        同一快照最多保留 64 个会话，正文按需加载，每页最多 40 条记录。
        {summary.coverage === "partial" && "来源快照中有部分会话记录不完整。"}
      </p>
      <Models page={page} />
    </>
  );
}

async function compareHistory(client: Client) {
  const history = await agentOnboardingApi.readAntigravityHistory();
  const observed = new Set<string>();
  let cursor: string | null = null,
    snapshotToken: string | null = null;
  // The bridge keeps at most 64 sessions. Keep a fixed snapshot across pages.
  for (let i = 0; i < 64; i++) {
    const page: FactPage = await domainApi.facts({
      scope: scopeFor(client.sourceId),
      productId: client.productId,
      kind: "session",
      cursor,
      snapshotToken,
    });
    if (!currentPage(page, client))
      throw new Error("无法读取已授权的当前 CLI 快照，请刷新来源。");
    for (const row of page.items)
      if (row.value.kind === "session")
        observed.add(row.value.value.nativeId.toLowerCase());
    cursor = page.nextCursor ?? null;
    snapshotToken = page.snapshotToken;
    if (!cursor) break;
  }
  if (cursor) throw new Error("会话快照超出核对范围。");
  const matched = history.ids.filter((id) => observed.has(id)).length;
  return (
    formatDateTime(history.observedAtMs) +
    " · CLI 目录" +
    (history.limited ? "（最多 100 条）" : "") +
    "共核对 " +
    history.ids.length +
    " 条，当前快照匹配 " +
    matched +
    " 条，未匹配 " +
    (history.ids.length - matched) +
    " 条。"
  );
}

function Inspect({ client, history }: { client: Client; history: boolean }) {
  const [rule, setRule] = useState<{ name: string; text: string } | null>(null);
  const epoch = useBackendReadEpoch();
  const [readEpoch, setReadEpoch] = useState(epoch);
  const [comparison, setComparison] = useState("");
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(false);
  const lock = useRef(false);
  const run = async (mode: "rule" | "history") => {
    if (lock.current) return;
    lock.current = true;
    setReadEpoch(epoch);
    setBusy(true);
    setError("");
    setRule(null);
    setComparison("");
    try {
      if (mode === "rule")
        setRule(await agentOnboardingApi.previewAntigravityRule());
      else setComparison(await compareHistory(client));
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e));
    } finally {
      lock.current = false;
      setBusy(false);
    }
  };
  return (
    <section className="space-y-2 text-label" aria-label="只读核对">
      <div className="flex flex-wrap gap-2">
        <Button
          variant="tertiary"
          size="sm"
          disabled={busy}
          onClick={() => void run("rule")}
        >
          选择规则文件预览
        </Button>
        {history && (
          <Button
            variant="tertiary"
            size="sm"
            disabled={busy}
            onClick={() => void run("history")}
          >
            核对 CLI 历史目录
          </Button>
        )}
      </div>
      <p className="text-fg-muted">
        可选 AGENTS.md、GEMINI.md 或官方规则目录下的
        Markdown。只显示文本，不解析引用或执行指令。
        {history && "目录核对仅按会话 ID 匹配，不导入历史正文。"}
      </p>
      {busy && <p role="status">正在读取…</p>}
      {readEpoch === epoch && error && <p role="alert">{error}</p>}
      {readEpoch === epoch && comparison && <p role="status">{comparison}</p>}
      {readEpoch === epoch && rule && (
        <div className="space-y-2">
          <div className="flex items-center justify-between gap-2">
            <span className="break-all">{rule.name}</span>
            <Button size="sm" variant="tertiary" onClick={() => setRule(null)}>
              关闭预览
            </Button>
          </div>
          <pre className="max-h-64 overflow-auto whitespace-pre-wrap break-words rounded-lg border border-border p-3">
            {rule.text || "文件为空"}
          </pre>
        </div>
      )}
    </section>
  );
}

export function AntigravityOverview({
  unified,
  fresh,
  nativeHistory,
  ...client
}: Client & { unified: boolean; fresh: boolean; nativeHistory: boolean }) {
  const cli = client.productId === ANTIGRAVITY_PLUGIN_ID + ":cli";
  return (
    <>
      {unified && !fresh ? (
        <p className="text-label text-fg-muted">
          快照尚未就绪或已过期，请在连接与观测中刷新。
        </p>
      ) : unified ? (
        <ClientSummary {...client} />
      ) : (
        <p className="text-label text-fg-muted">
          在连接与观测中授权统一展示后，可查看本端统计和模型趋势。
        </p>
      )}
      {cli && !nativeHistory && <AntigravityCli />}
      {!nativeHistory && (
        <Inspect
          key={[unified, fresh].join(":")}
          client={client}
          history={cli && unified && fresh}
        />
      )}
    </>
  );
}
