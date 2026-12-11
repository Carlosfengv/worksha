import { useState } from "react";
import { Button } from "@/components/ui/button";
import { domainApi } from "@/features/domain/api";
import { DomainConsentControls } from "@/features/domain/consent-controls";
import type { Status } from "../../../contracts/plugins/sources/types";
import {
  ThirdPartySourceWizardDialog,
  useOnboardingPreview,
} from "./agent-onboarding-dialog";
import { isGrokSource, matchesBundledSource } from "./bundled-sources";
import { OnboardingPathList } from "./onboarding-paths";

export function SourceAccessControls({
  status,
  busy,
  run,
  onConsentChanged,
  readLabel = "读取插件数据",
}: {
  status: Status;
  busy: boolean;
  run: (operation: () => Promise<unknown>) => void;
  onConsentChanged: () => void;
  readLabel?: string;
}) {
  const { manifest, digest, grantRevision } = status;
  const target = { pluginId: manifest.id, digest };
  const grok = isGrokSource(status);
  const bundled = matchesBundledSource(status);
  const [wizardOpen, setWizardOpen] = useState(false);
  const grokPreview = useOnboardingPreview({ kind: "grok" }, grok);

  if (grok) {
    return (
      <div className="space-y-2.5">
        <p className="text-label text-fg-muted">
          {status.grokConnected
            ? "已接入 Grok CLI，重启后会继续同步会话。可在 Agent 详情切换 Provider。"
            : "允许 LocalAgent 读取 Grok CLI 的本机会话并统一展示，重启后继续同步。切换 Provider 时，确认预览后更新 Grok 的默认模型。可在插件详情撤销授权。"}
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
          选择数据文件
        </Button>
        <Button
          variant="tertiary"
          disabled={busy || !status.sourceAuthorized}
          onClick={() => run(() => domainApi.refreshSource(target))}
        >
          {readLabel}
        </Button>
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
