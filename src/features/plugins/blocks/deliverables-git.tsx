import { GitPatch } from "./deliverables-diff";
import { useState } from "react";
import { Button } from "@/components/ui/button";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogTitle,
} from "@/components/ui/dialog";
import type {
  DeliverableGitDetail,
  DeliverableNode,
  DeliverableReview,
} from "../../../../contracts/plugins/platform/types";

export type GitRequest =
  | { kind: "diff"; id: string }
  | { kind: "reviews"; id: string; remote: string; hashes: string[] };
export type ReadGit = (request: GitRequest) => Promise<DeliverableGitDetail>;

export const reviewState: Record<string, string> = {
  merged: "已合并",
  open: "开放中",
  closed: "已关闭",
  draft: "草稿",
  unknown: "状态未知",
};

// A review replaces its commits at the same level, retaining the original
// commit IDs, child cursors and expansion state below it.
export function groupReviews(
  children: Map<string | null, DeliverableNode[]>,
  details: Record<string, DeliverableGitDetail>,
) {
  const reviews = new Map<string, DeliverableReview>();
  for (const root of children.get(null) ?? []) {
    const results = details[root.id]?.reviews;
    if (!root.git || !results?.length) continue;
    const direct = children.get(root.id) ?? [];
    const remaining = new Set(direct);
    const groups: DeliverableNode[] = [];
    for (const review of results) {
      const matches = direct.filter(
        (n) =>
          remaining.has(n) &&
          n.kind === "commit" &&
          n.commitHash &&
          review.commits.includes(n.commitHash),
      );
      if (!matches.length) continue;
      const id = root.id + "-review-" + review.number;
      const files = new Set(
        root.git.commits
          ?.filter((c) => review.commits.includes(c.hash))
          .flatMap((c) => c.files ?? []),
      );
      const label = root.git.remote?.startsWith("gitlab.com/")
        ? "MR !"
        : "PR #";
      groups.push({
        id,
        parentId: root.id,
        name: label + review.number + " " + review.title,
        kind: "commit",
        fileCount: files.size,
        writeCount: 0,
        path: review.url,
        occurredAt: matches[0].occurredAt,
      });
      reviews.set(id, review);
      children.set(id, matches);
      for (const child of matches) remaining.delete(child);
    }
    groups.sort((a, b) =>
      (b.occurredAt ?? "").localeCompare(a.occurredAt ?? ""),
    );
    children.set(root.id, [...groups, ...remaining]);
  }
  return reviews;
}

export function ReviewInfo({ review }: { review: DeliverableReview }) {
  return (
    <div className="mt-2 space-y-1 pl-5 text-label">
      {review.description && (
        <p className="max-h-36 select-text overflow-auto whitespace-pre-wrap break-words text-fg-muted">
          {review.description}
        </p>
      )}
      <a
        className="text-fg-brand hover:underline focus-visible:ring-2 focus-visible:ring-focus-ring"
        href={review.url}
        target="_blank"
        rel="noreferrer"
      >
        在
        {review.url.startsWith("https://github.com/") ? " GitHub " : " GitLab "}
        查看详情
      </a>
    </div>
  );
}

export function ReviewLookup({
  node,
  readGit,
  complete,
  detail,
}: {
  node: DeliverableNode;
  readGit: ReadGit;
  complete: (result: DeliverableGitDetail) => void;
  detail?: DeliverableGitDetail;
}) {
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState<string>();
  const remote = node.git?.remote;
  const hashes = node.git?.commits?.map((c) => c.hash);
  if (!remote || !hashes?.length) return null;
  const name = remote.startsWith("github.com/") ? "PR" : "MR";
  return (
    <div className="flex flex-wrap items-center justify-end gap-2 text-label">
      <Button
        variant="tertiary"
        size="sm"
        disabled={loading}
        loading={loading}
        title={remote}
        onClick={async () => {
          if (loading) return;
          setError(undefined);
          setLoading(true);
          try {
            complete(
              await readGit({ kind: "reviews", id: node.id, hashes, remote }),
            );
          } catch (reason) {
            setError(
              reason instanceof Error && reason.message.includes("取消")
                ? "已取消查询"
                : "无法查询合并请求，请检查授权并刷新。",
            );
          } finally {
            setLoading(false);
          }
        }}
      >
        {detail ? "重新查询 " : "查询关联 "}
        {name}
      </Button>
      {(error || detail?.notice) && (
        <p role="status" className="mt-1 text-fg-muted">
          {error || detail?.notice}
        </p>
      )}
    </div>
  );
}

export function PatchButton({
  node,
  readGit,
}: {
  node: DeliverableNode;
  readGit: ReadGit;
}) {
  const [open, setOpen] = useState(false);
  const [pending, setPending] = useState(false);
  const [detail, setDetail] = useState<DeliverableGitDetail>();
  if (node.file?.gitStatus === "??")
    return <p>新文件尚未跟踪，没有可比较的 Git 基线。</p>;
  if (!node.commitHash && !node.file?.gitStatus) return null;
  return (
    <>
      <Button
        size="sm"
        variant="secondary"
        disabled={pending}
        onClick={async () => {
          setOpen(true);
          setPending(true);
          setDetail(undefined);
          try {
            setDetail(await readGit({ kind: "diff", id: node.id }));
          } catch {
            setDetail({
              reviews: [],
              notice: "差异不可用，文件或目录授权可能已变化，请刷新后重试。",
            });
          } finally {
            setPending(false);
          }
        }}
      >
        查看差异
      </Button>
      <Dialog open={open} onOpenChange={setOpen}>
        <DialogContent size="lg" className="max-w-4xl">
          <DialogTitle>
            {node.commitHash
              ? "提交 " + node.commitHash.slice(0, 8)
              : "工作区与 HEAD 的差异"}
          </DialogTitle>
          <DialogDescription className="break-all">
            {node.file?.relativePath}
          </DialogDescription>
          {pending && <p role="status">正在读取差异…</p>}
          {detail?.notice && (
            <p role="status" className="mt-3 text-body text-fg-muted">
              {detail.notice}
            </p>
          )}
          {detail?.diff && <GitPatch patch={detail.diff} />}
        </DialogContent>
      </Dialog>
    </>
  );
}
