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
  const [showHistory, setShowHistory] = useState(false);
  const [chosen, setChosen] = useState("");
  const rule = options.rules.find((r) => r.projectId === project.id);
  const [keep, setKeep] = useState<{ id?: string; value: boolean }>();
  const pause = rule && (
    <Button
      variant="ghost"
      disabled={props.busy}
      onClick={() =>
        props.run(async () => {
          await memoryApi.pause(scope, project.id, rule.id);
          setKeep(undefined);
          setAdvanced(false);
          setExpanded(false);
          await reload();
          props.message("已暂停该项目的自动记忆。已发送的内容无法收回。");
        })
      }
    >
      暂停
    </Button>
  );
  if (rule?.restoring) {
    return (
      <section
        aria-label="项目记忆设置"
        className="flex flex-wrap items-center justify-between gap-2"
      >
        <p className="text-body font-medium" role="status">
          正在恢复自动记忆
        </p>
        {pause}
      </section>
    );
  }
  const persistent =
    keep && keep.id === rule?.id
      ? keep.value
      : Boolean(rule?.active && rule.persistent);
  const duration = (
    <label className="flex items-center gap-2 text-body">
      <Checkbox
        checked={persistent}
        disabled={props.busy}
        onCheckedChange={(value) =>
          setKeep({ id: rule?.id, value: Boolean(value) })
        }
      />
      重启后继续此项目的自动记忆
    </label>
  );
  const service = chosen
    ? options.services.find((s) => s.id === chosen)
    : recommend(project, options.services);
  const agents = project.agents.filter(
    (a) => project.observed.includes(a) || service?.agents.includes(a),
  );
  const connected = agents.filter((a) => service?.agents.includes(a));
  const save = (config: AutomationConfig, reprocessHistory = false) =>
    props.run(async () => {
      await memoryApi.configure(
        scope,
        config,
        rule?.id,
        persistent,
        reprocessHistory,
      );
      setKeep(undefined);
      setAdvanced(false);
      await reload();
      props.message(
        persistent
          ? "已开启自动记忆，重启后继续。"
          : "已开启本次运行的自动记忆。",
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
  const saved = !rule?.active ? rule?.config : undefined;
  const restoreFacts =
    saved?.useProjectFacts &&
    saved.agents.every((a) => project.agents.includes(a)) &&
    saved.recipients.length === 1 &&
    saved.recipients[0] === saved.organizer
      ? options.services.find((s) => s.id === saved.organizer)
      : undefined;
  const names = (ids: string[]) => ids.map((a) => sourceName(a)).join("、");
  const recipients = config?.agents.filter((agent) =>
    options.services.some(
      (s) => config.recipients.includes(s.id) && s.agents.includes(agent),
    ),
  );
  const status = !config
    ? rule
      ? "自动记忆已暂停 · 需重新授权"
      : "自动记忆未开启"
    : !config.recipients.length
      ? "仅自动整理 · 不会自动带入对话"
      : recipients?.length
        ? "已开启自动整理 · 匹配时可带入 " + names(recipients)
        : "已开启自动整理 · 尚未连接对话";
  return (
    <section
      className={
        expanded
          ? "space-y-3 rounded-lg border border-border bg-surface-subtle p-4"
          : "space-y-2"
      }
      aria-label="项目记忆设置"
    >
      <div className="flex flex-wrap items-center justify-between gap-2">
        <h3 className="min-w-0 break-words text-body font-medium">{status}</h3>
        {rule?.active && (
          <span className="text-label text-fg-muted">
            {rule.persistent ? "重启后继续" : "仅本次运行"}
          </span>
        )}
        {rule && !expanded && !rule.history?.interrupted && (
          <span className="text-label text-fg-muted">
            {rule.active
              ? rule.status
              : rule.history &&
                `已整理 ${rule.history.processed} / ${rule.history.main} 个主会话`}
          </span>
        )}
        <div className="mr-auto" />
        {rule && (
          <Button
            variant="ghost"
            size="sm"
            aria-expanded={showHistory}
            onClick={() => setShowHistory(!showHistory)}
          >
            {showHistory ? "收起记录" : "整理记录"}
          </Button>
        )}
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
      {saved && restoreFacts && !expanded && (
        <details className="space-y-2 text-body">
          <summary className="cursor-pointer text-fg-brand">
            恢复项目核验与自动使用
          </summary>
          <p>
            将 {names(saved.agents)}{" "}
            的历史及新增对话摘录、同分支代码、测试和规范片段及相对路径发送给{" "}
            {restoreFacts.label}
            。可能包含未提交内容，动态路由可能切换供应商并产生费用。
          </p>
          <p>
            变更后自动复核，相关时带入已确认约定和核验结论。
            {saved.resumeTasks && "续做时带入待办。"}
            {saved.autoDecisions && "自动保存新的明确决定。"}
            {saved.chatCommands && "允许通过对话保存和移除决定。"}
            {saved.expandTitles && "使用已确认的标题词扩展搜索。"}
          </p>
          {duration}
          <Button disabled={props.busy} size="sm" onClick={() => save(saved)}>
            按原范围重新授权
          </Button>
        </details>
      )}
      {rule?.history?.interrupted && (
        <p className="text-label text-fg-warning" role="alert">
          历史整理已中断，进度已保留。继续处理未完成的会话可能再次计费。
        </p>
      )}
      {rule && showHistory && (
        <p
          className="space-y-1 rounded-lg bg-surface-subtle p-3 text-label text-fg-muted"
          role="status"
        >
          {rule.lastSuccess
            ? "上次整理成功 · " + formatDateTime(rule.lastSuccess)
            : "暂无成功整理记录"}
          {rule.coverage && !rule.config?.backfill && (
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
          {rule.history && <HistoryCoverage rule={rule} />}
        </p>
      )}
      {resume && !expanded && (
        <details className="space-y-2 text-body">
          <summary className="w-fit cursor-pointer text-fg-brand">
            按原设置恢复
          </summary>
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
          {duration}
          <Button
            size="sm"
            disabled={props.busy}
            onClick={() => save(resume.saved)}
          >
            确认按原设置恢复
          </Button>
        </details>
      )}
      {rule && !config && !resume && expanded && (
        <p className="text-label text-fg-muted">
          请重新核对 Agent、模型服务和会话范围。
        </p>
      )}
      {expanded && (
        <>
          <div className="flex flex-wrap items-center justify-between gap-2 border-t border-border pt-3">
            <p className="text-label text-fg-muted">
              {config ? "参与整理 · " + names(config.agents) : "自动记忆设置"}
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
                {config.deriveProject && (
                  <p className="text-label text-fg-muted">
                    {config.useProjectFacts
                      ? "同分支核验通过的规则可自动使用。"
                      : "相关提问可带入本地推演结果。"}
                  </p>
                )}
                {config.resumeTasks && (
                  <p className="text-label text-fg-muted">
                    继续任务时，自动带上相关待办。
                  </p>
                )}
                {config.recipients.length > 0 && (
                  <p className="text-label text-fg-muted">
                    {config.useProjectFacts
                      ? "只有冲突需要你决定"
                      : config.autoDecisions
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
                      还没有通过对话修改记忆。
                    </p>
                  )}
                  <details className="space-y-1 text-label text-fg-muted">
                    <summary className="cursor-pointer">
                      在对话里管理记忆
                    </summary>
                    <p>
                      临时会话和未授权项目不生效。可发送「记住：账单导出使用
                      CSV」「记住这个」或「忘掉刚才的决定」；同名多条或手动修改过的记忆需在此核对。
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
                {pause}
              </div>
            </>
          ) : !options.services.length ? (
            <p role="status" className="text-body text-fg-muted">
              暂无可用模型服务。仍可从会话添加记忆。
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
                      每两分钟将新对话的提问、回复和错误摘录发给所选服务。动态路由可能切换供应商并产生费用。
                    </p>
                    <p className="text-label text-fg-muted">
                      {connected.length
                        ? connected.map((a) => configAgentName(a)).join("、") +
                          " 可使用本项目的任务名、约定和续做待办。明确的决定自动保存，疑问和冲突由你确认。"
                        : "未识别到接入此服务的 Agent，暂时只能整理。"}
                    </p>
                    {supportsCommands(connected) && (
                      <p className="text-label text-fg-muted">
                        Claude Code 和 OpenCode
                        可按指令记住约定或忘记唯一匹配的自动决定。忘记会移除本地记忆和分享，保留原会话。
                      </p>
                    )}
                    {duration}
                    <div className="flex flex-wrap items-center gap-2 pt-1">
                      {connected.length > 0 && (
                        <Button
                          disabled={props.busy || !agents.length}
                          onClick={() => enable(true)}
                        >
                          自动整理并用于对话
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
              duration={duration}
            />
          )}
          <p className="text-label text-fg-muted">
            以「临时会话：」开头可跳过记忆，Agent 仍保留原对话。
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
  duration,
}: {
  project: AutomationOptions["projects"][number];
  rule?: AutomationRule;
  options: AutomationOptions;
  busy: boolean;
  save: (config: AutomationConfig, reprocessHistory: boolean) => void;
  duration: React.ReactNode;
}) {
  const [reprocess, setReprocess] = useState(false);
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
  const [verifyProject, setVerifyProject] = useState(false);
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
          onCheckedChange={(v) => {
            setHistory(Boolean(v));
            if (!v) {
              setVerifyProject(false);
              setReprocess(false);
            }
            if (v) setUnreviewed(false);
          }}
        />
        分批整理已有会话
      </label>
      {history && rule?.history && (
        <label className="flex items-center gap-2 text-body">
          <Checkbox
            disabled={busy || confirmed}
            checked={reprocess}
            onCheckedChange={(v) => setReprocess(Boolean(v))}
          />
          本次重新分析已整理的会话，可能重复计费
        </label>
      )}
      {history && (
        <p className="text-label text-fg-muted">
          每批最多 10
          轮，发送用户原话、相邻一轮、已有主题名和待验证标记。按主题合并，可能多次计费。跳过临时、审批及子
          Agent 会话。历史原话不会自动带入。
        </p>
      )}
      {history && (
        <div className="space-y-1 pl-6">
          <label className="flex items-center gap-2 text-body">
            <Checkbox
              disabled={busy || confirmed}
              checked={verifyProject}
              onCheckedChange={(v) => setVerifyProject(Boolean(v))}
            />
            用当前项目的代码和文档核验历史记忆
          </label>
          <p className="text-label text-fg-muted">
            只读同分支工作树。每 2
            分钟检查已核验的文件，变化后自动复核相关主题。每次核验都会发送相关源码、测试和文档片段及相对路径，可能含未提交内容并产生费用。
            {inject &&
              "相关提问可自动带入核验通过的项目规则和推演结果，不附文件原文、路径或待确认的对话。"}
          </p>
        </div>
      )}
      {history && inject && (
        <p className="text-label text-fg-muted">
          发送最多 96
          个已确认任务的业务名和操作名，用于中英文搜索。每次授权最多额外调用一次模型，可能产生费用。
        </p>
      )}
      <p className="text-label text-fg-muted">
        每两分钟检查新对话，最多发送最近 8 个会话的 48 条提问、回复和错误摘录。
      </p>
      <label className="flex items-center gap-2 text-body font-medium">
        <Checkbox
          disabled={busy || confirmed}
          checked={inject}
          onCheckedChange={(v) => setInject(Boolean(v))}
        />
        在其他对话中自动使用相关记忆
      </label>
      {inject && (
        <>
          <Choice
            label="使用记忆的模型服务"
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
              disabled={
                busy || confirmed || autoDecisions || resumeTasks || history
              }
              checked={unreviewed}
              onCheckedChange={(v) => setUnreviewed(Boolean(v))}
            />
            允许带入尚未确认的自动记忆
          </label>
          <p className="text-label text-fg-muted">
            仅限此项目通过 Worksha 连接的对话。每次最多发送一个任务的 6
            条用户内容。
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
            <div role="alert" className="w-full space-y-1 text-body">
              <p>
                发送给所选服务 · {history ? "已有和新增" : "新增"}对话摘录
                {history && inject && "、已确认任务的标题词"}
              </p>
              {history && verifyProject && (
                <p>
                  文件核验 ·
                  发送代码、文档片段和相对路径，包含未提交内容。文件变化后自动复核。
                </p>
              )}
              {inject && (
                <p>
                  相关对话 · {unreviewed ? "包含未确认记忆" : "使用已确认记忆"}
                  {history && verifyProject && "和本机按项目文件核对的结论"}
                  {resumeTasks && !unreviewed && "，续做时附上待办"}
                </p>
              )}
              {inject && autoDecisions && !unreviewed && (
                <p>自动保存新对话中的明确决定。</p>
              )}
              {canManage && commands && (
                <p>允许通过对话记住约定、移除唯一匹配的自动决定和旧分享。</p>
              )}
              <p className="text-label text-fg-muted">
                动态路由可能切换或回退到其他供应商并产生费用。服务版本变更后需重新确认。
              </p>
            </div>
            {duration}
            <Button
              disabled={disabled}
              onClick={() =>
                save(
                  {
                    projectId: project.id,
                    organizer,
                    agents,
                    recipients: inject ? [recipient] : [],
                    confirmedOnly: !unreviewed,
                    autoDecisions: inject && autoDecisions && !unreviewed,
                    chatCommands: canManage && commands,
                    futureOnly: !history,
                    backfill: history,
                    ...(history && verifyProject
                      ? {
                          verifyProject: true,
                          maintainProject: true,
                          deriveProject: inject,
                          useProjectFacts: inject,
                        }
                      : {}),
                    resumeTasks: inject && resumeTasks && !unreviewed,
                    reviewHistory:
                      history && inject && autoDecisions && !unreviewed,
                    expandTitles: history && inject,
                  },
                  history && reprocess,
                )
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

function HistoryCoverage({ rule }: { rule: AutomationRule }) {
  const h = rule.history;
  if (!h) return null;
  return (
    <span className="block pt-1">
      发现 {h.total} 个会话 · 已整理 {h.processed}/{h.main} 个主会话 · {h.turns}{" "}
      轮 · {h.batches} 批
      {!!h.reused && (
        <span className="block">本次沿用已整理的 {h.reused} 轮对话</span>
      )}
      {!!h.merged && (
        <span className="block">本次归并到已有知识 {h.merged} 次</span>
      )}
      {!h.interrupted &&
        h.grouping &&
        (rule.active ? " · 等待主题归并完成" : " · 主题归并待恢复")}
      {h.checking &&
        !h.interrupted &&
        (rule.active ? " · 正在核对项目文件" : " · 项目核验待恢复")}
      {!!h.checks && (
        <span className="block">
          已核验 {h.checks} 次，其中 {h.grounded ?? 0} 次有文件引用
          {!!h.rechecks && `，含文件变动后复核 ${h.rechecks} 次`}
        </span>
      )}
      {!!h.unavailable && (
        <span className="block">
          {h.unavailable} 个主题找不到可用的同分支依据
        </span>
      )}
      {!!h.pending &&
        " · 还有 " +
          h.pending +
          (rule.active && !h.interrupted ? " 个待处理" : " 个待恢复")}
      {!!h.skipped &&
        " · " + h.skipped + " 个来源变化或不可用，重新授权后可再检查"}
      <span className="block">
        已排除 {h.delegated} 个子 Agent 会话、{h.approvals} 个审批会话
        {!!h.truncated && " · " + h.truncated + " 轮仅处理部分原文"}
        {!!h.rejected && " · " + h.rejected + " 项未通过引用或分类检查"}
      </span>
    </span>
  );
}
