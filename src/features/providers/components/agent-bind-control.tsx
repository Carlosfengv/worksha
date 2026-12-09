import { useEffect, useRef, useState } from "react";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import {
  Popover,
  PopoverContent,
  PopoverTitle,
  PopoverTrigger,
} from "@/components/ui/popover";
import { modelConnectionTargets } from "@/features/agents/connection-targets";
import type { AgentDiscovery, AgentProductId } from "@/shared/types/agent";
import { providerBindingHref } from "../navigation";
import { providerStatusResource } from "../queries";
import {
  activeGatewaySlotFor,
  type NativeConfig,
  type Provider,
  type ProviderStatus,
} from "../types";
import { ProviderConfigControl } from "./provider-config-control";

function AutoSwitchTrigger({
  config,
  providerId,
  model,
  openSwitch,
}: {
  config: NativeConfig;
  providerId: string;
  model: string;
  openSwitch: (
    config: NativeConfig,
    providerId: string,
    selectedModel?: string,
  ) => void;
}) {
  const triggered = useRef(false);
  useEffect(() => {
    if (triggered.current) return;
    triggered.current = true;
    openSwitch(config, providerId, model);
  }, [config, model, openSwitch, providerId]);
  return null;
}

export function AgentBindControl({
  provider,
  model,
  providers,
  status,
  agents,
  storeId,
  triggerLabel = "分配给 Agent",
  triggerVariant = "secondary",
  onReload,
}: {
  provider: Provider;
  model: string;
  providers: Provider[];
  status?: ProviderStatus | null;
  agents: readonly AgentDiscovery[];
  storeId?: string;
  triggerLabel?: string;
  triggerVariant?: "secondary" | "tertiary";
  onReload?: () => void;
}) {
  const [open, setOpen] = useState(false);
  const [binding, setBinding] = useState<{
    agent: AgentDiscovery;
    config: NativeConfig;
    nonce: number;
  } | null>(null);

  const nativeAgents = status?.configs.length
    ? status.configs.flatMap((config) =>
        config.revision &&
        !config.error &&
        status.runtimes.every(
          (runtime) => runtime.agentId !== config.agentId || runtime.supported,
        )
          ? [config.agentId]
          : [],
      )
    : (["claude", "claude-desktop", "codex", "opencode", "hermes"] as const);
  const selection = storeId
    ? {
        providerId: provider.id,
        revision: provider.revision,
        model,
        storeId,
      }
    : undefined;
  const targets = modelConnectionTargets(agents, nativeAgents)
    .map((agent) => ({
      agent,
      nativeConfig: agent.connectionAdapter
        ? undefined
        : status?.configs.find((config) => config.agentId === agent.configId),
    }))
    .filter(({ nativeConfig }) => nativeConfig || selection);
  if (!targets.length) return null;

  return (
    <>
      <Popover open={open} onOpenChange={setOpen}>
        <PopoverTrigger render={<Button variant={triggerVariant} size="sm" />}>
          {triggerLabel}
        </PopoverTrigger>
        <PopoverContent align="end" className="w-60">
          <PopoverTitle>选择目标 Agent</PopoverTitle>
          <div className="mt-2 flex flex-col items-stretch gap-1">
            {targets.map(({ agent, nativeConfig }) => {
              if (nativeConfig) {
                const hasSlot = status
                  ? Boolean(activeGatewaySlotFor(status, nativeConfig))
                  : false;
                return (
                  <Button
                    key={agent.id}
                    variant="tertiary"
                    size="sm"
                    className={hasSlot ? "justify-between" : undefined}
                    onClick={() => {
                      setOpen(false);
                      setBinding((prev) => ({
                        agent,
                        config: nativeConfig,
                        nonce: (prev?.nonce ?? 0) + 1,
                      }));
                    }}
                  >
                    <span className="truncate">{agent.name}</span>
                    {hasSlot && (
                      <Badge size="sm" status="success">
                        免重启
                      </Badge>
                    )}
                  </Button>
                );
              }
              return selection ? (
                <Button asChild key={agent.id} variant="tertiary" size="sm">
                  <a
                    href={providerBindingHref(agent.id, selection)}
                    data-workspace-resource
                    data-workspace-title={agent.name}
                    onClick={() => setOpen(false)}
                  >
                    {agent.name}
                  </a>
                </Button>
              ) : null;
            })}
          </div>
        </PopoverContent>
      </Popover>

      {binding && status && (
        <ProviderConfigControl
          key={`${binding.agent.id}:${binding.nonce}`}
          status={status}
          providers={providers}
          onlyAgent={binding.agent.configId}
          dialogOnly
          agentProductId={binding.agent.id as AgentProductId}
          reload={() => {
            void providerStatusResource.invalidate();
            onReload?.();
          }}
          renderPicker={(openSwitch) => (
            <AutoSwitchTrigger
              config={binding.config}
              providerId={provider.id}
              model={model}
              openSwitch={openSwitch}
            />
          )}
        />
      )}
    </>
  );
}
