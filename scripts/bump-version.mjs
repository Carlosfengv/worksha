import fs from "node:fs";

const root = new URL("../", import.meta.url);
const read = (file) => fs.readFileSync(new URL(file, root), "utf8");
const pkg = read("package.json");
const tauri = read("src-tauri/tauri.conf.json");

const current = /^(\d+\.\d+)\.(\d+)$/.exec(JSON.parse(tauri).version);
if (!current) throw new Error("无法读取当前桌面应用版本");
const [, currentPrefix, currentPatch] = current;
const prefix = (
  process.env.LOCAL_AGENT_VERSION_PREFIX ??
  process.argv[2] ??
  currentPrefix
).trim();
if (!/^(0|[1-9]\d*)\.(0|[1-9]\d*)$/.test(prefix)) {
  throw new Error("版本前缀须为主版本.次版本，例如 0.1");
}

const now = new Date();
const twoDigits = (number) => String(number).padStart(2, "0");
const stamp = Number(
  [
    now.getFullYear() % 100,
    now.getMonth() + 1,
    now.getDate(),
    now.getHours(),
    now.getMinutes(),
  ]
    .map(twoDigits)
    .join(""),
);
const patch =
  prefix === currentPrefix ? Math.max(stamp, Number(currentPatch) + 1) : stamp;
if (!Number.isSafeInteger(patch)) throw new Error("当前版本超出支持的范围");
const version = `${prefix}.${patch}`;

function replaceVersion(source, pattern, label) {
  if (!pattern.test(source)) throw new Error(`未找到 ${label} 的版本字段`);
  return source.replace(
    pattern,
    (_, before, after) => before + version + after,
  );
}

function versionedJson(source, file) {
  const updated = replaceVersion(
    source,
    /(^[ \t]*"version"\s*:\s*")[^"\n]+(")/m,
    file,
  );
  if (JSON.parse(updated).version !== version) {
    throw new Error(`无法更新 ${file} 的顶层版本字段`);
  }
  return updated;
}

const workspace = replaceVersion(
  read("Cargo.toml"),
  /(^\[workspace\.package\][^\[]*?\nversion\s*=\s*")[^"]+(")/m,
  "Cargo 工作区",
);
let lock = read("Cargo.lock");
for (const name of [
  "local-agent-core",
  "local-agent-desktop",
  "local-agent-service",
]) {
  lock = replaceVersion(
    lock,
    new RegExp(
      `(\\[\\[package\\]\\]\\nname = "${name}"\\nversion = ")[^"]+(")`,
    ),
    name,
  );
}

for (const [file, contents] of [
  ["package.json", versionedJson(pkg, "package.json")],
  [
    "src-tauri/tauri.conf.json",
    versionedJson(tauri, "src-tauri/tauri.conf.json"),
  ],
  ["Cargo.toml", workspace],
  ["Cargo.lock", lock],
]) {
  fs.writeFileSync(new URL(file, root), contents);
}
console.log(version);
