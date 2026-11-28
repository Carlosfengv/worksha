import type { UiPlugin } from "@/app/plugin-registry";
import type { ComponentType } from "react";

export function createIamPlugin(AccountsPage: ComponentType): UiPlugin {
  return {
    id: "builtin.iam",
    version: 1,
    pages: [
      {
        id: "iam",
        label: "账号管理",
        icon: "shield",
        systemFeature: {
          purpose: "启用本机账号登录并按账号分配模型服务查看权限",
          scenes: ["accounts"],
          operations: [
            "管理账号和内置角色",
            "分配与撤回资源",
            "修改或重置密码",
          ],
          conditions:
            "默认关闭。完成首次设置后，此实例始终要求登录，账号管理插件无法关闭或卸载。",
          supportScenes: [],
        },
        render: () => <AccountsPage />,
      },
    ],
  };
}
