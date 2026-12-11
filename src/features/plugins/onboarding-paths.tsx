import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import type {
  OnboardingPathCheck,
  OnboardingPreview,
} from "./onboarding-types";

function pathBadge(check: OnboardingPathCheck): {
  label: string;
  status: "success" | "warning" | "neutral";
} {
  switch (check.status) {
    case "present":
      return {
        label: check.kind === "bridge-install" ? "已安装" : "已发现",
        status: "success",
      };
    case "missing":
      return {
        label: check.kind === "bridge-install" ? "待安装" : "未找到",
        status: "neutral",
      };
    case "unmanaged_conflict":
      return { label: "路径冲突", status: "warning" };
    default:
      return { label: "无法核验", status: "warning" };
  }
}

export function OnboardingPathList({
  preview,
  loading,
  error,
  onRecheck,
  compact = false,
}: {
  preview: OnboardingPreview | null;
  loading: boolean;
  error: string | null;
  onRecheck?: () => void;
  compact?: boolean;
}) {
  if (loading && !preview) {
    return (
      <p role="status" className="text-label text-fg-muted">
        正在检查本机默认路径…
      </p>
    );
  }
  if (error && !preview) {
    return (
      <div className="space-y-1.5">
        <p className="text-label text-fg-muted">
          暂无法预检本机路径（{error}），仍可按常规流程继续。
        </p>
        {onRecheck && (
          <Button size="xs" variant="tertiary" onClick={onRecheck}>
            重新检测
          </Button>
        )}
      </div>
    );
  }
  if (!preview) return null;

  return (
    <div className="space-y-2.5">
      {preview.detectedSurfaces.length > 0 && (
        <div className="flex flex-wrap items-center gap-1.5">
          <span className="text-label text-fg-muted">本机环境：</span>
          {preview.detectedSurfaces.map((surface) => (
            <Badge
              key={surface.id}
              size="sm"
              status={surface.found ? "success" : "neutral"}
            >
              {surface.name} · {surface.found ? "已发现" : "未找到"}
            </Badge>
          ))}
        </div>
      )}
      {preview.paths.length > 0 && (
        <div className="space-y-2">
          {preview.paths.map((item) => {
            const badge = pathBadge(item);
            return (
              <div
                key={item.id}
                className="space-y-1 rounded-lg border border-border bg-surface-subtle p-2.5"
              >
                <div className="flex flex-wrap items-center justify-between gap-2">
                  <span className="text-label font-medium text-fg-default">
                    {item.label}
                  </span>
                  <Badge size="sm" status={badge.status}>
                    {badge.label}
                  </Badge>
                </div>
                <p className="break-all font-mono text-label text-fg-muted">
                  {item.path}
                </p>
                {item.detail && (
                  <p className="text-label text-fg-subtle">{item.detail}</p>
                )}
              </div>
            );
          })}
        </div>
      )}
      {!compact &&
        preview.notes.map((note) => (
          <p key={note} className="text-label text-fg-muted">
            {note}
          </p>
        ))}
      {onRecheck && (
        <div className="flex justify-end">
          <Button
            size="xs"
            variant="tertiary"
            disabled={loading}
            onClick={onRecheck}
          >
            {loading ? "正在检测…" : "重新检测路径"}
          </Button>
        </div>
      )}
    </div>
  );
}
