import type { PluginInfo } from "../../../contracts/plugins/builtin/types";
import { systemPluginPresentation, type PluginScenario } from "./scenarios";
export type SystemFeature = {
  id: string;
  name: string;
  href: string;
  version?: string;
  purpose: string;
  scenes: PluginScenario[];
  operations: string[];
  conditions: string;
  supportScenes: PluginScenario[];
};
export type SystemFeatureDetails = Omit<
  SystemFeature,
  "id" | "name" | "href" | "version"
>;
export const businessDisableEffects: Record<string, string> = {
  "builtin.providers":
    "模型 API 连接、账户用量刷新与本机模型网关不可用；依赖它的模型服务和 Agent 连接同时停用。",
  "builtin.model-services":
    "服务创建、发布与已绑定服务的模型目录和调用不可用；已有 Agent 配置保留，其服务入口会报不可用。",
  "builtin.agents":
    "Agent 连接管理及经过本机 Agent 入口的模型调用不可用；外部 Agent 自身继续运行。",
  "builtin.sessions":
    "会话读取与后台扫描停止，原生来源读取授权撤销。依赖它的 MCP、总览、项目记忆和项目同时停用。",
  "builtin.workbench":
    "停止接收新消息，撤销本次会话授权。已送达的消息与原生历史保留。",
  "builtin.task-memory":
    "任务整理、模型下载与只读交接停止，已导出的连接失效。保存的记忆和已下载的模型文件保留在本机。",
  "builtin.requests":
    "请求筛选、详情与导出不可用，总览同时停用；停用查看功能不会删除网关审计历史。",
  "builtin.overview":
    "活动与统计汇总不可用，实时活动采集停止；会话历史仍保留。",
  "builtin.mcp":
    "MCP 配置与调用观测不可用；外部 MCP 服务和工具进程不会被本应用终止。",
};
const definitions: Record<
  string,
  Omit<SystemFeature, "id" | "name" | "href" | "version">
> = {
  "model-services": {
    purpose: "把不同 Provider 的模型组织为可供 Agent 使用的服务",
    scenes: ["connections"],
    operations: ["创建模型服务", "编辑服务成员与路由策略", "删除服务"],
    conditions: "需要先配置 Provider 和可用模型；发布与切换以实际结果为准。",
    supportScenes: [],
  },
  agents: {
    purpose: "管理 Agent 的模型连接和已有会话观测",
    scenes: ["connections", "activity"],
    operations: ["切换模型连接", "读取本机会话", "连接与观测"],
    conditions:
      "发现客户端不等于连接或授权成功；原生会话读取和模型连接分别配置。",
    supportScenes: ["activity"],
  },
  providers: {
    purpose: "管理模型 API 连接，以及原生账户和额度信息",
    scenes: ["connections", "accounts"],
    operations: ["添加供应商", "配置凭据与模型", "查看账户与额度"],
    conditions:
      "API 连接需要实际配置与验证；官方订阅与 API 额度不混为一项。具体数据以来源支持和授权范围为准。",
    supportScenes: ["accounts"],
  },
  mcp: {
    purpose: "查看 MCP 配置来源、工具调用记录和用量",
    scenes: ["activity"],
    operations: [
      "配置来源与历史关联",
      "筛选 MCP 调用",
      "查看调用详情",
      "MCP 调用比较",
    ],
    conditions:
      "当前页面用于配置与调用观测，不提供服务启动或工具执行。配置声明和实际调用记录分别展示，缺失状态保持未知。",
    supportScenes: [],
  },
  sessions: {
    purpose: "查看已授权来源的会话、调用时间线、上下文与原生用量",
    scenes: ["activity"],
    operations: [
      "搜索会话",
      "重新检查来源",
      "对话",
      "调用时间线",
      "上下文",
      "费用",
      "磁盘与项目",
    ],
    conditions:
      "需要读取对应原生来源或授权上传插件的数据；未提供的时序、费用与客户端归属保持未知。",
    supportScenes: ["activity"],
  },
  requests: {
    purpose: "筛选和查看已记录的模型请求及调用指标",
    scenes: ["activity"],
    operations: ["筛选请求", "打开请求详情", "导出记录"],
    conditions:
      "可见范围取决于实际采集和内容设置；未经观测入口的调用可能缺少指标，不代表完整调用量。",
    supportScenes: ["activity"],
  },
  overview: {
    purpose: "汇总已观测的 Agent 活动与模型调用趋势",
    scenes: ["activity"],
    operations: ["管理 Agents", "查看会话", "筛选统计来源与时间范围"],
    conditions:
      "活动、Token 速度、费用等以实际来源和采样能力为准；没有观测数据不能认作已验证空闲。",
    supportScenes: ["activity"],
  },
};
export function systemFeatureCatalog(
  pages: {
    id: string;
    page: string;
    name: string;
    details?: SystemFeatureDetails;
  }[],
  version?: string,
): SystemFeature[] {
  const catalog = pages.flatMap((page) => {
    const details = page.details ?? definitions[page.page];
    return details
      ? [
          {
            ...details,
            id: page.id,
            name: page.name,
            href: `#/${page.page}`,
            version,
          },
        ]
      : [];
  });
  if (pages.some((page) => page.id === "builtin.sessions")) {
    catalog.push({
      id: "builtin.workbench",
      name: "Agent 对话",
      href: "#/sessions",
      version,
      purpose: "在会话中使用 OpenCode 和 Claude Code 进行文本对话",
      scenes: ["tasks", "activity"],
      operations: ["新建对话", "继续原会话", "停止本轮"],
      conditions:
        "默认关闭。需授权读取对应原生会话，并在发送前单独确认项目与模型。仅支持受限文本模式。",
      supportScenes: [],
    });
  }
  return catalog;
}

export function systemAgentPlugins(
  plugins: readonly PluginInfo[],
): SystemFeature[] {
  return plugins.flatMap((plugin) => {
    const client = plugin.capabilities.find(
      ({ address }) =>
        address.name === "agent.client-profile" && address.version === 1,
    );
    const presentation = systemPluginPresentation(plugin);
    if (client)
      return [
        {
          id: plugin.id,
          name: presentation.title,
          purpose: presentation.purpose,
          scenes: presentation.scenes,
          href: `#/agents/${encodeURIComponent(client.address.instance)}?tab=connection`,
          version: plugin.version,
          operations: ["接入模型服务", "识别网关请求", "按客户端设置路由条件"],
          conditions:
            "两个客户端共用本机默认模型配置。停用后，该客户端的请求按 OpenCode 来源处理。",
          supportScenes: [],
        },
      ];
    const source = plugin.capabilities.find(
      ({ address }) =>
        address.name === "session.source" && address.version === 1,
    );
    if (!source) return [];
    return [
      {
        id: plugin.id,
        name: presentation.title,
        purpose: presentation.purpose,
        scenes: presentation.scenes,
        href:
          source.address.instance === "opencode"
            ? "#/sessions?agent=opencode"
            : `#/agents/${encodeURIComponent(source.address.instance)}?tab=connection`,
        version: plugin.version,
        operations: ["读取本机会话", "查看连接与观测"],
        conditions:
          "启用后需单独授权读取。停用会停止本应用读取，Agent 客户端继续运行。",
        supportScenes: [],
      },
    ];
  });
}
