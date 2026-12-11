import { useEffect, useRef, useState } from "react";
import { Alert, AlertDescription, AlertTitle } from "@/components/ui/alert";
import { Button } from "@/components/ui/button";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import { useIcon } from "@/lib/icon-context";
import { pluginAuthoringApi, type PluginAuthoringKit } from "./api";
import { buildPluginAuthoringPrompt } from "./authoring-prompt";

export function PluginAuthoringDialog({
  disabled = false,
}: {
  disabled?: boolean;
}) {
  const Pencil = useIcon("pencil");
  const Copy = useIcon("copy");
  const Check = useIcon("check");
  const [open, setOpen] = useState(false);
  const [kit, setKit] = useState<PluginAuthoringKit | null>(null);
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [copied, setCopied] = useState(false);
  const [copyError, setCopyError] = useState<string | null>(null);
  const requestRef = useRef(0);
  const timerRef = useRef<number | null>(null);

  useEffect(
    () => () => {
      if (timerRef.current !== null) window.clearTimeout(timerRef.current);
    },
    [],
  );

  const loadKit = async () => {
    const id = ++requestRef.current;
    setLoading(true);
    setError(null);
    setCopyError(null);
    try {
      const next = await pluginAuthoringApi.kit();
      if (requestRef.current !== id) return;
      setKit(next);
    } catch (reason) {
      if (requestRef.current !== id) return;
      setKit(null);
      setError(reason instanceof Error ? reason.message : String(reason));
    } finally {
      if (requestRef.current === id) setLoading(false);
    }
  };

  const handleOpenChange = (nextOpen: boolean) => {
    setOpen(nextOpen);
    setCopied(false);
    setCopyError(null);
    if (nextOpen) void loadKit();
  };

  const prompt = kit ? buildPluginAuthoringPrompt(kit) : "";

  const copyPrompt = async () => {
    if (!prompt) return;
    setCopyError(null);
    try {
      if (!navigator.clipboard)
        throw Error("当前环境不支持自动写入剪贴板，请手动选中下方内容复制。");
      await navigator.clipboard.writeText(prompt);
      setCopied(true);
      if (timerRef.current !== null) window.clearTimeout(timerRef.current);
      timerRef.current = window.setTimeout(() => setCopied(false), 2000);
    } catch (reason) {
      setCopied(false);
      setCopyError(
        reason instanceof Error
          ? reason.message
          : "写入剪贴板失败，请手动选中下方 Prompt 复制。",
      );
    }
  };

  return (
    <>
      <Button
        variant="tertiary"
        size="sm"
        leadingIcon={Pencil}
        disabled={disabled}
        onClick={() => handleOpenChange(true)}
      >
        开发插件
      </Button>
      <Dialog open={open} onOpenChange={handleOpenChange}>
        <DialogContent
          size="lg"
          className="flex max-h-[calc(100dvh-2rem)] flex-col"
        >
          <DialogHeader className="shrink-0">
            <DialogTitle>使用外部 Agent 开发插件</DialogTitle>
            <DialogDescription>
              复制下方 Prompt 到 Claude Code、OpenCode、Cursor 等 AI Agent
              中，补充你的需求即可开发并打包插件。
            </DialogDescription>
          </DialogHeader>
          <div className="min-h-0 space-y-3 overflow-y-auto">
            <ol className="list-decimal space-y-1.5 pl-5 text-label text-fg-muted">
              <li>
                点击下方「复制 Prompt」，粘贴到你常用的 AI Agent 对话框中。
              </li>
              <li>
                在 Prompt 末尾替换占位文字，用自然语言描述你想开发的插件需求。
              </li>
              <li>
                Agent 会自动读取本应用随附的开发手册、Schema
                和校验工具，产出通过检查的 .laplug 文件。
              </li>
              <li>
                生成完成后，回到插件中心点击「上传插件」核对发布者与权限并安装启用。
              </li>
            </ol>

            {loading && (
              <p className="text-label text-fg-muted">
                正在读取随附的插件开发文档与校验工具路径…
              </p>
            )}

            {!loading && error && (
              <Alert status="warning" role="alert">
                <AlertTitle>无法读取随附的开发资料</AlertTitle>
                <AlertDescription>{error}</AlertDescription>
              </Alert>
            )}

            {copyError && (
              <Alert status="warning" role="alert">
                <AlertDescription>{copyError}</AlertDescription>
              </Alert>
            )}

            {!loading && prompt && (
              <pre
                aria-label="插件开发 Prompt"
                className="max-h-72 overflow-auto whitespace-pre-wrap break-all rounded-lg border border-border-subtle bg-surface-base p-3 font-mono text-label text-fg-default select-all"
              >
                {prompt}
              </pre>
            )}
          </div>
          <DialogFooter className="shrink-0">
            {!loading && error && (
              <Button variant="tertiary" onClick={() => void loadKit()}>
                重新读取
              </Button>
            )}
            <Button variant="ghost" onClick={() => handleOpenChange(false)}>
              关闭
            </Button>
            <Button
              leadingIcon={copied ? Check : Copy}
              disabled={loading || !prompt}
              onClick={() => void copyPrompt()}
            >
              {copied ? "已复制 Prompt" : "复制 Prompt"}
            </Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>
    </>
  );
}
