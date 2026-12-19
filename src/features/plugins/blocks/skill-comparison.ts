import type {
  SkillCheckKind,
  SkillCounts,
  SkillPoint,
  SkillVerdict,
  SkillVersion,
} from "../../../../contracts/plugins/platform/types";

export const verdictNames: Record<SkillVerdict, string> = {
  pass: "通过",
  fail: "未通过",
  unknown: "待判定",
};
export const checkNames: Record<SkillCheckKind, string> = {
  execution: "执行证据",
  output: "关联产物",
  filename: "文件后缀",
  "reply-length": "回复长度",
  feedback: "本次贡献反馈",
  "turn-tokens": "回合 Token",
  duration: "调用耗时",
};
export const remedies: Record<SkillCheckKind, string> = {
  execution: "定位原会话中的报错，核对调用参数与前置条件。",
  output: "核对任务要求交付的回复或文件，检查写入回执。",
  filename: "在 Skill 的交付步骤中明确目标文件格式。",
  "reply-length": "检查回复是否省略了任务要求的内容。",
  feedback: "复查本次贡献反馈，核对采纳要求。",
  "turn-tokens": "检查同回合的重复请求和上下文用量。",
  duration: "检查耗时步骤和工具重试记录。",
};
export function versionLabel(version?: SkillVersion | null) {
  if (!version) return "版本未知";
  const { origin, label } = version;
  return origin === "fingerprint"
    ? "正文指纹 " + label.slice(0, 12)
    : label + (origin === "manual" ? " · 手动" : " · 记录");
}
export function versionKey(version: SkillVersion) {
  return version.origin + "|" + version.label;
}
export function rate(counts: SkillCounts) {
  const known = counts.pass + counts.fail;
  return known ? counts.pass / known : null;
}
export function summary(counts: SkillCounts) {
  const value = rate(counts);
  return (
    (value === null
      ? "暂无判定"
      : (100 * value).toFixed(1) +
        "% · " +
        counts.pass +
        "/" +
        (counts.pass + counts.fail)) +
    " · 待判定 " +
    counts.unknown
  );
}
export function count(points: SkillPoint[]) {
  const counts = { pass: 0, fail: 0, unknown: 0 };
  for (const point of points) counts[point.verdict]++;
  return counts;
}

// Every condition has equal weight, regardless of the number of repeated turns.
// A partial reading is null and must never be substituted with zero.
function difference(
  left: SkillPoint[],
  right: SkillPoint[],
  field: "tokens" | "durationMs",
) {
  const measured = (rows: SkillPoint[]) =>
    rows.flatMap((row) => (row[field] == null ? [] : [BigInt(row[field])]));
  const a = measured(left),
    b = measured(right);
  if (!a.length || !b.length) return null;
  const sum = (values: bigint[]) => values.reduce((total, x) => total + x, 0n);
  const numerator = sum(b) * BigInt(a.length) - sum(a) * BigInt(b.length);
  return Number(numerator) / (a.length * b.length);
}
export function comparePoints(points: SkillPoint[]) {
  const groups = new Map<string, SkillPoint[]>();
  for (const p of points) {
    if (!p.comparable || p.verdict === "unknown") continue;
    const group = groups.get(p.group) ?? [];
    group.push(p);
    groups.set(p.group, group);
  }
  const matched: SkillPoint[] = [];
  const pairs: Array<{
    group: string;
    delta: number;
    tokens: number | null;
    duration: number | null;
    variable: boolean;
  }> = [];
  for (const [group, rows] of groups) {
    const left = rows.filter((p) => !p.candidate),
      right = rows.filter((p) => p.candidate);
    const a = count(left),
      b = count(right);
    const baseline = rate(a),
      candidate = rate(b);
    if (baseline === null || candidate === null) continue;
    matched.push(...rows);
    pairs.push({
      group,
      delta: 100 * (candidate - baseline),
      variable: !!((a.pass && a.fail) || (b.pass && b.fail)),
      tokens: difference(left, right, "tokens"),
      duration: difference(left, right, "durationMs"),
    });
  }
  const average = (key: "tokens" | "duration" | "delta") => {
    const values = pairs.flatMap((pair) => pair[key] ?? []);
    return {
      n: values.length,
      value: values.length
        ? values.reduce((sum, v) => sum + v, 0) / values.length
        : null,
    };
  };
  return {
    pairs,
    matched,
    pass: average("delta"),
    tokens: average("tokens"),
    duration: average("duration"),
    improved: pairs.filter((p) => p.delta > 0).length,
    regressed: pairs.filter((p) => p.delta < 0).length,
    variable: pairs.filter((p) => p.variable).length,
  };
}
