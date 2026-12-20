import assert from "node:assert/strict";
import {
  automaticDue,
  primaryQuota,
  retryDelay,
} from "../src/features/accounts/subscription.ts";
import {
  accountsForProvider,
  resetCountdown,
  selectBillingAccount,
} from "../src/features/accounts/display.ts";
const accounts = [
  {
    id: "api-a",
    name: "DeepSeek",
    providerId: "deepseek-a",
    accountType: "api",
  },
  {
    id: "api-b",
    name: "DeepSeek",
    providerId: "deepseek-b",
    accountType: "api",
  },
  { id: "native-codex", providerId: null, accountType: "subscription" },
  {
    id: "subscription-a",
    providerId: "deepseek-a",
    accountType: "subscription",
  },
];
assert.deepEqual(
  accountsForProvider(accounts, "deepseek-a").map((a) => a.id),
  ["api-a", "subscription-a"],
);
assert.deepEqual(
  accountsForProvider(accounts, "deepseek-b").map((a) => a.id),
  ["api-b"],
);
assert.deepEqual(accountsForProvider(accounts, "unknown-provider"), []);
assert.deepEqual(accountsForProvider(accounts, ""), []);
assert.deepEqual(accountsForProvider([], "deepseek-a"), []);
assert.deepEqual(accountsForProvider(accounts), accounts);
const agentAccounts = accounts.map((account) => ({
  ...account,
  declaredFor: account.id === "native-codex" ? ["codex"] : [],
}));
assert.equal(
  selectBillingAccount(agentAccounts, "", "codex").id,
  "native-codex",
);
assert.equal(selectBillingAccount(agentAccounts, "", "opencode"), undefined);
assert.equal(selectBillingAccount(agentAccounts, "", "claude"), undefined);
assert.equal(
  selectBillingAccount(agentAccounts, "api-b", "opencode").id,
  "api-b",
);
assert.equal(
  selectBillingAccount(
    accountsForProvider(agentAccounts, "unknown-provider"),
    "native-codex",
  ),
  undefined,
);
assert.equal(
  selectBillingAccount(
    accountsForProvider(agentAccounts, "deepseek-a"),
    "native-codex",
  ).id,
  "api-a",
);
const reset = 2_000_000_000;
assert.equal(resetCountdown(reset, (reset - 3661) * 1000), "01:01:01");
assert.equal(resetCountdown(reset, (reset - 86401) * 1000), "1 天 00:00:01");
assert.equal(
  resetCountdown(reset, reset * 1000),
  "已到重置时间 · 等待用量更新",
);
assert.equal(
  resetCountdown(reset, (reset + 9999) * 1000),
  "已到重置时间 · 等待用量更新",
);
assert.equal(resetCountdown(null, reset * 1000), "来源未提供重置时间");
assert.equal(resetCountdown(reset + 86400, (reset + 1) * 1000), "23:59:59");

const now = Date.parse("2026-12-01T00:00:00Z");
const active = {
  id: "native-codex",
  name: "Codex",
  accountType: "subscription",
  state: "ready",
  automatic: "grant",
  readable: true,
  codexRead: { authorized: true, historical: false },
  snapshot: {
    asOf: new Date(now).toISOString(),
    validForSeconds: 300,
    windows: [
      { label: "5h", remainingPercent: 12, resetsAt: now / 1000 + 60 },
      { label: "7d", remainingPercent: 77, resetsAt: now / 1000 + 86400 },
    ],
  },
};
assert.equal(primaryQuota(active, now).remainingPercent, 12);
assert.equal(primaryQuota(active, now + 60000).remainingPercent, 77);
assert.equal(primaryQuota(active, now + 300000), null);
for (const change of [
  { state: "refresh_failed" },
  { error: "unavailable" },
  { codexRead: { authorized: true, historical: true } },
  { codexRead: { authorized: false, historical: false } },
])
  assert.equal(primaryQuota({ ...active, ...change }, now), null);
assert.equal(automaticDue(active, now, true), true);
assert.equal(automaticDue(active, now), false);
assert.equal(automaticDue(active, now + 60000), true);
assert.equal(automaticDue(active, now + 86400000), true);
for (const change of [
  { automatic: null },
  { state: "refreshing" },
  { state: "subscription_authorization_failed" },
  { readable: false },
  { retryAt: now / 1000 + 90 },
  { accountType: "api" },
  { codexRead: { authorized: false, historical: true } },
])
  assert.equal(
    automaticDue({ ...active, ...change }, now + 60000, true),
    false,
  );
const past = {
  ...active,
  state: "stale",
  codexRead: { authorized: true, historical: true },
  snapshot: { ...active.snapshot, asOf: new Date(now + 60000).toISOString() },
};
assert.equal(automaticDue(past, now + 61000), false);
assert.equal(automaticDue(past, now + 360000), true);
assert.deepEqual([1, 2, 10].map(retryDelay), [60000, 120000, 1800000]);
const google = {
  ...active,
  id: "native-antigravity",
  snapshot: {
    ...active.snapshot,
    windows: [
      { label: "disabled", disabled: true, remainingPercent: 96 },
      { label: "count", remainingAmount: 0, remainingPercent: null },
      { label: "zero", remainingPercent: 0 },
    ],
  },
};
assert.equal(primaryQuota(google, now).remainingPercent, 0);
assert.equal(
  automaticDue(
    { ...google, state: "subscription_authorization_failed" },
    now + 360000,
  ),
  false,
);
console.log(
  "通过：按连接隔离同名供应商账户、保留关联订阅、不关联的账户不回退、Agent 账户目录兼容；独立窗口、跨日计时、到点等待更新、恢复后按绝对时间计算与缺失重置时间。",
);
