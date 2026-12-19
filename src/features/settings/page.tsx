import type { Snapshot } from "@/app/types";
import { Badge } from "@/components/ui/badge";
import {
  DetailList,
  DetailListItem,
  DetailListLabel,
  DetailListValue,
} from "@/components/ui/detail-list";
import {
  SegmentedBar,
  ChartLegend,
  chartSeriesColor,
} from "@/components/ui/chart-primitives";
import { bytes } from "@/features/sessions/display";
import { ConnectionEmpty } from "@/shared/ui/connection-empty";
import { SettingsPreferences } from "./components/settings-preferences";
import type { ReactNode } from "react";
import {
  PageBody,
  PageContentHeader,
  PageTitle,
} from "@/components/ui/page-layout";
import { NavItem, NavItemTrigger } from "@/components/ui/nav-item";
import { NavMenu } from "@/components/ui/nav-menu";
import { Button } from "@/components/ui/button";
import { TabItem, Tabs, TabsList } from "@/components/ui/tabs";
import { useIcon } from "@/lib/icon-context";
import { useAppTheme, type AppTheme } from "@/shared/hooks/use-theme";
import { BackendConnection } from "./components/backend-connection";
import { RetentionPreviewPanel } from "./components/retention-preview";
import { NativeTelemetry } from "@/features/agents/components/native-telemetry";
import { RouteArchive } from "./components/route-archive";
import { RequestCapturePreferences } from "./components/request-capture-preferences";
import { NativeStorage } from "./components/native-storage";
import { useSharedRead } from "@/shared/hooks/use-shared-read";
import { createReadResource } from "@/shared/lib/read-resource";
import { settingsApi } from "./api";

const gatewayStatusResource = createReadResource(settingsApi.gatewayStatus);

function SettingsForm({ data }: { data: Snapshot }) {
  const gateway = useSharedRead(gatewayStatusResource);
  return (
    <div className="max-w-3xl space-y-6">
      <section className="space-y-3">
        <h2 className="text-title font-medium">本地数据</h2>
        <DetailList>
          <DetailListItem>
            <DetailListLabel>受控本地 Sidecar 服务</DetailListLabel>
            <DetailListValue>本地服务版本 v{data.version}</DetailListValue>
          </DetailListItem>
          <DetailListItem>
            <DetailListLabel>本机数据存储位置</DetailListLabel>
            <DetailListValue>{data.databasePath}</DetailListValue>
          </DetailListItem>
          <DetailListItem>
            <DetailListLabel>安全访问边界</DetailListLabel>
            <DetailListValue>
              Tauri IPC + Host / Origin / 令牌校验
            </DetailListValue>
          </DetailListItem>
          <DetailListItem>
            <DetailListLabel>常驻局域网网关监听 (lan-gateway)</DetailListLabel>
            <DetailListValue>
              {gateway.error
                ? "待核查"
                : gateway.data
                  ? (gateway.data.listen ?? "未配置监听")
                  : "正在核查"}
            </DetailListValue>
          </DetailListItem>
        </DetailList>
      </section>
    </div>
  );
}

function SqliteStorage({ storage }: { storage: Snapshot["sqliteStorage"] }) {
  const labels = {
    configuration: "配置数据库",
    observation: "观测数据库",
  } as const;
  const items = Object.entries(labels).map(([id, label], index) => ({
    id,
    label,
    value: storage?.[id as keyof typeof labels] ?? null,
    color: chartSeriesColor(id, { colorIndex: index === 0 ? 1 : 2 }),
  }));
  const measured = items.flatMap((item) =>
    item.value == null ? [] : [{ ...item, value: item.value }],
  );
  return (
    <section className="max-w-3xl space-y-3" aria-label="本地 SQLite 存储分布">
      <h2 className="text-title font-medium">本地 SQLite 存储分布</h2>
      {measured.length > 0 && (
        <SegmentedBar
          mode="distribution"
          segments={measured}
          valueText="已测量的 SQLite 文件大小"
        />
      )}
      <ChartLegend
        items={items.map((item) => ({
          ...item,
          value: item.value == null ? "未知" : bytes(item.value),
        }))}
      />
      <p className="text-label text-fg-muted">
        统计本机配置与观测数据库及其 WAL、SHM 文件。
      </p>
    </section>
  );
}

const allSections = [
  ["preferences", "外观与捕获偏好"],
  ["telemetry", "OTel 遥测与回溯"],
  ["storage", "存储与留存预览"],
  ["iam", "账号管理与 IAM"],
  ["connection", "本机连接诊断与常驻网关"],
] as const;

export function SettingsPage({
  data,
  refresh,
  section,
  accountSettings,
}: {
  data: Snapshot | null;
  refresh: () => Promise<void>;
  section?: string;
  accountSettings?: ReactNode;
}) {
  const { theme, setTheme, isDark } = useAppTheme();
  const Sun = useIcon("sun");
  const Moon = useIcon("moon");
  const Arrow = useIcon("arrow-right");
  const visibleSections = allSections.filter(
    ([id]) => id !== "iam" || Boolean(accountSettings),
  );
  const current =
    visibleSections.find(([id]) => section === id)?.[0] ?? "preferences";
  return (
    <>
      <PageContentHeader className="px-4 py-2">
        <PageTitle className="text-title font-medium">系统设置</PageTitle>
      </PageContentHeader>
      <NavMenu
        aria-label="系统设置分区"
        activeValue={current}
        orientation="horizontal"
        variant="underline"
        className="shrink-0 overflow-x-auto border-b border-border-subtle px-2"
      >
        {visibleSections.map(([id, title]) => (
          <NavItem key={id} value={id}>
            <NavItemTrigger href={`#/settings?tab=${id}`}>
              {title}
            </NavItemTrigger>
          </NavItem>
        ))}
      </NavMenu>
      <PageBody className="mx-0 max-w-4xl space-y-4 p-4">
        {current === "preferences" && (
          <>
            <section
              aria-labelledby="appearance-title"
              className="flex flex-wrap items-center justify-between gap-3 rounded-xl border border-border bg-surface-base p-3"
            >
              <h2 id="appearance-title" className="text-body font-medium">
                界面外观主题
              </h2>
              <Tabs
                value={theme === "system" ? (isDark ? "dark" : "light") : theme}
                onValueChange={(value) => setTheme(value as AppTheme)}
                color="default"
                variant="segment"
              >
                <TabsList aria-label="外观主题">
                  <TabItem value="dark" label="深色模式" icon={Moon} />
                  <TabItem value="light" label="浅色模式" icon={Sun} />
                </TabsList>
              </Tabs>
              {theme !== "system" && (
                <Button
                  size="xs"
                  variant="ghost"
                  onClick={() => setTheme("system")}
                >
                  跟随系统
                </Button>
              )}
            </section>
            <div className="rounded-xl border border-border bg-surface-base p-4">
              <SettingsPreferences
                value={data?.settings}
                revision={data?.settingsRevision}
                protocol={data?.settingsWriteProtocol}
                refresh={refresh}
              />
            </div>
            <RequestCapturePreferences />
          </>
        )}
        {current === "telemetry" && (
          <div className="space-y-4">
            <section
              aria-label="本机 OTLP 遥测入站"
              className="space-y-3 rounded-xl border border-border bg-card p-4"
            >
              <div className="flex flex-wrap items-start justify-between gap-2">
                <div className="space-y-0.5">
                  <h2 className="text-title font-medium text-fg-default">
                    OpenTelemetry (OTel) 本机遥测采集
                  </h2>
                  <p className="text-label text-fg-muted">
                    统一管理各本机 Agent 的 OTLP
                    入站遥测与事件流授权；所有采集均为本机回环只读观测，随时可一键撤权。
                  </p>
                </div>
                <Badge variant="dot" status="success" size="sm">
                  本机 OTLP Receiver
                </Badge>
              </div>
              <div className="grid gap-3 md:grid-cols-3">
                <div className="rounded-lg border border-border-subtle bg-surface-raised p-3">
                  <NativeTelemetry agent="claude" />
                </div>
                <div className="rounded-lg border border-border-subtle bg-surface-raised p-3">
                  <NativeTelemetry agent="codex" />
                </div>
                <div className="rounded-lg border border-border-subtle bg-surface-raised p-3">
                  <NativeTelemetry agent="opencode" />
                </div>
              </div>
            </section>

            <section
              aria-label="外部 OTLP 导出规划"
              className="space-y-2 rounded-xl border border-border bg-surface-base p-4"
            >
              <div className="flex flex-wrap items-center justify-between gap-2">
                <h3 className="text-body font-medium text-fg-default">
                  外部 OTLP 存储导出 (Exporter)
                </h3>
                <Badge status="info" size="sm">
                  Phase 2 规划 · 未接入
                </Badge>
              </div>
              <p className="text-label text-fg-muted">
                后续将支持按 OTel GenAI 语义规范将本地脱敏 Trace / Span
                批量推送至自建 Jaeger、Grafana Tempo、Langfuse 或 ClickHouse
                做长期回溯。原生会话用量的 ClickHouse
                同步可在「存储与留存预览」中单独设置。
              </p>
            </section>
          </div>
        )}
        {current === "storage" && (
          <>
            <NativeStorage />
            <SqliteStorage storage={data?.sqliteStorage} />
            <h2 className="text-title font-medium">
              留存到期干跑预览
              {data?.settings.retentionDays
                ? ` (${data.settings.retentionDays} 天窗口)`
                : ""}
            </h2>
            <RetentionPreviewPanel
              protocol={data?.settingsWriteProtocol}
              revision={data?.settingsRevision}
              days={data?.settings.retentionDays}
            />
            {data?.settingsWriteProtocol?.storeId && (
              <RouteArchive
                key={data.settingsWriteProtocol.storeId}
                storeId={data.settingsWriteProtocol.storeId}
              />
            )}
          </>
        )}
        {current === "iam" && accountSettings}
        {current === "connection" && (
          <>
            <Button asChild size="sm" variant="tertiary" trailingIcon={Arrow}>
              <a href="#/gateway?tab=lan">路由与网关 · 常驻与局域网</a>
            </Button>
            <BackendConnection />
            {data ? (
              <SettingsForm data={data} />
            ) : (
              <ConnectionEmpty title="本地数据暂不可用" icon="settings" />
            )}
          </>
        )}
      </PageBody>
    </>
  );
}
