// Opt-in registry smoke test. Only run from test-agent-adapters.mjs, which
// supplies an isolated HOME, private data root and managed scratch directory.
import assert from "node:assert/strict";
import path from "node:path";
import fs from "node:fs";
import { setTimeout as wait } from "node:timers/promises";

function harness({ api, inventory, root }) {
  assert(
    root.startsWith(
      fs.realpathSync(process.env.LOCAL_AGENT_TEST_SCRATCH) + path.sep,
    ),
  );
  const request = (agentId, params, ok = true) =>
    api("/api/agents/versions", { agentId, ...params }, ok);
  const plans = async (agentId, version) =>
    request(agentId, {
      action: "preview",
      expectedId: (await inventory(agentId)).preferredId,
      version,
      rollback: version === null,
    });
  const apply = async (agentId, plan, cancel = false) => {
    const { id } = plan;
    if (plan.path) assert(plan.path.startsWith(root + path.sep));
    let outcome = await request(agentId, { action: "apply", id });
    if (cancel) await request(agentId, { action: "cancel", id });
    const end = Date.now() + 420000;
    let last = "";
    while (["running", "cancelling"].includes(outcome.status)) {
      assert.ok(Date.now() < end, "maintenance timeout");
      if (last !== outcome.message) {
        console.log(agentId, plan.action, plan.to, outcome.message);
        last = outcome.message;
      }
      await wait(600);
      outcome = await request(agentId, { action: "status", id });
    }
    console.log(agentId, outcome.status, outcome.message);
    assert.equal(
      outcome.status,
      cancel ? "cancelled" : "succeeded",
      outcome.message,
    );
    return await inventory(agentId);
  };
  const current = (g) =>
    g.installations.find((row) => row.id === g.preferredId);
  return { request, plans, apply, current };
}

export async function testVendors(context) {
  const { inventory, start, stop } = context;
  const { request, plans, apply, current } = harness(context);
  for (const id of ["antigravity", "dsh"]) {
    await request(id, { action: "check" });
    const group = await inventory(id);
    const feed = group.releases.find((r) => r.managed);
    if (!feed && id === "dsh" && process.arch !== "arm64") continue;
    console.log(id, feed);
    assert.ok(feed.latest && !feed.stale && feed.latestOnly);
    assert.equal(group.taskCli, false);
    assert.equal(group.preferredId, null);
    const plan = await plans(id, feed.latest);
    assert.match(plan.integrity, id === "dsh" ? /^sha256-/ : /^sha512-/);
    const installed = await apply(id, plan);
    const row = current(installed);
    assert.equal(row.version, feed.latest);
    assert.equal(row.kind, id === "dsh" ? "managedDesktop" : "managed");
    assert.equal(row.path, plan.path);
    assert.equal(row.update.status, "current");
    assert.equal(fs.statSync(row.path).isDirectory(), id === "dsh");
    await stop();
    await start();
    assert.equal(current(await inventory(id)).id, row.id);
    const resolve = async (params = {}) =>
      (await request(id, { action: "managedPath", ...params })).path;
    assert.equal(await resolve(), row.path);
    await request(id, { action: "managedPath", id: "../other" }, false);
    const reset = await apply(id, await plans(id, null));
    assert.equal(reset.preferredId, null);
    assert.equal(await resolve(), null);
    assert.equal(await resolve({ id: row.id }), row.path);
    const back = await plans(id, row.version);
    assert.equal(back.size, null);
    const switched = await apply(id, back);
    assert.equal(current(switched).id, row.id);
    assert.equal(switched.installations.length, group.installations.length + 1);

    // Tamper only with the test copy. The DSH main executable remains intact.
    const file =
      id === "dsh" ? path.join(row.path, "Contents/Info.plist") : row.path;
    assert.equal(fs.realpathSync(file), file);
    assert.ok(file.startsWith(context.root + path.sep));
    const meta = fs.statSync(file);
    assert.ok(meta.isFile() && meta.nlink === 1);
    fs.chmodSync(file, 0o600);
    fs.appendFileSync(file, " ");
    fs.chmodSync(file, meta.mode & 0o777);
    await request(id, { action: "managedPath" }, false);
    await request(id, { action: "managedPath", id: row.id }, false);
    console.log(id, "已拒绝变更后的受管副本");
  }
}

export async function testVersions(context) {
  const { inventory, start, stop } = context;
  const { request, plans, apply, current } = harness(context);
  for (const id of [
    "opencode",
    "claude",
    "dsh",
    "antigravity",
    "hermes",
    "grok",
    "claude-desktop",
  ]) {
    await request(id, { action: "check" });
    const { releases } = await inventory(id);
    for (const r of releases) console.log(r.source, r.latest ?? r.error);
    for (const r of releases.filter((r) => r.managed))
      assert.ok(r.latest && !r.stale, JSON.stringify(r));
  }
  const id = "opencode";
  const feeds = (await inventory(id)).releases;
  const older = feeds.find((r) => r.major === 1).latest;
  const newer = feeds.find((r) => r.major === 2).latest;
  const first = await plans(id, older);
  assert.match(first.integrity, /^sha512-/);
  const stopped = await apply(id, first, true);
  assert.equal(stopped.preferredId, null);
  assert(!fs.existsSync(first.path));
  const installed = await apply(id, await plans(id, older));
  assert.equal(current(installed).version, older);
  assert.equal(current(installed).update.status, "current");
  assert.equal(installed.rollback, "自动选择");
  assert.equal(installed.operations[0].result, "succeeded");
  assert.equal(installed.operations[1].result, "cancelled");
  await request(id, { action: "apply", id: first.id }, false);
  const upgrade = await plans(id, newer);
  assert.equal(upgrade.action, "跨主版本升级");
  const updated = await apply(id, upgrade);
  assert.equal(current(updated).version, newer);
  assert.equal(
    updated.installations.filter((row) => row.kind === "managed").length,
    2,
  );
  await stop();
  await start();
  assert.equal(current(await inventory(id)).version, newer);
  assert.equal(
    (await inventory(id)).releases.find((r) => r.major === 1).latest,
    older,
  );
  await request(id, { action: "apply", id: upgrade.id }, false);
  const revert = await plans(id, null);
  assert.equal(revert.size, null);
  const reverted = await apply(id, revert);
  assert.equal(current(reverted).version, older);
  const repeat = await request(id, { action: "apply", id: revert.id });
  assert.equal(repeat.status, "succeeded");
  assert.equal(
    (await inventory(id)).operations.length,
    reverted.operations.length,
  );
  const switched = await apply(id, await plans(id, newer));
  assert.equal(current(switched).version, newer);
  const down = await plans(id, older);
  assert.equal(down.action, "跨主版本降级");
  assert.equal(down.size, null);
  assert.equal(current(await apply(id, down)).version, older);
  const sha = await plans(id, null);
  fs.chmodSync(upgrade.path, 0o600);
  await request(id, { action: "apply", id: sha.id });
  let result;
  for (let n = 0; n < 40; n++) {
    result = await request(id, { action: "status", id: sha.id });
    if (result.status === "failed") break;
    await wait(250);
  }
  assert.equal(result.status, "failed");
  assert.equal(current(await inventory(id)).version, older);
  const claude = (await inventory("claude")).releases[0].latest;
  assert.equal(
    current(await apply("claude", await plans("claude", claude))).version,
    claude,
  );
  const automatic = await plans("claude", null);
  assert.equal(automatic.path, null);
  assert.equal(automatic.to, "自动选择");
  const reset = await apply("claude", automatic);
  assert.equal(reset.preferredId, null);
  assert.ok(reset.installations.some((row) => row.kind === "managed"));
  const restored = await apply("claude", await plans("claude", null));
  assert.equal(current(restored).version, claude);
  console.log(
    "已验证受管安装、跨主版本升级、降级、离线回切、恢复自动、取消、重启、重复确认和文件替换保护。",
  );
}
