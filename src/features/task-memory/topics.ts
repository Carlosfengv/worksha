import type { Summary } from "./types";

type Member = Extract<Summary, { title: string }>;
export type Topic = { id: string; title: string; members: Member[] };

// Group the complete filtered collection before slicing the current page.
// Group headers never inherit an individual record's actions or evidence.
export function topicIndex(items: Summary[], enabled: boolean) {
  const topics = new Map<string, Topic>();
  const headers = new Map<string, Topic>();
  if (!enabled) return { rows: items, topics, headers };
  const rows = items.filter((item) => {
    const section = item.knowledgeSection;
    if (
      !section ||
      item.unavailable ||
      item.group !== "review" ||
      !item.historical ||
      item.review !== "uncertain" ||
      item.autoUse?.paused ||
      item.expiredCount
    )
      return true;
    const current = topics.get(section.id);
    if (!current) {
      topics.set(section.id, { ...section, members: [item] });
      return true;
    }
    current.members.push(item);
    headers.set(current.members[0].id, current);
    return false;
  });
  return { rows, topics, headers };
}
