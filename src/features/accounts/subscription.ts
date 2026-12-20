import type { AccountSnapshot, BillingAccount } from "./types";

type Window = AccountSnapshot["windows"][number];

export function currentSnapshot(account: BillingAccount, now: number) {
  const snapshot = account.snapshot;
  if (
    !snapshot ||
    account.error ||
    account.state !== "ready" ||
    (account.codexRead &&
      (!account.codexRead.authorized || account.codexRead.historical))
  )
    return false;
  const age = now - Date.parse(snapshot.asOf);
  return (
    age >= 0 &&
    Number.isFinite(snapshot.validForSeconds) &&
    age < snapshot.validForSeconds * 1000
  );
}

export function currentWindow(window: Window, now: number) {
  return (
    !window.disabled &&
    (window.resetsAt == null || window.resetsAt * 1000 > now)
  );
}

export function primaryQuota(account: BillingAccount, now: number) {
  if (account.accountType !== "subscription" || !currentSnapshot(account, now))
    return null;
  for (const window of account.snapshot!.windows) {
    if (!currentWindow(window, now)) continue;
    const remaining =
      window.remainingPercent ??
      (window.usedPercent == null ? null : 100 - window.usedPercent);
    if (remaining != null && remaining >= 0 && remaining <= 100)
      return {
        id: account.id,
        name: account.name,
        label: window.label,
        remainingPercent: Math.round(remaining),
        usedPercent: Math.round(100 - remaining),
      };
  }
  return null;
}

export function automaticDue(
  account: BillingAccount,
  now: number,
  initial = false,
) {
  if (
    !account.automatic ||
    account.automaticPaused ||
    !account.readable ||
    account.accountType !== "subscription" ||
    ["refreshing", "unsupported", "subscription_authorization_failed"].includes(
      account.state,
    ) ||
    (account.retryAt != null && account.retryAt * 1000 > now) ||
    (account.id === "native-codex" && !account.codexRead?.authorized)
  )
    return false;
  const s = account.snapshot;
  if (initial || !s || account.error || account.state === "last_read")
    return true;
  const observed = Date.parse(s.asOf);
  // An already passed reset in a new response must not create a tight loop.
  return (
    !Number.isFinite(observed) ||
    observed > now ||
    now - observed >= s.validForSeconds * 1000 ||
    s.windows.some(
      (w) =>
        !w.disabled &&
        w.resetsAt != null &&
        w.resetsAt * 1000 > observed &&
        w.resetsAt * 1000 <= now,
    )
  );
}

export function retryDelay(failures: number) {
  return Math.min(30 * 60_000, 60_000 * 2 ** Math.min(failures - 1, 5));
}
