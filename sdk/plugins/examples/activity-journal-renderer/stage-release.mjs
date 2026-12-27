import { copyFileSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";

const destination = process.argv[2];
if (!destination || process.argv.length !== 3) {
  throw new Error("用法：node stage-release.mjs <新的打包目录>");
}

const source = join(import.meta.dirname, "package");
const lines = readFileSync(join(source, "plugin.yaml"), "utf8").split("\n");
for (const [example, release] of [
  ["  id: dev.local.activity-journal", "  id: dev.carlos.activity-journal"],
  ["  publisher: dev.local", "  publisher: dev.carlos"],
  ["    defaultCadence: manual", '    defaultCadence: "1h"'],
  ["    defaultSchedules: []", '    defaultSchedules: ["1h", "daily", "weekly", "monthly"]'],
]) {
  const index = lines.indexOf(example);
  if (index < 0 || index !== lines.lastIndexOf(example)) {
    throw new Error(`请核对示例清单中的字段 ${example.trim()}`);
  }
  lines[index] = release;
}

// Keep the example unchanged and never include other files from the source.
mkdirSync(destination);
copyFileSync(join(source, "plugin.wasm"), join(destination, "plugin.wasm"));
writeFileSync(join(destination, "plugin.yaml"), lines.join("\n"));
