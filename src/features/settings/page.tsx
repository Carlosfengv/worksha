import type { Snapshot } from "@/app/types";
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
  PageActions,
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
import { RouteArchive } from "./components/route-archive";
import { RequestCapturePreferences } from "./components/request-capture-preferences";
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
      <section className="space-y-3">
        <h2 className="text-title font-medium">待开放能力</h2>
        <p className="text-body text-fg-muted">
          会话清理与恢复尚未开放，当前不会移动或删除原始会话。重置券直接兑换尚未开放；账户中已有的官方入口仍可使用，结果以服务商为准。
        </p>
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
        {data?.settingsRevision !== undefined && (
          <PageActions>
            <span className="text-label text-fg-subtle tabular-nums">
              乐观锁回执{" "}
              <strong className="font-mono text-fg-default">
                {data.settingsWriteProtocol?.storeId ?? "归属未知"} · rev#
                {data.settingsRevision}
              </strong>
            </span>
          </PageActions>
        )}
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
          </>
        )}
        {current === "storage" && (
          <>
            <RequestCapturePreferences />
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
            <section className="space-y-2">
              <h2 className="text-title font-medium">
                路由配置归档 (Route Archive)
              </h2>
              <p className="text-label text-fg-muted">
                脱敏模型服务拓扑与策略绑定快照待接入。
              </p>
              <Button size="sm" variant="secondary" disabled>
                导出快照
              </Button>
            </section>
            {data?.settingsWriteProtocol?.storeId && (
              <RouteArchive
                key={data.settingsWriteProtocol.storeId}
                storeId={data.settingsWriteProtocol.storeId}
              />
            )}
          </>
        )}
        {current === "iam" && (
          <>
            <DetailList>
              <DetailListItem>
                <DetailListLabel>当前设备 IAM 供给连接</DetailListLabel>
                <DetailListValue>
                  {accountSettings ? "在账号管理中查看" : "待接入"}
                </DetailListValue>
              </DetailListItem>
              <DetailListItem>
                <DetailListLabel>
                  Owner 成员账号与模型服务授权管理
                </DetailListLabel>
                <DetailListValue>
                  {accountSettings ? "按登录账号权限提供" : "待接入"}
                </DetailListValue>
              </DetailListItem>
            </DetailList>
            {accountSettings}
          </>
        )}
        {current === "connection" && (
          <>
            <Button asChild size="sm" variant="tertiary" trailingIcon={Arrow}>
              <a href="#/lan-gateway">常驻网关与密钥</a>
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
