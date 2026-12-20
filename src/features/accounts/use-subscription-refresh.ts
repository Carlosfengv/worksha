import { useEffect, useRef } from "react";
import { accountsApi } from "./api";
import { accountsResource } from "./queries";
import { automaticDue, retryDelay } from "./subscription";
import type { Accounts } from "./types";

type Attempt = { failures: number; after: number };

// One scheduler for the entire desktop. Only a fresh local catalog can start a read.
// Serializing also avoids a burst after waking with several expired subscriptions.
export function useSubscriptionRefresh(directory: Accounts | null) {
  const pending = useRef(false);
  const attempts = useRef(new Map<string, Attempt>());
  useEffect(() => {
    const focus = () => {
      void accountsResource.reload();
    };
    window.addEventListener("focus", focus);
    return () => window.removeEventListener("focus", focus);
  }, []);
  useEffect(() => {
    if (
      !directory ||
      pending.current ||
      document.visibilityState !== "visible" ||
      !document.hasFocus()
    )
      return;
    const latest = accountsResource.getSnapshot();
    if (latest.loading || latest.error || latest.data !== directory) return;
    const now = Date.now();
    const active = new Set(directory.accounts.map((a) => a.automatic));
    for (const id of attempts.current.keys())
      if (!active.has(id)) attempts.current.delete(id);
    for (const account of directory.accounts) {
      const key = account.automatic;
      if (!key) continue;
      const previous = attempts.current.get(key);
      if (!automaticDue(account, now, !previous)) {
        if (account.state === "ready" && previous?.failures)
          attempts.current.set(key, { failures: 0, after: 0 });
        continue;
      }
      if (previous && previous.after > now) continue;
      pending.current = true;
      void accountsApi
        .refreshSubscription(account.id, account.sourceRevision, key)
        .then(() => {
          attempts.current.set(key, {
            failures: 0,
            after: Date.now() + 10_000,
          });
        })
        .catch(() => {
          const failures = (previous?.failures ?? 0) + 1;
          attempts.current.set(key, {
            failures,
            after: Date.now() + retryDelay(failures),
          });
        })
        .finally(() => {
          pending.current = false;
          void accountsResource.invalidate();
        });
      break;
    }
  }, [directory]);
}
