import { useCallback } from "react";
import { Alert, AlertDescription, AlertTitle } from "@/components/ui/alert";
import { Button } from "@/components/ui/button";
import {
  selectedProviderModel,
  type ProviderModelSelection,
} from "@/features/providers/navigation";
import { NativeProviderImport } from "@/features/providers/components/native-provider-import";
import { ProviderConfigControl } from "@/features/providers/components/provider-config-control";
import { providerStatusResource } from "@/features/providers/queries";
import type { Provider } from "@/features/providers/types";
import { useSharedRead } from "@/shared/hooks/use-shared-read";
import type { AgentProductId } from "@/shared/types/agent";
import { modelServicesResource } from "../queries";
import { SelectedAgentModel } from "./agent-connection-picker";
import { AgentServiceControl } from "./agent-service-control";

export function ModelServiceSettings({
  agentId,
  agentProductId = "",
  name,
  providers,
  refresh,
  showConfigurationPreview,
  modelSelection,
  providerStoreId,
}: {
  agentId: string;
  agentProductId?: AgentProductId;
  name: string;
  providers: Provider[];
  refresh?: () => Promise<void>;
  showConfigurationPreview?: boolean;
  modelSelection?: ProviderModelSelection;
  providerStoreId?: string;
}) {
  const status = useSharedRead(providerStatusResource);
  const catalog = useSharedRead(modelServicesResource);
  const selectedProvider = selectedProviderModel(
    providers,
    providerStoreId,
    modelSelection,
  );
  const selectedConfig = status.data?.configs.find(
    (config) =>
      config.agentId === agentId && !!config.revision && !config.error,
  );
  const hasPendingSwitch = status.data?.transactions.some(
    (transaction) =>
      transaction.agentId === agentId && transaction.state === "pending",
  );
  const reloadProviderStatus = status.reload;
  const reloadServiceCatalog = catalog.reload;
  const invalidateProviderStatus = status.invalidate;
  const invalidateServiceCatalog = catalog.invalidate;
  const reload = useCallback(() => {
    reloadProviderStatus();
    reloadServiceCatalog();
  }, [reloadProviderStatus, reloadServiceCatalog]);
  const invalidate = useCallback(() => {
    void invalidateProviderStatus();
    void invalidateServiceCatalog();
  }, [invalidateProviderStatus, invalidateServiceCatalog]);
  return (
    <section className="space-y-4" aria-label="Agent 模型服务与配置恢复">
      {(status.error || catalog.error) && (
        <Alert status="danger" role="alert">
          <AlertTitle>读取或操作未完成</AlertTitle>
          <AlertDescription>{status.error || catalog.error}</AlertDescription>
        </Alert>
      )}
      <Button
        variant="tertiary"
        size="sm"
        loading={status.loading || catalog.loading}
        onClick={reload}
      >
        重新读取服务与配置
      </Button>
      {status.data ? (
        <ProviderConfigControl
          status={status.data}
          providers={providers}
          reload={invalidate}
          checking={status.loading || !!status.error}
          onlyAgent={agentId}
          agentProductId={agentProductId}
          showConfigurationPreview={showConfigurationPreview}
          renderPicker={(openSwitch, switching) => (
            <>
              {modelSelection && (
                <SelectedAgentModel
                  model={modelSelection.model}
                  provider={selectedProvider}
                  disabled={
                    switching ||
                    status.loading ||
                    !!status.error ||
                    hasPendingSwitch
                  }
                  unavailable={
                    !selectedConfig && !status.loading
                      ? "请先核对当前 Agent 的本机配置。"
                      : undefined
                  }
                  onConfigure={
                    selectedConfig && selectedProvider
                      ? () =>
                          openSwitch(
                            selectedConfig,
                            selectedProvider.id,
                            modelSelection.model,
                          )
                      : undefined
                  }
                />
              )}
              <AgentServiceControl
                agentId={agentId}
                agentProductId={agentProductId}
                name={name}
                providers={providers}
                status={status.data}
                catalog={catalog.data}
                unavailable={!!status.error}
                servicesUnavailable={!!catalog.error}
                checking={status.loading || switching}
                onProviderSelect={openSwitch}
                showRecovery={false}
                reload={invalidate}
              />
            </>
          )}
        />
      ) : (
        !status.error && (
          <p className="text-body text-fg-muted">正在读取本机配置…</p>
        )
      )}
      {refresh && ["claude", "codex"].includes(agentId) && (
        <NativeProviderImport
          agentId={agentId}
          onImported={async () => {
            await refresh();
            invalidate();
          }}
        />
      )}
    </section>
  );
}
