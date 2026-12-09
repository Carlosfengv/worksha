import { useState } from "react";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import {
  Popover,
  PopoverContent,
  PopoverTitle,
  PopoverTrigger,
} from "@/components/ui/popover";
import { providerStatusResource } from "@/features/providers/queries";
import {
  activeGatewaySlotFor,
  type NativeConfig,
  type Provider,
} from "@/features/providers/types";
import { useAgentDirectory } from "@/shared/hooks/use-agent-directory";
import { useSharedRead } from "@/shared/hooks/use-shared-read";
import type { AgentProductId } from "@/shared/types/agent";
import type { ModelService, ModelServiceCatalog } from "../types";
import { AgentServiceControl } from "./agent-service-control";

const productIdForConfig: Record<string, AgentProductId> = {
  claude: "claude-code-cli",
  "claude-desktop": "claude-code-desktop",
  codex: "codex-cli",
  opencode: "opencode",
  hermes: "hermes",
};

export function ServiceBindControl({
  service,
  providers,
  catalog,
  triggerVariant = "secondary",
  triggerLabel = "分配给 Agent",
  onReload,
}: {
  service: ModelService;
  providers: Provider[];
  catalog: ModelServiceCatalog | null;
  triggerVariant?: "primary" | "secondary" | "tertiary";
  triggerLabel?: string;
  onReload: () => void;
}) {
  const [open, setOpen] = useState(false);
  const [target, setTarget] = useState<{
    agentId: string;
    name: string;
    productId: AgentProductId;
    nonce: number;
  } | null>(null);
  const status = useSharedRead(providerStatusResource);
  const { configAgentName } = useAgentDirectory();

  const supportedAgents = catalog?.connectionAgents ?? ["claude", "opencode"];
  const configs: NativeConfig[] = (status.data?.configs ?? []).filter(
    (config) =>
      supportedAgents.includes(config.agentId) &&
      !!config.revision &&
      !config.error &&
      (status.data?.runtimes ?? []).every(
        (runtime) => runtime.agentId !== config.agentId || runtime.supported,
      ),
  );
  if (!configs.length) return null;

  return (
    <>
      <Popover open={open} onOpenChange={setOpen}>
        <PopoverTrigger render={<Button variant={triggerVariant} size="sm" />}>
          {triggerLabel}
        </PopoverTrigger>
        <PopoverContent align="end" className="w-64">
          <PopoverTitle>将「{service.name}」分配给</PopoverTitle>
          <div className="mt-2 flex flex-col items-stretch gap-1">
            {configs.map((config) => {
              const name = configAgentName(config.agentId);
              const slot = status.data
                ? activeGatewaySlotFor(status.data, config)
                : undefined;
              const currentAttachment = catalog?.attachments.find(
                (a) => a.agentId === config.agentId && a.attached,
              );
              const isSameService = currentAttachment?.serviceId === service.id;
              return (
                <Button
                  key={config.agentId}
                  variant="tertiary"
                  size="sm"
                  className="justify-between"
                  onClick={() => {
                    setOpen(false);
                    setTarget((prev) => ({
                      agentId: config.agentId,
                      name,
                      productId: productIdForConfig[config.agentId] ?? "",
                      nonce: (prev?.nonce ?? 0) + 1,
                    }));
                  }}
                >
                  <span className="truncate">{name}</span>
                  {isSameService ? (
                    <Badge size="sm" status="neutral">
                      已接入
                    </Badge>
                  ) : slot ? (
                    <Badge size="sm" status="success">
                      免重启
                    </Badge>
                  ) : null}
                </Button>
              );
            })}
          </div>
        </PopoverContent>
      </Popover>

      {target && status.data && (
        <AgentServiceControl
          key={`${target.agentId}:${service.id}:${target.nonce}`}
          dialogOnly
          initialService={service}
          agentId={target.agentId}
          agentProductId={target.productId}
          name={target.name}
          providers={providers}
          status={status.data}
          catalog={catalog}
          onProviderSelect={() => undefined}
          reload={() => {
            void providerStatusResource.invalidate();
            onReload();
          }}
          onDialogClose={() => setTarget(null)}
        />
      )}
    </>
  );
}
