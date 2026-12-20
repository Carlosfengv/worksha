import { useState } from "react";
import { Button } from "@/components/ui/button";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import { accountsApi } from "../api";
import { accountsResource } from "../queries";
import type { BillingAccount } from "../types";

export function SubscriptionRefresh({
  account,
  disabled,
}: {
  account: BillingAccount;
  disabled: boolean;
}) {
  const [confirm, setConfirm] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const google = account.id === "native-antigravity";
  const codex = account.id === "native-codex";
  const active = !!account.automatic;
  const paused =
    account.automaticPaused ||
    account.state === "subscription_authorization_failed";
  async function change(enabled: boolean) {
    if (busy) return;
    setBusy(true);
    setError("");
    try {
      await accountsApi.setSubscriptionRefresh(
        account.id,
        account.sourceRevision,
        enabled,
      );
      setConfirm(false);
    } catch (reason) {
      setError(reason instanceof Error ? reason.message : String(reason));
    } finally {
      await accountsResource.invalidate();
      setBusy(false);
    }
  }
  if (codex && !account.codexRead?.authorized)
    return (
      <span className="self-center text-label text-fg-muted">
        首次确认读取后可开启自动更新
      </span>
    );
  return (
    <>
      <Button
        size="sm"
        variant="tertiary"
        disabled={disabled && !active}
        loading={busy}
        onClick={() => {
          setError("");
          if (active) void change(false);
          else setConfirm(true);
        }}
      >
        {active ? "关闭自动更新" : "开启自动更新"}
      </Button>
      {active && (
        <span className="self-center text-label text-fg-muted" role="status">
          {paused
            ? "自动更新已暂停，请核对登录或凭据后手动刷新"
            : account.error
              ? "自动更新失败，稍后重试"
              : google
                ? "本次运行期间自动更新"
                : "前台自动更新已开启"}
        </span>
      )}
      {error && !confirm && (
        <p role="alert" className="text-label text-fg-danger">
          {error}
        </p>
      )}
      <Dialog
        open={confirm}
        onOpenChange={(open) => {
          if (!busy) {
            setConfirm(open);
            setError("");
          }
        }}
      >
        <DialogContent>
          <DialogHeader>
            <DialogTitle>开启自动更新额度</DialogTitle>
            <DialogDescription>
              {account.name} ·{" "}
              {google
                ? "本次运行期间使用通过 Google 签名验证的 agy usage --json 查询 CLI 额度，退出 Worksha 后关闭。"
                : codex
                  ? "通过本机 Codex 查询套餐、额度窗口和重置券。选择保存在本机，可随时关闭。"
                  : "使用此订阅凭据查询 MiniMax 官方额度。选择保存在本机，可随时关闭。"}
              {(codex || google) && "切换登录后会读取新账号。"}
              开启后首次回到前台时联网读取，之后在前台按快照有效期（约 5
              分钟）或重置时间更新。不会发起模型请求或使用重置券。
            </DialogDescription>
          </DialogHeader>
          {error && (
            <p role="alert" className="text-label text-fg-danger">
              {error}
            </p>
          )}
          <DialogFooter>
            <Button
              variant="tertiary"
              disabled={busy}
              onClick={() => setConfirm(false)}
            >
              取消
            </Button>
            <Button
              loading={busy}
              disabled={disabled || active}
              onClick={() => void change(true)}
            >
              确认开启自动更新
            </Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>
    </>
  );
}

export function GoogleQuotaHelp({ connected }: { connected: boolean }) {
  const [error, setError] = useState("");
  return (
    <details className="text-label text-fg-muted">
      <summary className="cursor-pointer">
        Google · Gemini 与 Antigravity 额度
      </summary>
      <div className="mt-2 space-y-2">
        <p>
          {connected
            ? "选择 Google · Antigravity CLI 可读取分组余量和重置时间。"
            : "在 Antigravity CLI 的「连接与观测」中启用随附来源并授权桥接快照。仅授权原生历史时不读取 CLI 额度。"}{" "}
          需使用账号登录，Gemini API Key 不适用。
        </p>
        <p>
          若希望随会话采集，可同步桥接后按桥接 README 在状态栏命令中使用{" "}
          <code>--status-line --quota</code>。保留已有的自定义状态栏。
        </p>
        <p>Gemini 网页和手机应用的个人额度请在「设置 → 用量限制」查看。</p>
        <div className="flex flex-wrap gap-2">
          <Button asChild variant="neutral" size="sm">
            <a href="#/agents/net.worksha.antigravity.source%3Acli?tab=connection">
              Antigravity 连接与观测
            </a>
          </Button>
          <Button
            size="sm"
            variant="tertiary"
            onClick={() => {
              setError("");
              void accountsApi
                .openAccountConsole("gemini-apps")
                .catch((reason) => setError(String(reason)));
            }}
          >
            打开 Gemini
          </Button>
        </div>
        {error && <p role="alert">{error}</p>}
      </div>
    </details>
  );
}
