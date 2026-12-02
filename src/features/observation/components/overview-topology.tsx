import type { Snapshot } from "@/app/types";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import {
  InfoItem,
  InfoItemContent,
  InfoItemDescription,
  InfoItemLeading,
  InfoItemTitle,
  InfoItemTrailing,
} from "@/components/ui/info-item";
import { useIcon } from "@/lib/icon-context";
import type { ModelServiceCatalog } from "@/features/model-services/types";
import { EntityMark } from "@/shared/ui/entity-mark";
import { useEffect, useMemo, useRef, useState } from "react";
import {
  buildOverviewTopology,
  type TopologyAgentNode,
  type TopologyLink,
} from "../topology-model";
import type { GatewayActivity, OverviewLinkScope } from "../types";
import type { useCurrentActivities } from "./current-activities";

type ActivityRow = ReturnType<typeof useCurrentActivities>["rows"][number];
type Edge = TopologyLink & { path: string };
type FocusTarget =
  | { kind: "agent"; id: string }
  | { kind: "service"; key: string }
  | { kind: "supply"; key: string };

export function OverviewTopology({
  data,
  catalog,
  catalogNotice,
  rows,
  scope,
  agentFilter,
  now,
  gatewayActivities,
  overviewExpired,
  externalHoveredAgent,
  selectedAgentId,
  onSelectAgent,
  onManageAgents,
  onOpenServices,
  onOpenProviders,
}: {
  data: Snapshot;
  catalog: ModelServiceCatalog | null;
  catalogNotice?: string;
  rows: readonly ActivityRow[];
  scope: OverviewLinkScope;
  agentFilter: string;
  now: number;
  gatewayActivities?: readonly GatewayActivity[];
  overviewExpired: boolean;
  externalHoveredAgent?: string | null;
  selectedAgentId?: string | null;
  onSelectAgent: (agentId: string) => void;
  onManageAgents: () => void;
  onOpenServices: () => void;
  onOpenProviders: () => void;
}) {
  const Arrow = useIcon("arrow-right");
  const [hoverTarget, setHoverTarget] = useState<FocusTarget | null>(null);
  const [edges, setEdges] = useState<Edge[]>([]);
  const canvas = useRef<HTMLDivElement>(null);
  const model = useMemo(
    () =>
      buildOverviewTopology({
        data,
        catalog,
        rows,
        agentFilter,
        now,
        gatewayActivities,
        scope,
        overviewExpired,
      }),
    [
      data,
      catalog,
      rows,
      agentFilter,
      now,
      gatewayActivities,
      scope,
      overviewExpired,
    ],
  );
  const showGateway = model.gatewayAgents.length > 0;
  const showDirect = model.directAgents.length > 0;
  const showUnresolved = model.unresolvedAgents.length > 0;
  const visibleAgents = useMemo(
    () => [
      ...model.gatewayAgents,
      ...model.directAgents,
      ...model.unresolvedAgents,
    ],
    [model.directAgents, model.gatewayAgents, model.unresolvedAgents],
  );

  const activeFocus = useMemo(() => {
    const target: FocusTarget | null = hoverTarget
      ? hoverTarget
      : externalHoveredAgent
        ? { kind: "agent", id: externalHoveredAgent }
        : selectedAgentId
          ? { kind: "agent", id: selectedAgentId }
          : null;
    if (!target) return null;

    const nodes = new Set<string>();
    if (target.kind === "agent") {
      const agents = new Set(
        visibleAgents
          .filter(({ id }) => id === target.id)
          .map(({ key }) => key),
      );
      for (const key of agents) nodes.add(key);
      for (const link of model.links) {
        if (agents.has(link.from)) nodes.add(link.to);
      }
      for (const link of model.links) {
        if (link.from.startsWith("service:") && nodes.has(link.from)) {
          nodes.add(link.to);
        }
      }
    } else if (target.kind === "service") {
      if (!model.services.some(({ key }) => key === target.key)) return null;
      nodes.add(target.key);
      for (const link of model.links) {
        if (link.from === target.key) nodes.add(link.to);
        if (link.to === target.key) nodes.add(link.from);
      }
    } else {
      if (
        !model.gatewaySupplies.some(({ key }) => key === target.key) &&
        !model.directSupplies.some(({ key }) => key === target.key)
      ) {
        return null;
      }
      nodes.add(target.key);
      for (const link of model.links) {
        if (link.to === target.key) nodes.add(link.from);
      }
      for (const link of model.links) {
        if (link.to.startsWith("service:") && nodes.has(link.to)) {
          nodes.add(link.from);
        }
      }
    }
    return nodes.size ? nodes : null;
  }, [
    externalHoveredAgent,
    hoverTarget,
    model,
    selectedAgentId,
    visibleAgents,
  ]);

  useEffect(() => {
    const element = canvas.current;
    if (!element) return;
    const nodes = new Map(
      Array.from(
        element.querySelectorAll<HTMLElement>("[data-topology-node]"),
        (node) => [node.dataset.topologyNode, node],
      ),
    );
    const measure = () => {
      const origin = element.getBoundingClientRect();
      const bounds = new Map(
        Array.from(nodes, ([key, node]) => [key, node.getBoundingClientRect()]),
      );
      const next = model.links.flatMap((link) => {
        const from = bounds.get(link.from);
        const to = bounds.get(link.to);
        if (!from?.width || !to?.width || to.left <= from.right) return [];
        const x1 = from.right - origin.left;
        const y1 = from.top + from.height / 2 - origin.top;
        const x2 = to.left - origin.left;
        const y2 = to.top + to.height / 2 - origin.top;
        const bend = Math.max(32, (x2 - x1) * 0.46);
        return [
          {
            ...link,
            path: `M ${x1} ${y1} C ${x1 + bend} ${y1}, ${x2 - bend} ${y2}, ${x2} ${y2}`,
          },
        ];
      });
      setEdges(next);
    };
    let frame = requestAnimationFrame(measure);
    const observer = new ResizeObserver(() => {
      cancelAnimationFrame(frame);
      frame = requestAnimationFrame(measure);
    });
    observer.observe(element);
    for (const node of nodes.values()) observer.observe(node);
    return () => {
      observer.disconnect();
      cancelAnimationFrame(frame);
    };
  }, [model]);

  if (!showGateway && !showDirect && !showUnresolved && !catalogNotice)
    return null;

  const agentCard = (agent: TopologyAgentNode) => {
    const dimmed = activeFocus ? !activeFocus.has(agent.key) : false;
    const selected = selectedAgentId === agent.id;
    return (
      <InfoItem
        key={agent.key}
        data-topology-node={agent.key}
        onMouseEnter={() => setHoverTarget({ kind: "agent", id: agent.id })}
        onMouseLeave={() => setHoverTarget(null)}
        render={
          agent.selectable ? (
            <button
              type="button"
              aria-pressed={selected}
              onClick={() => onSelectAgent(agent.id)}
              onFocus={() => setHoverTarget({ kind: "agent", id: agent.id })}
              onBlur={() => setHoverTarget(null)}
            />
          ) : undefined
        }
        className={`rounded-lg border px-2.5 py-1.5 shadow-xs transition-opacity ${
          selected
            ? "border-brand bg-surface-raised"
            : "border-border bg-surface-floating"
        } ${dimmed ? "opacity-30" : ""}`}
      >
        <InfoItemLeading className="size-7">
          <EntityMark kind="agent" name={agent.name} size={15} />
        </InfoItemLeading>
        <InfoItemContent>
          <InfoItemTitle className="truncate" title={agent.name}>
            {agent.name}
          </InfoItemTitle>
          <InfoItemDescription className="truncate" title={agent.detail}>
            {agent.detail}
          </InfoItemDescription>
        </InfoItemContent>
        {(agent.active || agent.configured) && (
          <InfoItemTrailing>
            <Badge
              variant="dot"
              status={agent.active ? "success" : "neutral"}
              size="sm"
            >
              {agent.active ? "进行中" : "已配置"}
            </Badge>
          </InfoItemTrailing>
        )}
      </InfoItem>
    );
  };

  return (
    <section
      aria-labelledby="overview-topology-title"
      className="overflow-hidden rounded-xl border border-border bg-surface-base"
    >
      <div className="flex flex-wrap items-center justify-between gap-2 border-b border-border-subtle px-3 py-2">
        <div className="flex flex-wrap items-baseline gap-x-2">
          <h2 id="overview-topology-title" className="text-body font-medium">
            实时分发拓扑
          </h2>
          <span className="text-label text-fg-muted">
            {model.gatewayAgents.some(({ configured }) => configured)
              ? "进行中、近 3 小时与已配置链路"
              : "进行中与近 3 小时"}
          </span>
        </div>
        <div className="flex flex-wrap items-center gap-1">
          <Button
            variant="ghost"
            size="xs"
            trailingIcon={Arrow}
            onClick={onManageAgents}
          >
            管理客户端
          </Button>
          <Button
            variant="ghost"
            size="xs"
            trailingIcon={Arrow}
            onClick={onOpenServices}
          >
            模型服务
          </Button>
          <Button
            variant="ghost"
            size="xs"
            trailingIcon={Arrow}
            onClick={onOpenProviders}
          >
            可用模型
          </Button>
        </div>
      </div>
      <div
        ref={canvas}
        className="overview-topology-canvas relative space-y-3 p-3.5"
      >
        {catalogNotice && (
          <p role="status" className="text-label text-fg-muted">
            {catalogNotice}
          </p>
        )}
        <svg
          aria-hidden="true"
          className="pointer-events-none absolute inset-0 hidden size-full @3xl:block"
        >
          {edges.map((edge) => {
            const matches =
              !activeFocus ||
              (activeFocus.has(edge.from) && activeFocus.has(edge.to));
            return (
              <path
                key={JSON.stringify([edge.from, edge.to])}
                d={edge.path}
                fill="none"
                stroke={
                  edge.active
                    ? "var(--brand)"
                    : edge.direct
                      ? "var(--chart-2)"
                      : "var(--fg-subtle)"
                }
                strokeWidth={
                  matches && activeFocus ? 1.85 : edge.active ? 1.65 : 1.25
                }
                strokeOpacity={!matches ? 0.1 : edge.active ? 0.9 : 0.45}
                strokeDasharray={
                  edge.direct || edge.configured ? "4 4" : undefined
                }
              />
            );
          })}
        </svg>
        {showGateway && (
          <div className="relative grid gap-3 @3xl:grid-cols-3 @3xl:gap-x-10">
            <div className="min-w-0 space-y-2">
              <h3 className="text-label font-medium text-fg-muted">
                本机 Agents
              </h3>
              {model.gatewayAgents.map(agentCard)}
            </div>
            <div className="min-w-0 space-y-2">
              <h3 className="text-label font-medium text-fg-muted">
                模型服务 (选路与容灾)
              </h3>
              {model.services.map((service) => (
                <TopologyTarget
                  key={service.key}
                  nodeKey={service.key}
                  kind="model"
                  name={service.name}
                  detail={service.detail}
                  dimmed={activeFocus ? !activeFocus.has(service.key) : false}
                  onHover={(hovered) =>
                    setHoverTarget(
                      hovered ? { kind: "service", key: service.key } : null,
                    )
                  }
                  href={
                    service.id
                      ? `#/model-services/${encodeURIComponent(service.id)}`
                      : "#/model-services"
                  }
                />
              ))}
            </div>
            <div className="min-w-0 space-y-2">
              <h3 className="text-label font-medium text-fg-muted">
                命中上游与官方订阅
              </h3>
              {model.gatewaySupplies.length ? (
                model.gatewaySupplies.map(({ key, backups, ...supply }) => (
                  <div key={key}>
                    <TopologyTarget
                      nodeKey={key}
                      kind="vendor"
                      dimmed={activeFocus ? !activeFocus.has(key) : false}
                      onHover={(hovered) =>
                        setHoverTarget(hovered ? { kind: "supply", key } : null)
                      }
                      {...supply}
                    />
                    {!!backups?.length && (
                      <details className="rounded-b-lg border-x border-b border-border-subtle px-2.5 py-1.5 text-label">
                        <summary className="cursor-pointer text-fg-muted">
                          {backups.length} 个备选
                        </summary>
                        <ul className="mt-1.5 space-y-1.5">
                          {backups.map(({ id, name, detail }) => (
                            <li key={id} className="wrap-anywhere">
                              <span className="font-medium text-fg-default">
                                {name}
                              </span>{" "}
                              <span className="text-fg-muted">{detail}</span>
                            </li>
                          ))}
                        </ul>
                      </details>
                    )}
                  </div>
                ))
              ) : (
                <p className="py-2 text-label text-fg-subtle">上游待确认</p>
              )}
            </div>
          </div>
        )}
        {showDirect && (
          <div
            className={`relative grid gap-3 @3xl:grid-cols-3 @3xl:gap-x-10 ${
              showGateway ? "border-t border-dashed border-border pt-3" : ""
            }`}
          >
            <div className="min-w-0 space-y-2">
              <h3 className="text-label font-medium text-fg-muted">
                本机 Agents
              </h3>
              {model.directAgents.map(agentCard)}
            </div>
            <div className="min-w-0 space-y-2 @3xl:col-start-3">
              <h3 className="text-label font-medium text-fg-muted">
                命中上游与官方订阅
              </h3>
              {model.directSupplies.map(({ key, ...supply }) => (
                <TopologyTarget
                  key={key}
                  nodeKey={key}
                  kind="vendor"
                  dimmed={activeFocus ? !activeFocus.has(key) : false}
                  onHover={(hovered) =>
                    setHoverTarget(hovered ? { kind: "supply", key } : null)
                  }
                  {...supply}
                />
              ))}
            </div>
          </div>
        )}
        {showUnresolved && (
          <div className="relative space-y-2">
            <h3 className="text-label font-medium text-fg-muted">
              连接方式待确认
            </h3>
            <div className="grid gap-2 @lg:grid-cols-2 @3xl:grid-cols-3">
              {model.unresolvedAgents.map(agentCard)}
            </div>
          </div>
        )}
      </div>
    </section>
  );
}

function TopologyTarget({
  nodeKey,
  kind,
  name,
  detail,
  href,
  dimmed = false,
  onHover,
}: {
  nodeKey: string;
  kind: "model" | "vendor";
  name: string;
  detail: string;
  href: string;
  dimmed?: boolean;
  onHover?: (hovered: boolean) => void;
}) {
  return (
    <InfoItem
      data-topology-node={nodeKey}
      render={
        <a
          href={href}
          data-workspace-resource
          data-workspace-title={name}
          onMouseEnter={() => onHover?.(true)}
          onMouseLeave={() => onHover?.(false)}
          onFocus={() => onHover?.(true)}
          onBlur={() => onHover?.(false)}
        />
      }
      className={`rounded-lg border border-border bg-surface-floating px-2.5 py-1.5 shadow-xs transition-opacity ${
        dimmed ? "opacity-30" : ""
      }`}
    >
      <InfoItemLeading className="size-7">
        <EntityMark kind={kind} name={name} size={15} />
      </InfoItemLeading>
      <InfoItemContent>
        <InfoItemTitle className="truncate" title={name}>
          {name}
        </InfoItemTitle>
        <InfoItemDescription className="truncate" title={detail}>
          {detail}
        </InfoItemDescription>
      </InfoItemContent>
    </InfoItem>
  );
}
