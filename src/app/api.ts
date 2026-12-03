import type { Snapshot } from "@/app/types";
import { command, desktopAppVersion } from "@/shared/lib/desktop-command";
export const appApi = {
  version: desktopAppVersion,
  async snapshot(): Promise<Snapshot> {
    return command("get_snapshot");
  },
};
