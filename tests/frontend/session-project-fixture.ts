import type {
  SessionProjectPage,
  SessionProjectQuery,
} from "@/features/sessions/types";

export const golfIds = ["a", "b"].map((n) => `project:${n.repeat(64)}`);
const projects = [
  ...Array.from({ length: 40 }, (_, i) => ({
    id: `project:${String(i).padStart(64, "0")}`,
    name: `app-${i}`,
    path: `/fixture/app-${i}`,
  })),
  ...golfIds.map((id, i) => ({ id, name: "golf", path: `/fixture/${i}/golf` })),
];

export async function sessionProjects({
  query,
  cursor,
  selectedId,
}: SessionProjectQuery): Promise<SessionProjectPage> {
  if (query === "slow")
    await new Promise((resolve) => setTimeout(resolve, 400));
  if (query === "offline") throw new Error("offline");
  const matches = projects.filter(
    (p) => !query || p.path.includes(query.toLowerCase()),
  );
  const offset = Number(cursor ?? 0);
  return {
    items: matches.slice(offset, offset + 40),
    nextCursor: matches.length > offset + 40 ? String(offset + 40) : null,
    total: matches.length,
    selected: projects.find((p) => p.id === selectedId) ?? null,
    coverage: "partial",
    asOf: "2026-10-19T12:00:00Z",
  };
}
