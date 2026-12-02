import {
  createReadResource,
  createReadResourceFamily,
} from "@/shared/lib/read-resource";
import { modelLatencyApi, providersApi } from "./api";
import type { ModelLatencyScope, ProviderUsageQuery } from "./types";

const events = ["provider-status-changed", "model-services-changed"];
export const providerStatusResource = createReadResource(
  () => providersApi.providerStatus(),
  { events },
);
export const providerUsageResource = createReadResourceFamily(
  (query: ProviderUsageQuery) => providersApi.providerUsage(query),
  { events },
);
export const upstreamAccountsResource = createReadResourceFamily(
  (providerId: string) =>
    providersApi.upstreamAccount(providerId, { kind: "list" }),
  {
    events: [
      "upstream-accounts-changed",
      "provider-status-changed",
      "account-quota-changed",
    ],
  },
);

export const modelLatencyResource = createReadResourceFamily(
  (scope: ModelLatencyScope) => modelLatencyApi.view(scope),
  { events, interval: 3000 },
);

export const probeUsageResource = createReadResource(
  () => modelLatencyApi.usage(),
  { interval: 15_000 },
);
