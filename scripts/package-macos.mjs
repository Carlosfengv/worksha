import { execFileSync } from "node:child_process";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { parseArgs } from "node:util";
import { buildMacComponent } from "./lib/macos-component.mjs";

if (process.platform !== "darwin" || process.arch !== "arm64") {
  throw new Error("请在 Apple 芯片 Mac 上构建安装包");
}

const root = fileURLToPath(new URL("../", import.meta.url));
const { values } = parseArgs({
  options: {
    debug: { type: "boolean" },
    app: { type: "string" },
    "keep-app": { type: "boolean" },
  },
});
const profile = values.debug ? "debug" : "release";
const identifier = "app.localagent.desktop";
const previousIdentifier = "app.localagent.test.dd10794";
const name = "Worksha.app";
const run = (command, args) =>
  execFileSync(command, args, { cwd: root, stdio: "inherit" });
const read = (command, args) =>
  execFileSync(command, args, { encoding: "utf8" }).trim();

let buildVersion;
if (!values.app) {
  buildVersion = read(process.execPath, [
    path.join(root, "scripts/bump-version.mjs"),
  ]);
  run("pnpm", [
    "tauri",
    "build",
    ...(values.debug ? ["--debug"] : []),
    "--bundles",
    "app",
    "--no-sign",
    "--ci",
  ]);
}
const app = values.app
  ? path.resolve(values.app)
  : path.join(root, "target", profile, "bundle", "macos", name);
const plist = (key) =>
  read("/usr/libexec/PlistBuddy", [
    "-c",
    `Print ${key}`,
    path.join(app, "Contents/Info.plist"),
  ]);
const version = plist("CFBundleShortVersionString");
if (buildVersion && version !== buildVersion) {
  throw new Error("打包应用版本与本次分配的版本不一致");
}
const resources = path.join(app, "Contents/Resources");
if (
  fs
    .readdirSync(resources, { recursive: true })
    .some((file) =>
      /(^|\/)(?:task-memory\/(?:e5|bge)|[^/]+\.mlpackage|weight\.bin|tokenizer\.json)(?:\/|$)/i.test(
        file,
      ),
    )
) {
  throw new Error("应用中包含模型文件，请重新构建不含模型的 Worksha.app");
}
if (
  plist("CFBundleIdentifier") !== identifier ||
  plist("CFBundleName") !== "Worksha" ||
  !/^\d+\.\d+\.\d+$/.test(version)
) {
  throw new Error("请选择正式 Worksha App，安装包不使用独立的测试应用 ID");
}
for (const binary of ["local-agent-desktop", "local-agent-service"]) {
  if (
    read("/usr/bin/lipo", [
      "-archs",
      path.join(app, "Contents/MacOS", binary),
    ]) !== "arm64"
  ) {
    throw new Error(`安装包中的 ${binary} 必须为 arm64`);
  }
}

const output = path.join(root, "target", profile, "bundle", "pkg");
fs.mkdirSync(output, { recursive: true });
const working = fs.mkdtempSync(path.join(os.tmpdir(), "worksha-pkg-"));
try {
  const payload = path.join(working, "payload");
  fs.mkdirSync(payload);
  const staged = path.join(payload, name);
  run("/usr/bin/ditto", [app, staged]);
  fs.writeFileSync(
    path.join(staged, "Contents/Resources/local-agent-managed-upgrade"),
    "1\n",
  );
  run("/bin/chmod", ["-R", "a+rX", path.join(staged, "Contents/Resources")]);
  run(process.execPath, [
    path.join(root, "scripts/sign-desktop.mjs"),
    "--app",
    staged,
    ...(process.env.APPLE_SIGNING_IDENTITY
      ? ["--identity", process.env.APPLE_SIGNING_IDENTITY]
      : []),
  ]);

  const components = path.join(working, "components.plist");
  fs.writeFileSync(
    components,
    `<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><array><dict>
<key>RootRelativeBundlePath</key><string>${name}</string>
<key>BundleIsRelocatable</key><false/>
<key>BundleIsVersionChecked</key><true/>
<key>BundleHasStrictIdentifier</key><true/>
<key>BundleOverwriteAction</key><string>upgrade</string>
</dict></array></plist>
`,
  );
  const scripts = path.join(working, "scripts");
  fs.mkdirSync(scripts);
  fs.writeFileSync(
    path.join(scripts, "preinstall"),
    `#!/bin/sh
set -eu
if /bin/ps -axww -o stat=,comm= | /usr/bin/awk '
  $1 !~ /^Z/ && /\\/(Worksha|Local Agent|Local Agent Test dd10794)\\.app\\/Contents\\/MacOS\\/local-agent-(desktop|service)$/ { found = 1 }
  END { exit !found }
'; then
  echo '请正常退出 Worksha、旧版 Local Agent 及其后台服务后继续安装。' >&2
  exit 1
fi
`,
    { mode: 0o755 },
  );
  fs.writeFileSync(
    path.join(scripts, "postinstall"),
    `#!/bin/sh
set -eu
volume=\${3:?Missing target volume}
case "$volume" in /*) ;; *) exit 1 ;; esac
applications="\${volume%/}/Applications"
current="$applications/${name}"
bundle_is() {
  [ -d "$1" ] && [ ! -L "$1" ] && [ ! -L "$1/Contents" ] &&
    [ -f "$1/Contents/Info.plist" ] && [ ! -L "$1/Contents/Info.plist" ] &&
    [ "$(/usr/libexec/PlistBuddy -c 'Print CFBundleIdentifier' "$1/Contents/Info.plist" 2>/dev/null)" = "$2" ]
}
archive_previous() {
  legacy="$applications/$1"
  bundle_is "$legacy" "$2" || return 0
  [ "$(/usr/libexec/PlistBuddy -c 'Print CFBundleExecutable' "$legacy/Contents/Info.plist" 2>/dev/null)" = 'local-agent-desktop' ] || return 0
  [ -x "$legacy/Contents/MacOS/local-agent-service" ] || return 0
  umask 077
  rollback=$(/usr/bin/mktemp -d "$applications/.local-agent-rollback.XXXXXXXX")
  archive="$rollback/$1.zip"
  original=$(/usr/bin/stat -f '%d:%i' "$legacy")
  if ! /usr/bin/ditto -c -k --sequesterRsrc --keepParent "$legacy" "$archive" ||
    ! /usr/bin/unzip -tq "$archive" >/dev/null; then
    /bin/rm -f -- "$archive"
    /bin/rmdir "$rollback"
    echo '未能保存旧应用的恢复归档。旧版仍在原位置。' >&2
    exit 1
  fi
  /bin/chmod 600 "$archive"
  if ! bundle_is "$legacy" "$2" ||
    [ "$(/usr/bin/stat -f '%d:%i' "$legacy")" != "$original" ]; then
    echo '旧应用已变化，未清理。' >&2
    exit 1
  fi
  retired="$rollback/retired"
  /bin/mv -- "$legacy" "$retired"
  if ! bundle_is "$retired" "$2" ||
    [ "$(/usr/bin/stat -f '%d:%i' "$retired")" != "$original" ]; then
    echo "应用身份已变化，恢复文件保存在 $rollback。" >&2
    exit 1
  fi
  /bin/rm -rf -- "$retired"
  echo "旧应用恢复归档 $archive"
}
if [ ! -L "$applications" ] && bundle_is "$current" '${identifier}' &&
  [ "$(/usr/libexec/PlistBuddy -c 'Print CFBundleShortVersionString' "$current/Contents/Info.plist" 2>/dev/null)" = '${version}' ] &&
  [ -f "$current/Contents/Resources/local-agent-managed-upgrade" ]; then
  archive_previous 'Local Agent.app' '${identifier}'
  archive_previous 'Local Agent Test dd10794.app' '${previousIdentifier}'
fi
`,
    { mode: 0o755 },
  );
  const component = path.join(working, "WorkshaComponent.pkg");
  buildMacComponent(
    [
      "--root",
      payload,
      "--install-location",
      "/Applications",
      "--identifier",
      identifier,
      "--version",
      version,
      "--component-plist",
      components,
      "--scripts",
      scripts,
    ],
    component,
  );

  const resources = path.join(working, "resources");
  fs.mkdirSync(resources);
  fs.writeFileSync(
    path.join(resources, "Welcome.txt"),
    "安装或更新「应用程序」中的 Worksha。安装成功后，旧版 Local Agent 和旧测试版会在身份核验和备份后移出应用程序目录。首次打开时，Worksha 会接续已管理的 OpenCode 网关连接。已有会话保留原供应商和模型标识。\n",
  );
  const distribution = path.join(working, "Distribution.xml");
  fs.writeFileSync(
    distribution,
    `<?xml version="1.0" encoding="utf-8"?>
<installer-gui-script minSpecVersion="2">
  <title>Worksha</title>
  <welcome file="Welcome.txt" mime-type="text/plain"/>
  <options customize="never" hostArchitectures="arm64"/>
  <domains enable_localSystem="true" enable_currentUserHome="false" enable_anywhere="false"/>
  <choices-outline><line choice="worksha"/></choices-outline>
  <choice id="worksha" visible="false"><pkg-ref id="${identifier}"/></choice>
  <pkg-ref id="${identifier}" version="${version}">WorkshaComponent.pkg</pkg-ref>
  <pkg-ref id="${identifier}"><must-close><app id="${identifier}"/><app id="${previousIdentifier}"/></must-close></pkg-ref>
</installer-gui-script>
`,
  );
  const filename = `Worksha-${version}-arm64.pkg`;
  const product = path.join(working, filename);
  run("/usr/bin/productbuild", [
    "--distribution",
    distribution,
    "--resources",
    resources,
    "--package-path",
    working,
    ...(process.env.APPLE_INSTALLER_IDENTITY
      ? ["--sign", process.env.APPLE_INSTALLER_IDENTITY]
      : []),
    product,
  ]);
  const destination = path.join(output, filename);
  try {
    fs.renameSync(product, destination);
  } catch (error) {
    if (error && typeof error === "object" && error.code === "EXDEV") {
      fs.copyFileSync(product, destination);
      fs.unlinkSync(product);
    } else {
      throw error;
    }
  }
  console.log(destination);
} finally {
  fs.rmSync(working, { recursive: true, force: true });
  if (!values.app && !values["keep-app"] && fs.existsSync(app)) {
    try {
      run("python3", [
        path.join(root, "scripts/cleanup-test-apps.py"),
        "--apply",
        "--min-age-minutes",
        "0",
        "--app",
        app,
      ]);
    } catch (cleanupError) {
      console.warn(
        `警告：未能自动回收构建产物 App（${app}），请手动运行 pnpm clean:test-apps --apply --min-age-minutes 0 --app ${app}:`,
        cleanupError instanceof Error ? cleanupError.message : cleanupError,
      );
    }
  }
}
