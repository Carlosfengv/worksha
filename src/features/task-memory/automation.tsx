import { useState } from "react";
import { Button } from "@/components/ui/button";
import { Checkbox } from "@/components/ui/checkbox";
import {
  Combobox,
  ComboboxContent,
  ComboboxEmpty,
  ComboboxInput,
  ComboboxItem,
  ComboboxList,
} from "@/components/ui/combobox";
import { useAgentDirectory } from "@/shared/hooks/use-agent-directory";
import { usePollingResource } from "@/shared/hooks/use-polling-resource";
import { formatDateTime } from "@/shared/lib/date-time";
import { memoryApi } from "./api";
import type {
  AutomationConfig,
  AutomationOptions,
  AutomationRule,
} from "./types";

type Props = {
  busy: boolean;
  run: (action: () => Promise<void>) => void;
  message: (text: string) => void;
};
function Choice({
  label,
  choices,
  value,
  onChange,
  disabled,
}: {
  label: string;
  choices: { id: string; label: string }[];
  value: string;
  onChange: (id: string) => void;
  disabled: boolean;
}) {
  const name = (id: string) =>
    choices.find((c) => c.id === id)?.label ?? "原选项已不可用";
  return (
    <div className="space-y-2">
      <p className="text-label font-medium">{label}</p>
      <Combobox<string>
        items={choices.map((c) => c.id)}
        disabled={disabled}
        value={value || null}
        itemToStringLabel={name}
        onValueChange={(v) => onChange(v ?? "")}
      >
        <ComboboxInput
          aria-label={label}
          placeholder={`搜索${label}`}
          triggerAriaLabel={`展开${label}`}
        />
        <ComboboxContent>
          <ComboboxEmpty>没有匹配项</ComboboxEmpty>
          <ComboboxList>
            {(id: string) => (
              <ComboboxItem key={id} value={id}>
                {name(id)}
              </ComboboxItem>
            )}
          </ComboboxList>
        </ComboboxContent>
      </Combobox>
    </div>
  );
}

export function AutomationPanel({
  expanded,
  toggle,
  ...props
}: Props & { expanded: boolean; toggle: () => void }) {
  const view = usePollingResource(
    "memory-rules",
    memoryApi.automation,
    true,
    expanded ? 5000 : 30000,
  );
  const [project, setProject] = useState("");
  const data = view.data?.data;
  const visible = data?.projects.find((p) => p.id === project);
  const rule = data?.rules.find((r) => r.projectId === project);
  const active = data?.rules.filter((r) => r.active) ?? [];
  const activeInjection = active.filter(
    (r) => r.config?.recipients.length,
  ).length;
  const pause = (r: AutomationRule) =>
    props.run(async () => {
      await memoryApi.pause(view.data!.scope, r.projectId, r.id);
      await view.invalidate();
      props.message("已暂停该项目的自动整理与注入。已发出的内容无法收回。");
    });
  return (
    <section
      className="space-y-3 rounded-xl border border-border p-4"
      aria-label="自动化设置"
    >
      <div className="flex flex-wrap items-center justify-between gap-2">
        <div>
          <h3 className="text-body font-medium">自动整理与跨 Agent 注入</h3>
          <p className="text-label text-fg-muted">
            {view.error
              ? "暂时无法核对授权"
              : !data
                ? "正在读取模型服务…"
                : active.length
                  ? `${active.length} 个项目自动整理 · ${activeInjection} 个项目允许注入`
                  : data.rules.length
                    ? "自动化已暂停，需确认授权"
                    : "尚未授权 · 手动整理仍可用"}
          </p>
        </div>
        <Button
          variant="secondary"
          disabled={props.busy}
          aria-expanded={expanded}
          onClick={toggle}
        >
          {expanded ? "收起设置" : "配置自动化"}
        </Button>
      </div>
      {expanded &&
        (view.error ? (
          <div role="alert">
            {view.error}{" "}
            <Button variant="ghost" onClick={() => void view.reload()}>
              重试
            </Button>
          </div>
        ) : (
          data && (
            <>
              {data.rules
                .filter((r) => r.config)
                .map((r) => (
                  <div
                    key={r.id}
                    className="flex flex-wrap items-center justify-between gap-3 border-t border-border pt-3"
                  >
                    <div className="min-w-0 text-body">
                      <p>
                        {data.projects.find((p) => p.id === r.projectId)?.name}{" "}
                        · {r.status}
                      </p>
                      <p className="text-label text-fg-muted">
                        {r.lastRun
                          ? `最近整理 ${formatDateTime(r.lastRun)} · `
                          : ""}
                        {r.config?.recipients.length
                          ? `已注入 ${r.injections} 次`
                          : "未授权注入"}
                        {r.lastInjection
                          ? ` · 最近注入 ${formatDateTime(r.lastInjection)}`
                          : ""}
                      </p>
                    </div>
                    <div className="flex gap-2">
                      <Button
                        size="sm"
                        variant="tertiary"
                        disabled={props.busy}
                        onClick={() => setProject(r.projectId)}
                      >
                        查看设置
                      </Button>
                      {r.active && (
                        <Button
                          size="sm"
                          variant="tertiary"
                          disabled={props.busy || r.status === "正在整理"}
                          onClick={() =>
                            props.run(async () => {
                              await memoryApi.check(
                                view.data!.scope,
                                r.projectId,
                                r.id,
                              );
                              props.message(
                                "已安排检查。内容没有变化时不会重复请求模型。",
                              );
                              await view.invalidate();
                            })
                          }
                        >
                          检查更新
                        </Button>
                      )}
                      {r.active && (
                        <Button
                          size="sm"
                          variant="secondary"
                          disabled={props.busy}
                          onClick={() => pause(r)}
                        >
                          暂停
                        </Button>
                      )}
                    </div>
                  </div>
                ))}
              {!data.services.length ? (
                <p role="status" className="text-body text-fg-muted">
                  暂无可用模型服务。请先发布固定模型服务，或将动态路由服务接入本机
                  Agent。暂不支持嵌套服务、账号池和部分订阅接口。
                </p>
              ) : !data.projects.length ? (
                <p role="status">
                  未找到可用的项目，请先检查原生会话授权和索引。
                </p>
              ) : (
                <>
                  <Choice
                    label="记忆项目"
                    disabled={props.busy}
                    value={visible?.id ?? ""}
                    choices={data.projects.map((p) => ({
                      id: p.id,
                      label: p.name + " · " + p.id.slice(-8),
                    }))}
                    onChange={setProject}
                  />
                  {visible && (
                    <RuleForm
                      key={JSON.stringify([
                        visible.id,
                        rule?.id,
                        view.data?.scope,
                      ])}
                      rule={rule}
                      options={data}
                      project={visible}
                      busy={props.busy}
                      save={(config) =>
                        props.run(async () => {
                          await memoryApi.configure(
                            view.data!.scope,
                            config,
                            rule?.id,
                          );
                          await view.invalidate();
                          props.message(
                            "已授权并安排整理。请在项目状态中核对结果。",
                          );
                        })
                      }
                    />
                  )}
                </>
              )}
            </>
          )
        ))}
    </section>
  );
}
function RuleForm({
  project,
  rule,
  options,
  busy,
  save,
}: {
  project: AutomationOptions["projects"][number];
  rule?: AutomationRule;
  options: AutomationOptions;
  busy: boolean;
  save: (config: AutomationConfig) => void;
}) {
  const { sourceName } = useAgentDirectory();
  const [organizer, setOrganizer] = useState(rule?.config?.organizer ?? "");
  const [agents, setAgents] = useState(
    () => rule?.config?.agents.filter((a) => project.agents.includes(a)) ?? [],
  );
  const [recipient, setRecipient] = useState(rule?.config?.recipients[0] ?? "");
  const [inject, setInject] = useState(Boolean(recipient));
  const [confirmed, setConfirmed] = useState(false);
  const valid = (id: string) => options.services.some((s) => s.id === id);
  const disabled =
    busy ||
    !agents.length ||
    !agents.every((a) => project.agents.includes(a)) ||
    !valid(organizer) ||
    (inject && !valid(recipient));
  return (
    <div className="space-y-4">
      <fieldset disabled={busy || confirmed} className="space-y-2">
        <legend className="text-label font-medium">允许参与的 Agent</legend>
        <div className="flex flex-wrap gap-4">
          {project.agents.map((a) => (
            <label key={a} className="flex items-center gap-2 text-body">
              <Checkbox
                disabled={busy || confirmed}
                checked={agents.includes(a)}
                onCheckedChange={(v) =>
                  setAgents((old) =>
                    v ? [...old, a] : old.filter((x) => x !== a),
                  )
                }
              />
              {sourceName(a)}
            </label>
          ))}
        </div>
      </fieldset>
      <Choice
        label="整理模型服务"
        choices={options.services}
        disabled={busy || confirmed}
        value={organizer}
        onChange={setOrganizer}
      />
      <p className="text-label text-fg-muted">
        立即检查，之后每 2 分钟检查一次。内容变化时，最多发送本项目最近 8
        个会话中的 48
        条摘录，包含提问、助手回复与失败状态。按字段保留最新决定，生成中英文检索词，保留手动确认的内容。
      </p>
      <label className="flex items-center gap-2 text-body font-medium">
        <Checkbox
          disabled={busy || confirmed}
          checked={inject}
          onCheckedChange={(v) => setInject(Boolean(v))}
        />
        跨 Agent 自动注入相关上下文
      </label>
      {inject && (
        <>
          <Choice
            label="接收上下文的模型服务"
            choices={options.services}
            disabled={busy || confirmed}
            value={recipient}
            onChange={setRecipient}
          />
          <p className="text-label text-fg-muted">
            仅作用于上述 Agent 通过 Worksha
            网关发给所选服务的本机请求。匹配同一项目的其他会话时，最多带入一项任务中的
            6 条用户内容，包含自动整理和已核对记忆。不会修改 Agent 设置。
          </p>
        </>
      )}
      <div className="flex flex-wrap items-center gap-3">
        {confirmed ? (
          <>
            <div className="w-full space-y-2 break-words text-label">
              {options.services
                .filter(
                  (s) => s.id === organizer || (inject && s.id === recipient),
                )
                .map((s) => (
                  <p key={s.id}>{s.label}</p>
                ))}
            </div>
            <p role="alert" className="w-full text-body">
              允许向所选服务发送此项目的历史摘录
              {inject ? "并在相关请求中带入记忆" : ""}
              ？动态路由可能在上述候选模型间切换或回退，内容可能交给多家供应商并产生费用。服务版本变更或重启后需重新确认。
            </p>
            <Button
              disabled={disabled}
              onClick={() =>
                save({
                  projectId: project.id,
                  organizer,
                  agents,
                  recipients: inject ? [recipient] : [],
                })
              }
            >
              确认授权并整理
            </Button>
            <Button
              disabled={busy}
              variant="secondary"
              onClick={() => setConfirmed(false)}
            >
              返回修改
            </Button>
          </>
        ) : (
          <Button disabled={disabled} onClick={() => setConfirmed(true)}>
            检查授权范围
          </Button>
        )}
      </div>
    </div>
  );
}
