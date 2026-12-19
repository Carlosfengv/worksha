import { useState } from "react";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
} from "@/components/ui/select";
import type { SkillRules } from "../../../../contracts/plugins/platform/types";

const outputs = {
  any: "回复或文件",
  reply: "回复",
  file: "文件写入",
  both: "回复及文件写入",
};
const policies = {
  adopted: "本次贡献可修改后采纳",
  direct: "本次贡献须直接采纳",
  evidence: "不要求反馈",
};
export function ruleText(r: SkillRules, historical = false) {
  return [
    outputs[r.output],
    historical && r.acceptance !== "evidence"
      ? r.acceptance === "direct"
        ? "只接受直接采纳"
        : "允许修改后采纳"
      : policies[r.acceptance],
    r.fileSuffix && "后缀 " + r.fileSuffix,
    r.minReplyChars && "回复 ≥ " + r.minReplyChars + " 字符",
    r.maxTurnTokens && "回合 ≤ " + r.maxTurnTokens + " Token",
    r.maxDurationMs && "耗时 ≤ " + r.maxDurationMs + " ms",
  ]
    .filter(Boolean)
    .join(" · ");
}
export function RuleEditor({
  rules,
  includeWrites,
  save,
  busy,
}: {
  rules: SkillRules;
  includeWrites: boolean;
  save: (rules: SkillRules) => Promise<boolean>;
  busy: boolean;
}) {
  const [edit, setEdit] = useState(false);
  const [output, setOutput] = useState(rules.output);
  const [acceptance, setAcceptance] = useState(rules.acceptance);
  const reply = output === "reply" || output === "both";
  const file = output === "file" || output === "both";
  function number(
    label: string,
    field: "minReplyChars" | "maxTurnTokens" | "maxDurationMs",
  ) {
    return (
      <label className="space-y-1 text-label">
        {label}
        <Input
          type="number"
          min={1}
          max={4294967295}
          step={1}
          name={field}
          placeholder="不限"
          defaultValue={rules[field] ?? ""}
        />
      </label>
    );
  }
  if (!edit)
    return (
      <div className="flex flex-wrap items-center gap-3">
        <h3 className="text-body font-medium">交付检查规则</h3>
        <span className="min-w-0 flex-1 text-body text-fg-muted wrap-anywhere">
          {ruleText(rules)}
        </span>
        <Button
          size="sm"
          variant="secondary"
          disabled={busy}
          onClick={() => {
            setOutput(rules.output);
            setAcceptance(rules.acceptance);
            setEdit(true);
          }}
        >
          编辑规则
        </Button>
      </div>
    );
  return (
    <form
      aria-label="交付检查规则"
      className="space-y-3 rounded-lg bg-surface-subtle p-4"
      onSubmit={async (event) => {
        event.preventDefault();
        const data = new FormData(event.currentTarget);
        const rules = {
          output,
          acceptance,
          fileSuffix: String(data.get("fileSuffix") ?? "").trim() || null,
          minReplyChars: Number(data.get("minReplyChars")) || null,
          maxTurnTokens: Number(data.get("maxTurnTokens")) || null,
          maxDurationMs: Number(data.get("maxDurationMs")) || null,
        };
        if (!busy && (await save(rules))) setEdit(false);
      }}
    >
      <h3 className="text-body font-medium">交付检查规则</h3>
      <div className="grid gap-3 sm:grid-cols-2 xl:grid-cols-3">
        <div className="space-y-1 text-label">
          预期产物
          <Select
            value={output}
            onValueChange={(v) => {
              if (v && Object.hasOwn(outputs, v))
                setOutput(v as SkillRules["output"]);
            }}
          >
            <SelectTrigger aria-label="预期产物" />
            <SelectContent>
              {Object.entries(outputs)
                .filter(
                  ([key]) => includeWrites || key === "any" || key === "reply",
                )
                .map(([key, label]) => (
                  <SelectItem key={key} value={key}>
                    {label}
                  </SelectItem>
                ))}
            </SelectContent>
          </Select>
        </div>
        <div className="space-y-1 text-label">
          贡献反馈要求
          <Select
            value={acceptance}
            onValueChange={(v) => {
              if (v && Object.hasOwn(policies, v))
                setAcceptance(v as SkillRules["acceptance"]);
            }}
          >
            <SelectTrigger aria-label="贡献反馈要求" />
            <SelectContent>
              {Object.entries(policies).map(([key, label]) => (
                <SelectItem key={key} value={key}>
                  {label}
                </SelectItem>
              ))}
            </SelectContent>
          </Select>
        </div>
        {file && (
          <label className="space-y-1 text-label">
            文件后缀
            <Input
              name="fileSuffix"
              pattern={"[^/\\\\*?]*"}
              maxLength={80}
              placeholder="如 .md，留空不限"
              defaultValue={rules.fileSuffix ?? ""}
            />
          </label>
        )}
        {reply && number("最少回复字符", "minReplyChars")}
        {number("回合 Token 上限", "maxTurnTokens")}
        {number("调用耗时上限（ms）", "maxDurationMs")}
      </div>
      <p className="text-label text-fg-muted">
        同名 Skill
        共用规则。保存后重新检查可见记录。采纳要求只看本次贡献反馈，产物评价单独统计。回合用量包含其他工作。
      </p>
      <div className="flex justify-end gap-2">
        <Button
          type="button"
          variant="secondary"
          size="sm"
          disabled={busy}
          onClick={() => setEdit(false)}
        >
          取消
        </Button>
        <Button type="submit" size="sm" disabled={busy}>
          保存并检查
        </Button>
      </div>
    </form>
  );
}
