import { useState } from "react";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import type {
  SkillAssessment,
  SkillQualityAction,
  SkillVerdict,
} from "../../../../contracts/plugins/platform/types";
import {
  checkNames,
  remedies,
  verdictNames,
  versionLabel,
} from "./skill-comparison";

export type SaveQuality = (action: SkillQualityAction) => Promise<void>;
export function Verdict({ value }: { value: SkillVerdict }) {
  return (
    <span
      className={
        value === "fail"
          ? "text-fg-danger"
          : value === "unknown"
            ? "text-fg-muted"
            : "text-fg-success"
      }
    >
      {verdictNames[value]}
    </span>
  );
}

export function Assessment({
  data,
  target,
  save,
  affectedReports,
}: {
  data: SkillAssessment;
  target?: string;
  save: SaveQuality;
  affectedReports?: number;
}) {
  const [editing, setEditing] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState(false);
  const manual = !data.version || data.version.origin === "manual";
  const sample = data.sample;
  async function submit(values: FormData | null) {
    if (!target || busy) return;
    const get = (name: string) => String(values?.get(name) ?? "").trim();
    setBusy(true);
    setError(false);
    try {
      await save({
        kind: "set-case",
        targetId: target,
        fingerprint: data.fingerprint,
        sample: values
          ? {
              scenario: get("scenario"),
              environment: get("environment"),
              version: manual ? get("version") : null,
            }
          : null,
      });
      setEditing(false);
    } catch {
      setError(true);
    } finally {
      setBusy(false);
    }
  }
  return (
    <section
      aria-label="规则检查"
      className="space-y-2 border-t border-border pt-3 text-body"
    >
      <div className="flex flex-wrap items-center gap-2">
        <h3 className="font-medium">规则检查</h3>
        <Verdict value={data.verdict} />
        <span
          className="ml-auto text-label text-fg-muted"
          title={data.version?.label}
        >
          {versionLabel(data.version)}
        </span>
      </div>
      <details className="space-y-2 text-label">
        <summary className="cursor-pointer text-fg-muted">
          检查依据 · 仅核对已记录条件，未验证内容正确性
        </summary>
        <dl className="grid grid-cols-[auto_minmax(0,1fr)] gap-x-4 gap-y-1 text-label">
          {data.checks.map((check) => (
            <div className="contents" key={check.kind}>
              <dt className="text-fg-muted">{checkNames[check.kind]}</dt>
              <dd className="wrap-anywhere">
                <Verdict value={check.verdict} /> · {check.evidence}
                {check.verdict === "fail" && (
                  <p className="text-fg-muted">{remedies[check.kind]}</p>
                )}
              </dd>
            </div>
          ))}
        </dl>
      </details>
      {target && data.skillId !== "unknown" ? (
        editing ? (
          <form
            aria-label="基准样本"
            className="space-y-2 rounded-md bg-surface-subtle p-3"
            onSubmit={(e) => {
              e.preventDefault();
              void submit(new FormData(e.currentTarget));
            }}
          >
            <p className="text-label text-fg-muted">
              同一测试任务和输入条件请使用相同标注。只保存标签和观测标识，请勿填写提示词或敏感内容。
            </p>
            <div className="grid gap-2 sm:grid-cols-2">
              <label className="text-label">
                测试任务
                <Input
                  required
                  name="scenario"
                  maxLength={80}
                  pattern={".*\\S.*"}
                  placeholder="如 导出月报"
                  defaultValue={sample?.scenario}
                />
              </label>
              <label className="text-label">
                输入与环境
                <Input
                  required
                  name="environment"
                  maxLength={80}
                  pattern={".*\\S.*"}
                  placeholder="如 12 月台账 · 默认配置"
                  defaultValue={sample?.environment}
                />
              </label>
              {manual && (
                <label className="text-label">
                  手动标注版本
                  <Input
                    required
                    name="version"
                    maxLength={80}
                    pattern={".*\\S.*"}
                    placeholder="如 v1.0"
                    defaultValue={sample?.version ?? ""}
                  />
                </label>
              )}
            </div>
            {sample && (
              <p className="text-label text-fg-muted">
                {affectedReports == null
                  ? "移出后，含此样本的历史报告将隐藏。"
                  : "移出后会隐藏 " +
                    affectedReports +
                    " 份相关报告，报告仍保留。"}
              </p>
            )}
            <div className="flex justify-end gap-2">
              {sample && (
                <Button
                  type="button"
                  size="sm"
                  variant="ghost"
                  disabled={busy}
                  onClick={() => void submit(null)}
                >
                  移出基准
                </Button>
              )}
              <Button
                type="button"
                size="sm"
                variant="secondary"
                disabled={busy}
                onClick={() => setEditing(false)}
              >
                取消
              </Button>
              <Button type="submit" size="sm" disabled={busy}>
                保存样本
              </Button>
            </div>
          </form>
        ) : (
          <div className="flex items-center justify-between gap-2 text-label">
            <span className="text-fg-muted wrap-anywhere">
              {sample
                ? sample.scenario + " · " + sample.environment
                : "将此记录加入历史样本，无需调用模型。"}
            </span>
            <Button
              size="xs"
              variant="secondary"
              onClick={() => {
                setError(false);
                setEditing(true);
              }}
            >
              {sample ? "编辑基准样本" : "加入基准"}
            </Button>
          </div>
        )
      ) : (
        <p className="text-label text-fg-muted">
          缺少 Skill 名称或回合，无法加入基准。
        </p>
      )}
      {error && (
        <p role="alert" className="text-label text-fg-danger">
          样本保存失败，请核对当前记录与权限后重试。
        </p>
      )}
    </section>
  );
}
