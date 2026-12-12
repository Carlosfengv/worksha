import type {
  DeliverableNode,
  DeliverablesSnapshot,
  PlatformSlotQuery,
} from "../../../../contracts/plugins/platform/types";

export function sampleOutputs(
  request: PlatformSlotQuery,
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
  const fileMode = request.filter?.arrangement === "file";
  const directory = request.filter?.arrangement === "directory";
  const slides = request.filter?.category === "presentation";
  const searching = !!request.filter?.query;
  const root = folder("atlas", "atlas", null, "project", 3);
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
                ...(!searching ? [file("README.md", "atlas", "document")] : []),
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
