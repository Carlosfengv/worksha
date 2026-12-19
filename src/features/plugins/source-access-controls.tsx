import { useState } from "react";
import { Button } from "@/components/ui/button";
import { domainApi } from "@/features/domain/api";
import { DomainConsentControls } from "@/features/domain/consent-controls";
import type { Status } from "../../../contracts/plugins/sources/types";
import {
  ThirdPartySourceWizardDialog,
  useOnboardingPreview,
} from "./agent-onboarding-dialog";
import {
  isGrokSource,
  matchesBundledSource,
  nativeHistoryKind,
  historyScope,
} from "./bundled-sources";
import { OnboardingPathList } from "./onboarding-paths";

export function SourceAccessControls({
  status,
  busy,
  run,
  onConsentChanged,
  readLabel = "读取插件数据",
}: {
  status: Status & { installed?: boolean };
  busy: boolean;
  run: (operation: () => Promise<unknown>) => void;
  onConsentChanged: () => void;
  readLabel?: string;
}) {
  const { manifest, digest, grantRevision } = status;
  const target = { pluginId: manifest.id, digest };
  const grok = isGrokSource(status);
  const bundled = matchesBundledSource(status);
  const native = nativeHistoryKind(manifest.id, digest);
  const [wizardOpen, setWizardOpen] = useState(false);
  const grokPreview = useOnboardingPreview({ kind: "grok" }, grok);

  if (grok) {
    return (
      <div className="space-y-2.5">
        <p className="text-label text-fg-muted">
          {status.grokConnected
            ? "已接入 Grok CLI，重启后会继续同步会话。可在 Agent 详情切换 Provider。"
            : "允许 Worksha 读取 Grok CLI 的本机会话并统一展示，重启后继续同步。切换 Provider 时，确认预览后更新 Grok 的默认模型。可在插件详情撤销授权。"}
        </p>
        {grokPreview.preview && (
          <OnboardingPathList
            preview={grokPreview.preview}
            loading={grokPreview.loading}
            error={grokPreview.error}
            onRecheck={() => void grokPreview.reload()}
            compact
          />
        )}
        <Button
          disabled={busy || !status.publisherTrusted}
          onClick={() =>
            run(async () => {
              if (status.grokConnected) await domainApi.refreshSource(target);
              else await domainApi.connectGrok(target);
              onConsentChanged();
            })
          }
        >
          {status.grokConnected ? "立即同步会话" : "授权并接入 Grok CLI"}
        </Button>
      </div>
    );
  }
  return (
    <>
      {native && (
        <div className="space-y-2">
          <p className="text-label text-fg-muted">
            {status.nativeHistory ? "已授权只读访问" : "允许随附来源只读访问"}
            {historyScope(native)}
            ，在本机统一展示并在重启后继续同步。可在插件中心撤权。
            {!status.nativeHistory &&
              status.sourceAuthorized &&
              "切换将替换当前快照授权，原文件保留。"}
          </p>
          <Button
            size="sm"
            disabled={
              busy || (status.installed !== false && !status.publisherTrusted)
            }
            onClick={() =>
              run(async () => {
                if (status.nativeHistory && status.unifiedAuthorized)
                  await domainApi.refreshSource(target);
                else await domainApi.connectNativeHistory(target);
                onConsentChanged();
              })
            }
          >
            {status.nativeHistory && status.unifiedAuthorized
              ? "同步原生历史"
              : status.sourceAuthorized
                ? "授权并切换到原生历史"
                : "授权并同步原生历史"}
          </Button>
        </div>
      )}
      <div className="flex flex-wrap gap-2">
        {!bundled && status.runtimeActive && (
          <Button
            variant="secondary"
            disabled={busy}
            onClick={() => setWizardOpen(true)}
          >
            引导配置来源
          </Button>
        )}
        <Button
          variant="tertiary"
          disabled={busy || !status.runtimeActive}
          onClick={() => run(() => domainApi.authorizeSource(target))}
        >
          {status.nativeHistory ? "切换到快照文件" : "选择数据文件"}
        </Button>
        {!status.nativeHistory && (
          <Button
            variant="tertiary"
            disabled={busy || !status.sourceAuthorized}
            onClick={() => run(() => domainApi.refreshSource(target))}
          >
            {readLabel}
          </Button>
        )}
      </div>
      {status.runtimeActive && manifest.source && (
        <DomainConsentControls
          key={`${digest}:${grantRevision}`}
          pluginId={manifest.id}
          digest={digest}
          sourceId={`${manifest.id}:${manifest.source.id}`}
          fullFacts
          onChanged={onConsentChanged}
        />
      )}
      {!bundled && (
        <ThirdPartySourceWizardDialog
          open={wizardOpen}
          onOpenChange={setWizardOpen}
          status={status}
          busy={busy}
          run={run}
          onConsentChanged={onConsentChanged}
          readLabel={readLabel}
        />
      )}
    </>
  );
}
