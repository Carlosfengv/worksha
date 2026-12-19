import type {
  DeliverableNode,
  DeliverablesSnapshot,
  PlatformSlotQuery,
} from "../../../../contracts/plugins/platform/types";

export function sampleOutputs(
  request: PlatformSlotQuery,
  promoted = false,
  superseded = false,
): DeliverablesSnapshot {
  const folder = (
    id: string,
    name: string,
    parentId: string | null,
    kind: DeliverableNode["kind"],
    fileCount: number,
  ): DeliverableNode => ({
    id,
    name,
    parentId,
    kind,
    fileCount,
    writeCount: fileCount,
    path: "/demo/" + name,
    occurredAt: "2026-12-12T10:00:00Z",
  });
  const file = (
    name: string,
    parentId: string | null,
    category: "presentation" | "code" | "document",
    count = 1,
  ): DeliverableNode => {
    const path = "/demo/" + name;
    return {
      ...folder(name, name, parentId, "file", 1),
      writeCount: count,
      file: {
        fileName: name,
        path,
        id: name,
        parentDir: "/demo",
        fileCategory: category,
        diskState: "unknown",
        operation: "write",
        writeCount: count,
        scenario: "file",
        attribution: "confirmed-write",
      },
      changes: ["Claude Code", "OpenCode"]
        .slice(0, count)
        .map((agentLabel, index) => ({
          agentLabel,
          operation: "edit",
          sessionId: "s" + index,
          sessionTitle: index ? "补充测试" : "实现登录",
        })),
    };
  };
  const params = new URLSearchParams(location.search);
  if (params.has("classified")) {
    const scope = request.filter?.purpose;
    const versions = params.has("versions");
    const node = file(
      versions ? "报价单-v1.xlsx" : "验收报告.xlsx",
      null,
      "document",
      2,
    );
    const purpose = superseded
      ? "history"
      : promoted || versions
        ? "delivery"
        : "process";
    if (node.file)
      node.file.classification = {
        targetId: "report",
        purpose,
        reason: versions
          ? superseded
            ? "已确认后续版本 · 报价单-v2.xlsx"
            : "已成功导出"
          : promoted
            ? "已手动标记为交付"
            : "测试运行产生的报告或追踪文件",
        updatedSinceShare: false,
        previousPaths: [],
        choice: superseded
          ? { kind: "superseded", currentId: "current" }
          : promoted
            ? { kind: "deliver" }
            : null,
      };
    const visible =
      scope === "all" ||
      scope === purpose ||
      (purpose === "delivery" && scope === "main");
    const nodes = visible ? [node] : [];
    if (
      versions &&
      (scope === "main" || scope === "all" || scope === "delivery")
    ) {
      const current = file("报价单-v2.xlsx", null, "document");
      if (current.file)
        current.file.classification = {
          targetId: "current",
          purpose: "delivery",
          reason: "已成功导出",
          updatedSinceShare: false,
          previousPaths: [],
        };
      nodes.push(current);
    }
    return {
      asOf: new Date().toISOString(),
      coverage: "complete",
      appliedDays: 30,
      writeCount: nodes.reduce((n, r) => n + r.writeCount, 0),
      stats: {
        inventory: versions
          ? {
              pathCount: 2,
              writeCount: 3,
              purposes: superseded
                ? { history: 1, delivery: 1 }
                : { delivery: 2 },
            }
          : { pathCount: 1, writeCount: 2, purposes: { [purpose]: 1 } },
        existingFiles: 0,
        missingFiles: 0,
        totalFilesTouched: nodes.length,
        totalDeliverables: nodes.length,
        gitRepoCount: 0,
        workspaceCount: 0,
        fileCount: nodes.length,
        gitCommitCount: 0,
      },
      nodes,
    };
  }
  if (params.has("git")) {
    const lab = params.has("lab");
    const remote = lab ? "gitlab.com/team/atlas" : "github.com/team/atlas";
    const requestDetail = request.filter?.gitDetail as
      | {
          kind: string;
          id: string;
          revision: string;
          remote?: string;
          hashes?: string[];
        }
      | undefined;
    const commits = ["修复登录校验", "补充登录测试", "更新独立文档"].map(
      (subject, i) => ({
        subject,
        hash: String(i + 1).repeat(40),
        shortHash: String(i + 1).repeat(8),
        files: [i === 2 ? "README.md" : "login.ts"],
        filesChanged: 1,
        insertions: 5,
        deletions: 1,
        occurredAt: "2026-12-12T10:00:00Z",
        attribution: "unconfirmed-git" as const,
      }),
    );
    const root = folder("atlas", "atlas", null, "repository", 2);
    root.path = "/demo";
    root.git = {
      id: "atlas",
      name: "atlas",
      gitState: "ready",
      rootPath: root.path,
      branch: "main",
      remote,
      commits,
      totalAdded: 15,
      totalRemoved: 3,
    };
    const dirty = file("login.ts", "dirty", "code");
    if (dirty.file) dirty.file.gitStatus = "M";
    const urls = lab ? "-/merge_requests" : "pull";
    if (requestDetail && requestDetail.revision !== "1.1") throw Error("stale");
    if (
      requestDetail?.kind === "reviews" &&
      (requestDetail.id !== root.id ||
        requestDetail.remote !== remote ||
        requestDetail.hashes?.join() !== commits.map((c) => c.hash).join())
    )
      throw Error("unexpected review query");
    return {
      asOf: "2026-12-12T10:10:00Z",
      coverage: "complete",
      appliedDays: 30,
      writeCount: 2,
      stats: {
        existingFiles: 2,
        missingFiles: 0,
        totalFilesTouched: 2,
        totalDeliverables: 1,
        gitRepoCount: 1,
        workspaceCount: 0,
        fileCount: 0,
        gitCommitCount: 3,
      },
      nodes: [
        root,
        ...commits.flatMap((c) => [
          {
            ...folder(c.hash, c.subject, root.id, "commit", 1),
            commitHash: c.hash,
          },
          {
            ...file(c.files[0], c.hash, "code"),
            id: "f" + c.hash,
            commitHash: c.hash,
          },
        ]),
        folder("dirty", "未提交变更", root.id, "working-tree", 1),
        dirty,
      ],
      gitDetail:
        requestDetail?.kind === "reviews"
          ? {
              reviews: [
                {
                  number: 42,
                  title: "修复登录流程",
                  state: "merged",
                  sourceBranch: "login",
                  targetBranch: "main",
                  url: `https://${remote}/${urls}/42`,
                  description: "检查登录失败时的提示。",
                  commits: commits.slice(0, 2).map((c) => c.hash),
                },
              ],
            }
          : requestDetail?.kind === "diff"
            ? {
                reviews: [],
                diff: requestDetail.id.startsWith("f")
                  ? "--- a/login.ts\n+++ b/login.ts\n@@ -3,2 +3,3 @@\n-before\n+validation\n+second line\n common\n@@ -10 +11 @@\n-old\n+new\n"
                  : "@@ -1 +1 @@\n-validation\n+working\n",
              }
            : null,
    };
  }
  const fileMode = request.filter?.arrangement === "file";
  const directory = request.filter?.arrangement === "directory";
  const slides = request.filter?.category === "presentation";
  const searching = !!request.filter?.query;
  const root: DeliverableNode = {
    ...folder("atlas", "atlas", null, "project", searching ? 1 : 4),
    overview: {
      categoryCounts: searching ? { code: 1 } : { code: 3, document: 1 },
      latestPath: "src/login.ts",
      operation: "edit",
      sessionTitle: "补充登录测试",
    },
  };
  const src = {
    ...folder("src", "src", "atlas", "folder", 2),
    childrenCursor: searching ? null : "src-more",
  };
  const task = folder(
    "task",
    directory ? "研究资料" : "市场调研",
    null,
    directory ? "folder" : "task",
    slides ? 1 : 2,
  );
  const deck = file("竞品汇报.pptx", "task", "presentation");
  const nodes: DeliverableNode[] =
    request.cursor === "src-more"
      ? [file("later.ts", "src", "code")]
      : [
          ...(!slides
            ? [
                root,
                src,
                file("login.ts", "src", "code", 2),
                ...(!searching
                  ? [
                      folder("repeat", "repeat", "atlas", "folder", 1),
                      folder("tests", "tests", "repeat", "folder", 1),
                      file("login.spec.ts", "tests", "code"),
                      file("README.md", "atlas", "document"),
                    ]
                  : []),
              ]
            : []),
          ...(!searching
            ? [
                task,
                deck,
                ...(!slides ? [file("调研报告.docx", "task", "document")] : []),
              ]
            : []),
        ];
  return {
    asOf: "2026-12-12T10:00:00Z",
    coverage: "partial",
    issues: ["未授权核验目录"],
    appliedDays: 30,
    writeCount: 6,
    stats: {
      existingFiles: 0,
      missingFiles: 0,
      totalFilesTouched: 5,
      totalDeliverables: 2,
      gitRepoCount: 0,
      workspaceCount: 1,
      fileCount: 0,
      gitCommitCount: 0,
    },
    nodes: fileMode
      ? nodes.filter((n) => n.file).map((n) => ({ ...n, parentId: null }))
      : nodes,
  };
}
