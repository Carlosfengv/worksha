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
export function Choice({
  inline = false,
  label,
  choices,
  value,
  onChange,
  disabled,
}: {
  inline?: boolean;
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
      <p className={inline ? "sr-only" : "text-label font-medium"}>{label}</p>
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

type Project = AutomationOptions["projects"][number];
type Service = AutomationOptions["services"][number];

// Only recommend a service when the local connections disambiguate it.
// Seeing a project in an Agent's transcript does not imply a gateway binding.
function recommend(project: Project, services: Service[]) {
  const scores = services.map(
    (s) => s.agents.filter((a) => project.observed.includes(a)).length,
  );
  const best = Math.max(0, ...scores);
  const matches = services.filter((_, i) => scores[i] === best);
  return matches.length === 1 ? matches[0] : undefined;
}

const supportsCommands = (agents: string[]) =>
  agents.some((a) => a === "claude" || a === "opencode");

// Never replace a paused grant with today's recommendation. Only offer
// the shortcut for the same current versions and future-only scope.
function restorable(
  project: Project,
  services: Service[],
  rule?: AutomationRule,
) {
  const saved = rule?.config;
  if (
    !saved ||
    rule.active ||
    saved.projectId !== project.id ||
    !saved.futureOnly ||
    !saved.confirmedOnly ||
    saved.expandTitles ||
    !saved.agents.some((a) => project.observed.includes(a)) ||
    !saved.agents.every((a) => project.agents.includes(a)) ||
    saved.recipients.length > 1
  )
    return;
  const organizer = services.find((s) => s.id === saved.organizer);
  const recipient = services.find((s) => s.id === saved.recipients[0]);
  if (!organizer || (saved.recipients.length && !recipient)) return;
  return { saved, organizer, recipient };
}

export function AutomationPanel({
  project,
  options,
  scope,
  reload,
  ...props
}: Props & {
  project: Project;
  options: AutomationOptions;
  scope: string;
  reload: () => Promise<void>;
}) {
  const { sourceName, configAgentName } = useAgentDirectory();
  const [expanded, setExpanded] = useState(false);
  const [advanced, setAdvanced] = useState(false);
  const [chosen, setChosen] = useState("");
  const rule = options.rules.find((r) => r.projectId === project.id);
  const service = chosen
    ? options.services.find((s) => s.id === chosen)
    : recommend(project, options.services);
  const agents = project.agents.filter(
    (a) => project.observed.includes(a) || service?.agents.includes(a),
  );
  const connected = agents.filter((a) => service?.agents.includes(a));
  const save = (config: AutomationConfig) =>
    props.run(async () => {
      await memoryApi.configure(scope, config, rule?.id);
      setAdvanced(false);
      await reload();
      props.message(
        "已开启项目记忆。可随时暂停，服务重启或授权变化后需重新确认。",
      );
    });
  const enable = (share: boolean) => {
    if (!service) return;
    save({
      projectId: project.id,
      agents,
      organizer: service.id,
      recipients: share ? [service.id] : [],
      confirmedOnly: true,
      autoDecisions: share,
      resumeTasks: share,
      chatCommands: share && supportsCommands(connected),
      futureOnly: true,
    });
  };
  const config = rule?.active ? rule.config : null;
  const resume = restorable(project, options.services, rule);
  const names = (ids: string[]) => ids.map((a) => sourceName(a)).join("、");
  const recipients = config?.agents.filter((agent) =>
    options.services.some(
      (s) => config.recipients.includes(s.id) && s.agents.includes(agent),
    ),
  );
  const status = !config
    ? rule
      ? "已暂停 · 重新授权后才能自动整理和使用"
      : "仅手动记录 · 不会自动带入对话"
    : !config.recipients.length
      ? "仅自动整理 · 不会自动带入对话"
      : recipients?.length
        ? "已开启自动整理 · 匹配时可带入 " + names(recipients)
        : "已开启自动整理 · 接收方待核对";
  return (
    <section
      className={
        expanded ? "space-y-3 rounded-xl border border-border p-4" : "space-y-1"
      }
      aria-label="项目记忆设置"
    >
      <div className="flex flex-wrap items-center justify-between gap-2">
        <h3 className="min-w-0 break-words text-body">{status}</h3>
        <Button
          size="sm"
          variant="secondary"
          disabled={props.busy}
          aria-expanded={expanded}
          onClick={() => {
            setExpanded(!expanded);
            if (rule && !rule.active) setAdvanced(!expanded);
          }}
        >
          {expanded
            ? "收起"
            : config
              ? "管理自动记忆"
              : rule
                ? "调整授权"
                : "设置自动记忆"}
        </Button>
      </div>
      {rule && (
        <p className="text-label text-fg-muted" role="status">
          {rule.lastSuccess
            ? "上次整理成功 · " + formatDateTime(rule.lastSuccess)
            : "暂无成功整理记录"}
          {rule.coverage && (
            <>
              {" "}
              · 上次处理 {rule.coverage.sessions} / {rule.coverage.available}{" "}
              个会话 · {rule.coverage.excerpts} 条摘录
              {(rule.coverage.partial ||
                rule.coverage.sessions < rule.coverage.available) &&
                " · 未覆盖全部内容"}
              {!!rule.coverage.rejected &&
                " · 已跳过 " + rule.coverage.rejected + " 组无可靠来源的建议"}
            </>
          )}
          {rule.active && !expanded && " · " + rule.status}
          {config?.resumeTasks && " · 明确续做时可带入新待办"}
        </p>
      )}
      {resume && !expanded && (
        <div className="flex flex-wrap items-center gap-x-3 gap-y-2 text-label">
          <p className="break-words text-label">
            参与整理 · {names(resume.saved.agents)}
          </p>
          <p className="min-w-52 flex-1 break-words text-label text-fg-muted">
            仅将恢复后的新对话摘录发送到 {resume.organizer.label}
            ，可能产生费用。
            {resume.recipient
              ? `相关提问可将已确认的约定带入${resume.recipient.id === resume.organizer.id ? "同一服务" : resume.recipient.label}。`
              : "仅自动整理，不会把记忆带入对话。"}
            {resume.saved.resumeTasks &&
              "明确续做时可带入恢复授权后的任务待办。"}
            {resume.saved.autoDecisions && "明确决定会自动记住。"}
            {resume.saved.chatCommands &&
              "允许在对话中记住约定，也可忘记唯一匹配的自动决定。"}
          </p>
          <Button
            size="sm"
            disabled={props.busy}
            onClick={() => save(resume.saved)}
          >
            确认按原设置恢复
          </Button>
        </div>
      )}
      {rule && !config && !resume && !expanded && (
        <p className="text-label text-fg-muted">
          请重新核对参与的 Agent、模型服务和历史会话范围。
        </p>
      )}
      {expanded && (
        <>
          <div className="flex flex-wrap items-center justify-between gap-2 border-t border-border pt-3">
            <p className="text-label text-fg-muted">
              {config
                ? "参与整理 · " + names(config.agents)
                : "自动整理需要授权模型服务，可单独选择是否在对话中使用。"}
            </p>
            <Button
              variant="tertiary"
              size="sm"
              disabled={props.busy}
              aria-expanded={advanced}
              onClick={() => setAdvanced(!advanced)}
            >
              {advanced ? "收起高级设置" : "高级设置"}
            </Button>
          </div>
          {rule?.active && config ? (
            <>
              <div className="space-y-1 text-body">
                <p>
                  {rule.status}
                  {rule.lastRun ? " · " + formatDateTime(rule.lastRun) : ""}
                </p>
                <p className="break-words text-label text-fg-muted">
                  整理服务 ·{" "}
                  {options.services.find((s) => s.id === config.organizer)
                    ?.label ?? "服务信息不可用"}
                </p>
                {config.recipients.length > 0 && (
                  <p className="text-label text-fg-muted">
                    {config.autoDecisions
                      ? "明确决定自动记住，其他建议等你核对"
                      : config.confirmedOnly
                        ? "只带入已确认的约定"
                        : "包含未经核对的自动记忆"}{" "}
                    · 已附带 {rule.injections} 次
                    {rule.lastInjection
                      ? " · 最近 " + formatDateTime(rule.lastInjection)
                      : ""}
                  </p>
                )}
              </div>
              {config.chatCommands && (
                <div className="space-y-2 border-t border-border pt-3">
                  {rule.lastCommand ? (
                    <p role="status" className="break-words text-body">
                      最近一次对话操作 · {formatDateTime(rule.lastCommand.at)} ·{" "}
                      {rule.lastCommand.status}
                    </p>
                  ) : (
                    <p role="status" className="text-body">
                      本项目暂无可核对的对话操作。
                    </p>
                  )}
                  <p className="text-label text-fg-muted">
                    请以这里的操作时间和记忆列表为准。临时会话和未授权项目中的回复不会更改
                    Worksha 记忆。
                  </p>
                  <details className="space-y-2 text-label text-fg-muted">
                    <summary>在对话里管理记忆</summary>
                    <p>
                      在已连接的 Claude Code 或 OpenCode
                      中单独发一句「记住：账单导出使用 CSV 格式」。
                    </p>
                    <p>
                      「记住这个」和「以后都用这个方案」只引用本次会话里你上一条明确约定。若方案由助手提出，请先用自己的话写明。
                    </p>
                    <p>
                      「忘掉刚才的决定」只移除刚提到的一条自动决定。也可说「忘记：账单导出」。同名多条或手动改过的记忆需要在这里核对。原会话仍会保留。
                    </p>
                  </details>
                </div>
              )}
              <div className="flex flex-wrap items-center gap-2">
                <Button
                  variant="secondary"
                  disabled={props.busy || rule.status === "正在整理"}
                  onClick={() =>
                    props.run(async () => {
                      await memoryApi.check(scope, project.id, rule.id);
                      props.message(
                        "已安排检查。内容未变化时不会重复请求模型。",
                      );
                      await reload();
                    })
                  }
                >
                  检查更新
                </Button>
                <Button
                  variant="ghost"
                  disabled={props.busy}
                  onClick={() =>
                    props.run(async () => {
                      await memoryApi.pause(scope, project.id, rule.id);
                      await reload();
                      props.message(
                        "已暂停该项目的自动整理与注入。已发出的内容无法收回。",
                      );
                    })
                  }
                >
                  暂停
                </Button>
              </div>
            </>
          ) : !options.services.length ? (
            <p role="status" className="text-body text-fg-muted">
              暂无可用模型服务。可以手动整理，或先在模型服务中发布服务并接入本机
              Agent。
            </p>
          ) : rule ? (
            !advanced && (
              <p className="text-label text-fg-muted">
                在高级设置中核对来源和服务。历史会话和未经核对的建议需要重新选择。
              </p>
            )
          ) : (
            !advanced && (
              <>
                {!recommend(project, options.services) && (
                  <Choice
                    label="选择已有服务"
                    choices={options.services}
                    value={chosen}
                    onChange={setChosen}
                    disabled={props.busy}
                  />
                )}
                {service && (
                  <div className="space-y-2 text-body">
                    <p className="break-words">参与整理 · {names(agents)}</p>
                    <p className="break-words">模型服务 · {service.label}</p>
                    <p className="text-label text-fg-muted">
                      每两分钟检查一次。仅将开启后的提问、回复与失败摘录发送给上述服务，动态路由可能切换或回退到其他候选模型，可能产生费用。
                    </p>
                    <p className="text-label text-fg-muted">
                      {connected.length
                        ? "仅在本项目的相关请求中向 " +
                          connected.map((a) => configAgentName(a)).join("、") +
                          " 带入任务名和约定。明确续做时还会带入新对话中留下的相关待办。开启跨会话使用后，能从原话核实的明确决定会自动记住，存疑或有冲突时等你确认。可随时撤销，或在高级设置中改为逐条确认。"
                        : "未识别到接入此服务的 Agent，暂时只能整理。"}
                    </p>
                    {supportsCommands(connected) && (
                      <p className="text-label text-fg-muted">
                        开启跨会话使用也允许在 Claude Code 和 OpenCode
                        对话中直接记住约定、忘记唯一匹配的自动决定。忘记会移除本地记忆和旧分享，保留原会话。可在高级设置中单独关闭。
                      </p>
                    )}
                    <div className="flex flex-wrap items-center gap-2 pt-1">
                      {connected.length > 0 && (
                        <Button
                          disabled={props.busy || !agents.length}
                          onClick={() => enable(true)}
                        >
                          {agents.length > 1
                            ? "开启整理与跨 Agent 使用"
                            : "开启整理与跨会话使用"}
                        </Button>
                      )}
                      <Button
                        variant="secondary"
                        disabled={props.busy || !agents.length}
                        onClick={() => enable(false)}
                      >
                        仅自动整理
                      </Button>
                    </div>
                  </div>
                )}
              </>
            )
          )}
          {advanced && options.services.length > 0 && (
            <RuleForm
              key={rule?.id}
              rule={rule}
              options={options}
              project={project}
              busy={props.busy}
              save={save}
            />
          )}
          <p className="text-label text-fg-muted">
            临时会话 · 在新对话第一句用「临时会话：」开头，Worksha
            不会带入或整理这段会话。Agent 仍会保留自己的记录。
          </p>
        </>
      )}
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
  const [resumeTasks, setResumeTasks] = useState(
    Boolean(rule?.config?.resumeTasks),
  );
  const [history, setHistory] = useState(false);
  const [unreviewed, setUnreviewed] = useState(false);
  const [autoDecisions, setAutoDecisions] = useState(
    Boolean(rule?.config?.autoDecisions),
  );
  const [confirmed, setConfirmed] = useState(false);
  const [commands, setCommands] = useState(Boolean(rule?.config?.chatCommands));
  const canManage =
    inject &&
    autoDecisions &&
    !history &&
    !unreviewed &&
    supportsCommands(agents);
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
      <label className="flex items-center gap-2 text-body">
        <Checkbox
          disabled={busy || confirmed}
          checked={history}
          onCheckedChange={(v) => setHistory(Boolean(v))}
        />
        整理开启前的历史会话（历史建议不会自动成为新决定）
      </label>
      {history && inject && (
        <p className="text-label text-fg-muted">
          本次授权还会从已确认的历史任务中提取最多 96
          个业务名和操作名，发送给整理服务生成中英文检索别称。每次授权最多额外调用一次模型，可能产生费用。再次授权可为同一版本补充一次别称。别称仅用于本机匹配。
        </p>
      )}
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
          <label className="flex items-center gap-2 text-body">
            <Checkbox
              disabled={busy || confirmed || unreviewed}
              checked={autoDecisions && !unreviewed}
              onCheckedChange={(v) => setAutoDecisions(Boolean(v))}
            />
            自动记住新对话中的明确决定，遇到冲突先核对
          </label>
          <label className="flex items-center gap-2 text-body">
            <Checkbox
              disabled={busy || confirmed || unreviewed}
              checked={resumeTasks && !unreviewed}
              onCheckedChange={(v) => setResumeTasks(Boolean(v))}
            />
            明确续做同一任务时，带入授权后新提出的待办
          </label>
          {canManage && (
            <label className="flex items-center gap-2 text-body">
              <Checkbox
                disabled={busy || confirmed}
                checked={commands}
                onCheckedChange={(v) => setCommands(Boolean(v))}
              />
              允许在 Claude Code 和 OpenCode 对话中记住或忘记单条自动决定
            </label>
          )}
          <label className="flex items-center gap-2 text-body">
            <Checkbox
              disabled={busy || confirmed || autoDecisions || resumeTasks}
              checked={unreviewed}
              onCheckedChange={(v) => setUnreviewed(Boolean(v))}
            />
            允许带入尚未确认的自动记忆
          </label>
          <p className="text-label text-fg-muted">
            仅作用于上述 Agent 通过 Worksha
            网关发给所选服务的本机请求。匹配同一项目的其他会话时，最多带入一项任务中的
            6
            条用户内容。默认只带入逐条确认的任务名和约定。自动记住仅适用于新对话。不会修改
            Agent 设置。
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
              允许向所选服务发送此项目的{history ? "历史及后续" : "后续"}摘录
              {history && inject ? "、已确认任务的标题词" : ""}
              {inject ? "并在相关请求中带入记忆" : ""}
              {inject && autoDecisions && !unreviewed
                ? "，自动记住你明确作出的新决定"
                : ""}
              {inject && resumeTasks && !unreviewed && "，明确续做时带入新待办"}
              {canManage && commands
                ? "，并允许通过对话直接记住约定、移除唯一匹配的自动决定和旧分享"
                : ""}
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
                  confirmedOnly: !unreviewed,
                  autoDecisions: inject && autoDecisions && !unreviewed,
                  chatCommands: canManage && commands,
                  futureOnly: !history,
                  resumeTasks: inject && resumeTasks && !unreviewed,
                  reviewHistory:
                    history && inject && autoDecisions && !unreviewed,
                  expandTitles: history && inject,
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
