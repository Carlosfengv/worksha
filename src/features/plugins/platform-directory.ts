import type { ComponentType } from "react";
import { createContext } from "react";
import { useSharedQuery } from "@/shared/hooks/use-shared-read";
import { createReadResourceFamily } from "@/shared/lib/read-resource";
import type {
  PlatformContext,
  PlatformContribution,
  PlatformContributionList,
  SlotPoint,
} from "../../../contracts/plugins/platform/types";
import { platformPluginsApi } from "./api";
import { pluginDirectoryResource } from "./queries";
import type { PluginList } from "./types";

export type BuiltinSlotContribution = {
  id: string;
  point: SlotPoint;
  component: ComponentType<{ context?: PlatformContext }>;
};

export const ExtensionSlotContext = createContext<{
  builtin: readonly BuiltinSlotContribution[];
  platform: readonly PlatformContribution[];
}>({ builtin: [], platform: [] });

// The plugin list already polls while visible. Only refetch contributions
// when a platform package changes, including installation before activation.
function platformPackages(directory?: PluginList | null) {
  return (directory?.items ?? [])
    .filter((item) => item.manifest.capabilities.includes("ui.platform@1"))
    .map(
      (item) =>
        [
          item.manifest.id,
          item.digest,
          item.enabled,
          item.runtimeStatus,
          item.activationEpoch,
          item.grantRevision,
          item.errorCode,
        ] as const,
    )
    .sort((a, b) => a[1].localeCompare(b[1]));
}

const platformDirectory = createReadResourceFamily<
  ReturnType<typeof platformPackages>,
  PlatformContributionList
>(() => platformPluginsApi.list(), { interval: false });

export function refreshPlatformDirectory() {
  const packages = platformPackages(pluginDirectoryResource.getSnapshot().data);
  return platformDirectory.bind(platformDirectory.key(packages)).invalidate();
}

export function usePlatformDirectory(directory?: PluginList | null) {
  const packages = platformPackages(directory);
  return useSharedQuery(platformDirectory, packages, packages.length > 0);
}

export function platformEntry(
  items: readonly PlatformContribution[],
  pluginId: string,
  viewId: string,
) {
  return items.find(
    (item) =>
      item.pluginId === pluginId &&
      item.enabled &&
      !item.diagnostic &&
      item.definition &&
      Object.hasOwn(item.definition.views ?? {}, viewId),
  );
}
