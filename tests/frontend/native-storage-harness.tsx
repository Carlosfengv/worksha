import { createRoot } from "react-dom/client";
import { IconProvider } from "@/lib/icon-context";
import { settingsApi } from "@/features/settings/api";
import type { NativeStorageStatus } from "@/features/settings/types";
import "@/styles/globals.css";

const status: NativeStorageStatus = {
  storeId: "test",
  revision: 1,
  value: {
    enabled: true,
    directory: null,
    maxSessions: 50000,
    maxMib: 900,
    retentionDays: null,
    search: true,
    bodies: false,
    localWarehouse: false,
    clickhouse: { url: "https://store.example", database: "one", user: "test" },
  },
  credentialSaved: true,
  path: "/fixture/index",
  bytes: 0,
  count: 0,
  evicted: 0,
  restored: 0,
  facts: null,
  pending: 0,
  daily: [],
  error: null,
  lastScan: null,
  lastSync: null,
  syncError: null,
};
let reads = 0;
settingsApi.nativeStorage = async () => {
  reads += 1;
  return reads === 1
    ? status
    : { ...status, revision: 2, path: "/fixture/changed" };
};
const { NativeStorage } =
  await import("@/features/settings/components/native-storage");
createRoot(document.body.appendChild(document.createElement("div"))).render(
  <IconProvider>
    <NativeStorage />
  </IconProvider>,
);
