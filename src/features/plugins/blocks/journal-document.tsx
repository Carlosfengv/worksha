import {
  useCallback,
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
} from "react";
import { Button } from "@/components/ui/button";
import { useIcon } from "@/lib/icon-context";
import { usePollingResource } from "@/shared/hooks/use-polling-resource";
import type {
  JournalNoteSummary,
  PlatformContribution,
} from "../../../../contracts/plugins/platform/types";
import { platformPluginsApi } from "../api";
import {
  staticDocument,
  mountDocument,
  offlineDocument,
} from "./static-document";

// Re-encode a user-chosen raster locally. Never embed its original filename,
// EXIF metadata, active SVG markup or a file/remote URL in the HTML document.
async function illustration(file: File) {
  if (
    file.size > 8 * 1024 * 1024 ||
    !["image/jpeg", "image/png", "image/webp"].includes(file.type)
  )
    throw Error("请选择 8 MiB 以内的 PNG、JPEG 或 WebP 图片。");
  const bitmap = await createImageBitmap(file).catch(() => {
    throw Error("无法读取这张图片，请换一张。");
  });
  try {
    const scale = Math.min(1, 1920 / Math.max(bitmap.width, bitmap.height));
    const canvas = document.createElement("canvas");
    canvas.width = Math.max(1, Math.round(bitmap.width * scale));
    canvas.height = Math.max(1, Math.round(bitmap.height * scale));
    const ctx = canvas.getContext("2d");
    if (!ctx) throw Error("无法处理这张图片。");
    ctx.fillStyle = "Canvas";
    ctx.fillRect(0, 0, canvas.width, canvas.height);
    ctx.drawImage(bitmap, 0, 0, canvas.width, canvas.height);
    const url = canvas.toDataURL("image/jpeg", 0.92);
    if (!url.startsWith("data:image/jpeg;base64,"))
      throw Error("无法生成配图，请更换图片。");
    return url;
  } finally {
    bitmap.close();
  }
}

type DocumentProps = {
  plugin: PlatformContribution;
  slotOrViewId: string;
  grantRevision: string;
  imageAccess?: string | null;
  sessionAccess?: string | null;
  note: JournalNoteSummary;
  markdown: string;
  onBack?: () => void;
};

export function JournalDocument({
  plugin,
  slotOrViewId,
  grantRevision,
  imageAccess,
  sessionAccess,
  note,
  markdown,
  onBack,
}: DocumentProps) {
  const { pluginId, digest, epoch } = plugin;
  const { noteId } = note;
  const mode = onBack ? "report" : "note";
  const enabled = !!plugin.definition?.wasm?.journalDocument;
  const load = useCallback(async () => {
    const result = await platformPluginsApi.query({
      pluginId,
      digest,
      slotOrViewId,
      filter: { noteId, document: mode },
    });
    const selected = result.journal?.selectedNote;
    if (
      result.grantRevision !== grantRevision ||
      result.epoch !== epoch ||
      selected?.noteId !== noteId ||
      result.journal?.imageAccess !== imageAccess ||
      result.journal?.sessionAccess !== sessionAccess ||
      selected.markdown !== markdown ||
      !selected.document
    ) {
      throw Error("笔记或插件授权已变化。");
    }
    return staticDocument(
      selected.document,
      imageAccess || (sessionAccess && result.journal?.snapshotEnabled)
        ? selected.sessionImages
        : [],
      sessionAccess ? selected.sessionDeliveries : [],
    );
  }, [
    pluginId,
    digest,
    epoch,
    grantRevision,
    imageAccess,
    sessionAccess,
    slotOrViewId,
    noteId,
    mode,
    markdown,
  ]);
  // The tree owns refresh. Polling must not repeatedly start a Wasm worker.
  const {
    data,
    error: renderError,
    reload,
    loading,
  } = usePollingResource(
    JSON.stringify([
      pluginId,
      digest,
      epoch,
      grantRevision,
      imageAccess,
      sessionAccess,
      slotOrViewId,
      noteId,
      mode,
      markdown,
    ]),
    load,
    enabled,
    0,
  );
  // A source refresh may invalidate a document read in flight. Retry the
  // read once for this mounted note with the same permission checks.
  const retried = useRef(false);
  useEffect(() => {
    if (!renderError || loading || retried.current) return;
    const timer = window.setTimeout(() => {
      retried.current = true;
      void reload();
    }, 400);
    return () => window.clearTimeout(timer);
  }, [loading, renderError, reload]);
  const Back = useIcon("arrow-left");
  const Image = useIcon("image");
  const Save = useIcon("arrow-down");
  const report = useRef<HTMLDivElement>(null);
  const picker = useRef<HTMLInputElement>(null);
  const [image, setImage] = useState<string>();
  const [busy, setBusy] = useState(false);
  const [message, setMessage] = useState<string>();
  const [error, setError] = useState<string>();

  useLayoutEffect(() => {
    if (!data || !report.current) return;
    const current = report.current;
    let active = true;
    let opening = false;
    mountDocument(current, data.content, image, async (index) => {
      const id = data.deliveryIds[index];
      if (!id || !active || opening) return;
      opening = true;
      setError(undefined);
      setMessage(undefined);
      try {
        await platformPluginsApi.openJournalDelivery({
          pluginId,
          digest,
          slotOrViewId,
          noteId,
          epoch,
          grantRevision,
          id,
        });
      } catch (reason) {
        if (active)
          setError(reason instanceof Error ? reason.message : String(reason));
      } finally {
        opening = false;
      }
    });
    return () => {
      active = false;
    };
  }, [
    data,
    image,
    pluginId,
    digest,
    slotOrViewId,
    noteId,
    epoch,
    grantRevision,
  ]);

  const perform = async (file?: File) => {
    if (!report.current?.shadowRoot || busy) return;
    setBusy(true);
    setMessage(undefined);
    setError(undefined);
    try {
      if (file) setImage(await illustration(file));
      else {
        const saved = await platformPluginsApi.exportJournalReport(
          note.dateKey,
          offlineDocument(report.current.shadowRoot),
        );
        if (saved) setMessage(`已保存离线 HTML 报告「${saved}」。`);
      }
    } catch (reason) {
      setError(reason instanceof Error ? reason.message : String(reason));
    } finally {
      setBusy(false);
    }
  };

  return (
    <>
      {onBack && (
        <div className="flex flex-wrap items-center gap-2">
          <Button
            size="sm"
            variant="tertiary"
            leadingIcon={Back}
            onClick={onBack}
          >
            返回笔记
          </Button>
          {data?.illustration && (
            <input
              type="file"
              ref={picker}
              hidden
              accept="image/png,image/jpeg,image/webp"
              aria-label="选择报告配图"
              onChange={(e) => {
                const file = e.target.files?.[0];
                e.target.value = "";
                if (file) void perform(file);
              }}
            />
          )}
          <div className="ml-auto flex flex-wrap gap-2">
            {image && (
              <Button
                size="sm"
                variant="tertiary"
                disabled={busy}
                onClick={() => {
                  setImage(undefined);
                  setMessage(undefined);
                  setError(undefined);
                }}
              >
                移除配图
              </Button>
            )}
            {data?.illustration && (
              <Button
                size="sm"
                variant="secondary"
                disabled={busy}
                leadingIcon={Image}
                onClick={() => picker.current?.click()}
              >
                {image ? "更换配图" : "添加配图"}
              </Button>
            )}
            <Button
              size="sm"
              leadingIcon={Save}
              title="选择保存文件夹，同名报告将自动编号"
              disabled={!data || busy}
              onClick={() => void perform()}
            >
              导出 HTML
            </Button>
          </div>
        </div>
      )}
      {onBack &&
        (!!data?.sessionImageCount || !!data?.deliveryCount || !!image) && (
          <p className="text-label text-fg-muted">
            {[
              data?.sessionImageCount
                ? `导出含 ${data.sessionImageCount} 张会话配图`
                : null,
              data?.deliveryCount ? "交付物仅保留文件名与 Git 提交链接" : null,
              image ? "临时配图仅本次有效" : null,
            ]
              .filter(Boolean)
              .join(" · ")}
          </p>
        )}
      {message && (
        <p role="status" className="text-label text-fg-success">
          {message}
        </p>
      )}
      {error && (
        <p role="alert" className="text-label text-fg-danger">
          {error}
        </p>
      )}
      {data ? (
        <div
          ref={report}
          className="isolate min-w-0 overflow-auto text-body text-fg-default [contain:content]"
          role="region"
          aria-label={onBack ? "活动洞察报告" : "笔记正文"}
        />
      ) : loading ? (
        <p role="status" className="text-body text-fg-muted">
          正在打开{onBack ? "报告" : "笔记"}…
        </p>
      ) : (
        <div className="space-y-2">
          <div
            role="status"
            className="flex items-center gap-2 text-label text-fg-muted"
          >
            {renderError
              ? "排版和交付物未能加载，暂时显示原文。"
              : "此版本仅显示原文。更新日报插件可查看排版和图文报告。"}
            {renderError && (
              <Button
                size="sm"
                variant="tertiary"
                onClick={() => void reload()}
              >
                重试
              </Button>
            )}
          </div>
          <pre className="whitespace-pre-wrap break-words text-body text-fg-default">
            {markdown}
          </pre>
        </div>
      )}
    </>
  );
}
