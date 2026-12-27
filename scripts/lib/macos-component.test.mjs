import assert from "node:assert/strict";
import { execFileSync, spawnSync } from "node:child_process";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import test from "node:test";

test(
  "macOS 安装包无权限警告，载荷和清单均归 root:wheel 所有",
  { skip: process.platform !== "darwin" },
  (t) => {
    const dir = fs.mkdtempSync(
      path.join(
        process.env.LOCAL_AGENT_TEST_SCRATCH ?? os.tmpdir(),
        "worksha-pkg-",
      ),
    );
    t.after(() => fs.rmSync(dir, { recursive: true, force: true }));
    const root = path.join(dir, "root");
    const scripts = path.join(dir, "scripts");
    fs.mkdirSync(root);
    fs.mkdirSync(scripts);
    fs.mkdirSync(path.join(root, "files"));
    const bytes = Buffer.from("070707\0TRAILER!!!\0新版报告");
    const filename = "files/活动 报告.txt";
    fs.writeFileSync(path.join(root, filename), bytes);
    fs.symlinkSync(filename, path.join(root, "latest"));
    const script = "#!/bin/sh\nexit 0\n";
    fs.writeFileSync(path.join(scripts, "preinstall"), script, { mode: 0o755 });

    const module = new URL("./macos-component.mjs", import.meta.url);
    const build = spawnSync(
      process.execPath,
      [
        "--input-type=module",
        "-e",
        `import { buildMacComponent } from ${JSON.stringify(module.href)};
       buildMacComponent(["--root","root","--scripts","scripts","--identifier",
         "app.localagent.test.packaging","--install-location","/Applications"],
         "WorkshaComponent.pkg");`,
      ],
      { cwd: dir, encoding: "utf8" },
    );
    const log = build.stdout + build.stderr;
    assert.equal(build.status, 0, log);
    assert.doesNotMatch(log, /permission denied|operation not permitted/i);

    const run = (tool, ...args) => execFileSync(tool, args, { cwd: dir });
    run("/usr/sbin/pkgutil", "--expand", "WorkshaComponent.pkg", "check");
    const receipts = run("/usr/bin/lsbom", "-p", "fug", "check/Bom")
      .toString()
      .trimEnd()
      .split("\n");
    const entries = run("/usr/bin/tar", "-tvf", "check/Payload")
      .toString()
      .trimEnd()
      .split("\n");
    assert.ok(receipts.length >= 4);
    assert.equal(entries.length, receipts.length);
    for (const line of receipts) assert.match(line, /\t0\t0$/);
    for (const line of entries) assert.match(line, /^\S+\s+\d+\s+0\s+0\s/);
    run("/usr/sbin/pkgutil", "--expand-full", "WorkshaComponent.pkg", "full");
    const files = path.join(dir, "full/Payload");
    assert.deepEqual(fs.readFileSync(path.join(files, filename)), bytes);
    assert.equal(fs.readlinkSync(path.join(files, "latest")), filename);
    const preinstall = path.join(dir, "full/Scripts/preinstall");
    assert.equal(fs.readFileSync(preinstall, "utf8"), script);
    fs.accessSync(preinstall, fs.constants.X_OK);
  },
);
