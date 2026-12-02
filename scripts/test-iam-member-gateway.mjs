import assert from "node:assert/strict";
import { execFile, spawn } from "node:child_process";
import { randomUUID } from "node:crypto";
import { once } from "node:events";
import {
  mkdirSync,
  mkdtempSync,
  readFileSync,
  realpathSync,
  rmSync,
} from "node:fs";
import { createServer } from "node:http";
import net from "node:net";
import { tmpdir } from "node:os";
import path from "node:path";
import { createInterface } from "node:readline";
import { setTimeout as delay } from "node:timers/promises";
import { promisify } from "node:util";

const binary = path.resolve(
  process.env.LOCAL_AGENT_TEST_SERVICE_BINARY ??
    "target/debug/local-agent-service",
);
const root = realpathSync(
  mkdtempSync(path.join(tmpdir(), "local-agent-iam-member-")),
);
const data = path.join(root, "data");
const source = path.join(root, "source");
mkdirSync(source, { mode: 0o700 });
const env = {
  ...process.env,
  LOCAL_AGENT_SOURCE_HOME: source,
  LOCAL_AGENT_TEST_MEMORY_VAULT: "1",
  LOCAL_AGENT_TEST_IDLE_AGENTS: "1",
};
const cli = (...args) =>
  promisify(execFile)(
    binary,
    ["gateway", args[0], "--data-dir", data, ...args.slice(1)],
    { env, timeout: 15000 },
  );
const wireModel = "private-fixture-model";
const received = [];
const servers = [];
let release;
let child;
let runtime;
let stderr = "";

async function fixture(label, latency) {
  const server = createServer(async (request, reply) => {
    let raw = "";
    for await (const bytes of request) raw += bytes;
    const body = JSON.parse(raw);
    const prompt = body.messages?.[0]?.content;
    received.push({
      label,
      model: body.model,
      prompt,
      auth: request.headers.authorization,
    });
    const message = {
      id: "msg_" + randomUUID().replaceAll("-", ""),
      type: "message",
      role: "assistant",
      model: body.model,
      content: [{ type: "text", text: label }],
      stop_reason: "end_turn",
      stop_sequence: null,
      usage: { input_tokens: 10, output_tokens: 2 },
    };
    if (!body.stream) {
      reply.writeHead(200, { "content-type": "application/json" });
      reply.end(JSON.stringify(message));
      return;
    }
    reply.writeHead(200, {
      "content-type": "text/event-stream",
      "x-fixture-private": "upstream-detail",
    });
    const event = (type, value = {}) =>
      reply.write(
        `event: ${type}\ndata: ${JSON.stringify({ type, ...value })}\n\n`,
      );
    event("message_start", {
      message: {
        ...message,
        content: [],
        stop_reason: null,
        usage: { input_tokens: 10, output_tokens: 0 },
      },
    });
    await delay(latency);
    event("content_block_start", {
      index: 0,
      content_block: { type: "text", text: "" },
    });
    event("content_block_delta", {
      index: 0,
      delta: { type: "text_delta", text: label },
    });
    const finish = () => {
      event("content_block_stop", { index: 0 });
      event("message_delta", {
        delta: { stop_reason: "end_turn" },
        usage: { output_tokens: 2 },
      });
      event("message_stop");
      reply.end();
    };
    if (prompt === "Hold this fixture stream.") release = finish;
    else finish();
  });
  servers.push(server);
  server.listen(0, "127.0.0.1");
  await once(server, "listening");
  return `http://127.0.0.1:${server.address().port}`;
}

async function awaitValue(read, accept, label) {
  for (let attempt = 0; attempt < 80; attempt++) {
    const value = await read();
    if (accept(value)) return value;
    await delay(125);
  }
  assert.fail(label);
}

async function start() {
  stderr = "";
  child = spawn(binary, ["gateway", "serve", "--data-dir", data], {
    env,
    stdio: ["ignore", "pipe", "pipe"],
  });
  child.stderr.on("data", (bytes) => {
    stderr += bytes;
  });
  const stdout = createInterface({ input: child.stdout });
  await Promise.race([
    once(stdout, "line", { signal: AbortSignal.timeout(15000) }),
    once(child, "exit").then(() => {
      throw Error(`Service exited: ${stderr}`);
    }),
  ]);
  runtime = JSON.parse(
    readFileSync(path.join(data, "runtime/service.json"), "utf8"),
  );
}

async function local(
  route,
  {
    body,
    method = body === undefined ? "GET" : "POST",
    session,
    status = 200,
  } = {},
) {
  const headers = {
    authorization: `Bearer ${runtime.token}`,
    "content-type": "application/json",
  };
  if (session) headers["x-local-agent-session"] = session;
  const response = await fetch(`http://127.0.0.1:${runtime.port}${route}`, {
    method,
    headers,
    body: body === undefined ? undefined : JSON.stringify(body),
    signal: AbortSignal.timeout(15000),
  });
  const value = await response.json();
  assert.equal(
    response.status,
    status,
    `${method} ${route}: ${JSON.stringify(value)}`,
  );
  return value;
}

async function stop() {
  if (child?.exitCode !== null || child.signalCode !== null) return;
  const exited = once(child, "exit", { signal: AbortSignal.timeout(18000) });
  await local("/api/runtime/shutdown", { method: "POST" });
  const [code] = await exited;
  assert.equal(code, 0);
}

const reservation = net.createServer();
reservation.listen(0, "127.0.0.1");
await once(reservation, "listening");
const lanPort = reservation.address().port;
await new Promise((resolve) => reservation.close(resolve));
const endpoint = `http://127.0.0.1:${lanPort}`;

async function remote(route, { body, credential, headers = {} } = {}) {
  return fetch(endpoint + route, {
    method: body === undefined ? "GET" : "POST",
    headers: {
      "content-type": "application/json",
      ...(credential ? { authorization: `Bearer ${credential}` } : {}),
      ...headers,
    },
    body: body === undefined ? undefined : JSON.stringify(body),
    signal: AbortSignal.timeout(20000),
  });
}

try {
  await assert.rejects(
    cli(
      "configure",
      "--listen",
      `192.168.1.9:${lanPort}`,
      "--member-gateway",
      "true",
    ),
    /本机回环/,
  );
  await cli(
    "configure",
    "--listen",
    `127.0.0.1:${lanPort}`,
    "--concurrency",
    "4",
    "--member-gateway",
    "true",
  );
  await start();
  assert.equal(runtime.identity.persistent, true);
  assert.notEqual(runtime.port, lanPort);

  const ownerInput = {
    username: "owner",
    displayName: "管理者",
    password: `fixture-${randomUUID()}`,
  };
  const memberInput = (username) => ({
    username,
    displayName: username,
    password: `fixture-${randomUUID()}`,
  });
  const firstInput = memberInput("member-a");
  const secondInput = memberInput("member-b");
  const action = (kind, input = {}, session, status) =>
    local("/api/iam", { body: { kind, ...input }, session, status });
  const permit = await action("prepare", { recovery: false });
  await action("initialize", {
    operationId: permit.operationId,
    ...ownerInput,
  });
  const localLogin = ({ username, password }) =>
    action("login", { username, password });
  let admin = (await localLogin(ownerInput)).session;
  const first = await action(
    "create",
    { ...firstInput, role: "member" },
    admin,
  );
  const second = await action(
    "create",
    { ...secondInput, role: "member" },
    admin,
  );
  const api = (route, body, method) =>
    local(route, { body, method, session: admin });
  assert.equal((await api("/api/gateway-lan")).memberGateway, true);

  const models = [];
  for (const [name, lag] of [
    ["private-slow-upstream", 210],
    ["private-fast-upstream", 35],
  ]) {
    const provider = {
      id: "custom-" + randomUUID(),
      name,
      vendor: "custom",
      endpoint: await fixture(
        name.includes("fast") ? "FAST_OK" : "SLOW_OK",
        lag,
      ),
      protocol: "messages",
      model: wireModel,
      models: [wireModel],
      configured: true,
      revision: 0,
      category: "local",
    };
    await api("/api/providers", provider, "PUT");
    const verified = await api(`/api/providers/${provider.id}/verify`, {
      model: wireModel,
      expectedRevision: 1,
    });
    assert.equal(verified.state, "verified");
    models.push({
      id: randomUUID(),
      name: "Fixture candidate",
      providerId: provider.id,
      model: wireModel,
      capabilities: {
        contextWindow: 32000,
        maxOutputTokens: 4096,
        tools: true,
        thinking: false,
        inputModalities: ["text"],
      },
    });
  }
  const publish = (name, previous, candidates = models) =>
    api(
      "/api/model-services",
      {
        id: previous?.id ?? randomUUID(),
        revision: previous?.revision ?? 0,
        name,
        models: candidates,
        defaultModelId: candidates[0].id,
        routingPolicy: {
          enabled: true,
          order: candidates.map(({ id }) => id),
          disabledModels: [],
          fallbackOnFailure: true,
          fallbackOnRateLimit: true,
          maxAttempts: 2,
          deadlineSeconds: 30,
          cooldownSeconds: 60,
          limits: [],
        },
      },
      "PUT",
    );
  const service = await publish("Shared fixture service");
  const privateService = await publish("Unassigned fixture service");
  const serviceModel = `local-agent-service-${service.id}`;
  const privateModel = `local-agent-service-${privateService.id}`;
  const grant = (account, allow) =>
    action(
      "grant",
      { accountId: account.id, serviceId: service.id, allow },
      admin,
    );
  await grant(first, true);
  await grant(second, true);

  const login = (input) =>
    remote("/iam/v1/auth/login", {
      body: { username: input.username, password: input.password },
    });
  assert.equal((await login(ownerInput)).status, 403);
  const memberLogin = async (input) => {
    const response = await login(input);
    assert.equal(response.status, 200);
    assert.equal(response.headers.get("cache-control"), "no-store");
    return response.json();
  };
  let a = await memberLogin(firstInput);
  const b = await memberLogin(secondInput);
  assert.equal(a.account.id, first.id);
  assert(a.expiresIn > 0);
  assert.notEqual(a.session, a.gatewayKey);
  const catalog = (credential) => remote("/iam/v1/catalog", { credential });
  assert.equal((await catalog(a.gatewayKey)).status, 401);
  assert.equal((await catalog(admin)).status, 401);
  assert.deepEqual(await (await catalog(a.session)).json(), { services: [] });
  assert.equal(
    (
      await remote("/iam/v1/catalog", {
        credential: a.session,
        headers: { origin: "https://fixture.invalid" },
      })
    ).status,
    403,
  );
  assert.equal(
    (await remote("/api/providers", { credential: a.session })).status,
    404,
  );

  const modelCall = (
    credential,
    model = serviceModel,
    prompt = "Fixture call.",
    session = randomUUID(),
  ) =>
    remote("/v1/messages", {
      credential,
      headers: { "x-local-agent-session-id": session },
      body: {
        model,
        stream: true,
        max_tokens: 24,
        messages: [{ role: "user", content: prompt }],
      },
    });
  assert.equal((await modelCall(a.gatewayKey)).status, 403);
  assert.equal((await modelCall(a.session)).status, 401);
  const memberQuotas = (account) =>
    action("memberQuotas", { accountId: account.id }, admin);
  const quota = async (account) => (await memberQuotas(account)).quotas[0];
  const setQuota = async (account, dailyTokens, expectedRevision) => {
    const current = await memberQuotas(account);
    return action(
      "setMemberQuota",
      {
        input: {
          storeId: current.storeId,
          accountId: account.id,
          serviceId: service.id,
          dailyTokens,
          expectedRevision: expectedRevision ?? current.quotas[0].revision,
        },
      },
      admin,
    );
  };
  assert.equal((await quota(first)).daily, null);
  await setQuota(first, 1000);
  await setQuota(second, 1000);
  const nameView = await (await catalog(a.session)).text();
  const [published] = JSON.parse(nameView).services;
  assert.equal(JSON.parse(nameView).services.length, 1);
  assert.equal(published.model, serviceModel);
  assert.equal(published.dailyQuota.limit, 1000);
  assert.equal(published.capabilities.contextWindow, 32000);
  assert.equal(new Date(published.dailyQuota.resetsAt).getUTCHours(), 0);
  for (const hidden of [
    wireModel,
    "private-slow-upstream",
    "https://",
    "127.0.0.1",
    privateService.id,
  ])
    assert(!nameView.includes(hidden));
  assert.equal((await modelCall(a.gatewayKey, privateModel)).status, 403);

  const latency = "/api/model-service-latency";
  const scope = { kind: "service", id: service.id };
  await api(latency, {
    kind: "configure",
    scope,
    settings: {
      targetRevision: service.revision,
      expectedRevision: 0,
      intervalMinutes: null,
      preference: { freshnessSeconds: 1800, slowThresholdMs: 120 },
    },
  });
  await api(latency, {
    kind: "measure",
    scope,
    targetRevision: service.revision,
  });
  await awaitValue(
    () => api(latency, { kind: "view", scope }),
    ({ candidates }) =>
      candidates.length === 2 &&
      candidates.every(({ metrics }) => metrics.result === "measured"),
    "Expected both simulated TTFT samples",
  );

  async function completed(response) {
    assert.equal(
      response.status,
      200,
      await (response.ok ? Promise.resolve("") : response.clone().text()),
    );
    assert.match(response.headers.get("content-type"), /text\/event-stream/);
    assert.equal(response.headers.get("x-fixture-private"), null);
    const text = await response.text();
    assert.match(text, /FAST_OK/);
    assert(text.includes(serviceModel));
    assert(!text.includes(wireModel));
    assert(!text.includes(a.gatewayKey));
    assert.match(text, /message_stop/);
  }

  await completed(await modelCall(a.gatewayKey));
  assert.equal(received.at(-1).label, "FAST_OK");
  assert.equal(received.at(-1).model, wireModel);
  assert.notEqual(received.at(-1).auth, `Bearer ${a.gatewayKey}`);
  assert.equal((await quota(first)).daily.used, 12);
  assert.equal((await quota(second)).daily.used, 0);

  await setQuota(first, 12);
  const count = received.length;
  assert.equal((await modelCall(a.gatewayKey)).status, 429);
  assert.equal(received.length, count);
  await completed(await modelCall(b.gatewayKey));
  assert.equal((await quota(second)).daily.used, 12);

  await setQuota(first, 1000);
  const held = await modelCall(
    a.gatewayKey,
    serviceModel,
    "Hold this fixture stream.",
  );
  await awaitValue(
    async () => release,
    Boolean,
    "The first member's response is still streaming",
  );
  assert((await quota(first)).daily.reserved > 0);
  await grant(first, false);
  assert.deepEqual(await (await catalog(a.session)).json(), { services: [] });
  assert.equal((await modelCall(a.gatewayKey)).status, 403);
  release();
  release = undefined;
  await completed(held);
  await grant(first, true);
  assert.equal((await quota(first)).daily.used, 24);
  assert.equal((await quota(first)).daily.reserved, 0);

  await action(
    "password",
    {
      accountId: first.id,
      revision: first.revision,
      password: `fixture-${randomUUID()}`,
    },
    admin,
  );
  assert.equal((await catalog(a.session)).status, 401);
  assert.equal((await modelCall(a.gatewayKey)).status, 401);
  const requests = await api("/api/requests");
  const rows = Array.isArray(requests) ? requests : requests.items;
  assert(
    rows.some(
      (row) =>
        row.client?.id === `iam:${first.id}` ||
        row.clientId === `iam:${first.id}`,
    ),
    "Host request records identify the authorized member",
  );

  const database = readFileSync(path.join(data, "local-agent.sqlite3"));
  assert(
    !database.includes(b.gatewayKey) &&
      !database.includes(b.session) &&
      !database.includes(secondInput.password),
  );
  await stop();
  await start();
  assert.equal((await catalog(b.session)).status, 401);
  admin = (await localLogin(ownerInput)).session;
  a = await memberLogin(secondInput);
  assert.equal((await quota(first)).daily.used, 24);
  assert.equal((await quota(second)).daily.used, 12);
  assert.equal(
    (await (await catalog(a.session)).json()).services[0].dailyQuota.used,
    12,
  );
  await publish(
    "Updated fixture service",
    service,
    models.map((model) => ({
      ...model,
      capabilities: { ...model.capabilities, contextWindow: 16000 },
    })),
  );
  const [updated] = (await (await catalog(a.session)).json()).services;
  assert.equal(updated.name, "Updated fixture service");
  assert.equal(updated.model, serviceModel);
  assert.equal(updated.capabilities.contextWindow, 16000);
  assert.equal(updated.dailyQuota.used, 12);
  const next = await modelCall(a.gatewayKey);
  assert.equal(next.status, 200);
  assert.match(await next.text(), /message_stop/);
  assert.equal((await quota(second)).daily.used, 24);
  await stop();
  console.log(
    "Verified loopback admission, member-only credential audiences, redacted model catalog and streamed alias, M2 TTFT routing, isolated daily quotas, concurrent reservation, grant revocation, password reset, request attribution, restart, and model service republication.",
  );
} finally {
  if (child && child.exitCode === null && child.signalCode === null) {
    const done = once(child, "exit");
    child.kill("SIGTERM");
    await done;
  }
  if (release) release();
  for (const server of servers) {
    server.closeAllConnections();
    server.close();
  }
  rmSync(root, { recursive: true, force: true });
}
