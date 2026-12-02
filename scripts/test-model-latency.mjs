import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { randomUUID } from "node:crypto";
import { once } from "node:events";
import {
  mkdirSync,
  mkdtempSync,
  readFileSync,
  realpathSync,
  rmSync,
  writeFileSync,
} from "node:fs";
import http from "node:http";
import { tmpdir } from "node:os";
import path from "node:path";
import { createInterface } from "node:readline";
import { setTimeout as delay } from "node:timers/promises";

const directory = realpathSync(
  mkdtempSync(path.join(tmpdir(), "local-agent-latency-")),
);
const source = path.join(directory, "source");
const data = path.join(directory, "data");
const opencode = path.join(source, ".config/opencode");
mkdirSync(opencode, { recursive: true, mode: 0o700 });
const configPath = path.join(opencode, "opencode.json");
const original = '{"autoupdate":false}\n';
writeFileSync(configPath, original, { mode: 0o600 });
const servers = [];
const network = [];
let child, stopped;
let stderr = "";

async function fixture(name, latency, protocol = "messages") {
  const control = { status: 200 };
  const server = http.createServer(async (request, reply) => {
    let raw = "";
    for await (const chunk of request) raw += chunk;
    const body = JSON.parse(raw);
    const probe =
      body.stream === true &&
      (body.max_tokens ?? body.max_output_tokens) === 16;
    network.push({ name, probe, model: body.model, body });
    if (control.status !== 200) {
      reply.writeHead(control.status, {
        "Content-Type": "application/json",
        "Retry-After": "60",
      });
      reply.end(
        JSON.stringify({
          error: { type: "rejected", message: "Fixture rejection" },
        }),
      );
      return;
    }
    const id = "msg_" + randomUUID().replaceAll("-", "");
    const event = (type, value = {}) =>
      reply.write(
        `event: ${type}\ndata: ${JSON.stringify({ type, ...value })}\n\n`,
      );
    const frame = (value) => reply.write(`data: ${JSON.stringify(value)}\n\n`);
    if (protocol !== "messages") {
      const response = { id, model: body.model };
      const usage = { input_tokens: 8, output_tokens: 2 };
      const chat = protocol === "chat-completions";
      reply.writeHead(200, {
        "Content-Type": body.stream ? "text/event-stream" : "application/json",
      });
      if (!body.stream) {
        reply.end(
          JSON.stringify(
            chat
              ? {
                  ...response,
                  object: "chat.completion",
                  choices: [{ message: { role: "assistant", content: name } }],
                }
              : {
                  ...response,
                  object: "response",
                  status: "completed",
                  output: [],
                },
          ),
        );
      } else if (chat) {
        frame({
          ...response,
          choices: [
            { delta: { role: "assistant", reasoning_content: "hidden" } },
          ],
        });
        await delay(latency);
        frame({
          ...response,
          choices: [{ delta: { content: name }, finish_reason: "stop" }],
        });
        frame({
          ...response,
          choices: [],
          usage: { prompt_tokens: 8, completion_tokens: 2 },
        });
        reply.end("data: [DONE]\n\n");
      } else {
        event("response.created", { response });
        await delay(latency);
        event("response.output_text.delta", { delta: name });
        event("response.completed", { response: { ...response, usage } });
        reply.end();
      }
      return;
    }
    const message = {
      id,
      type: "message",
      role: "assistant",
      model: body.model,
      content: [],
      stop_reason: null,
      stop_sequence: null,
      usage: { input_tokens: 8, output_tokens: 0 },
    };
    if (!body.stream) {
      reply.writeHead(200, { "Content-Type": "application/json" });
      reply.end(
        JSON.stringify({
          ...message,
          content: [{ type: "text", text: name }],
          stop_reason: "end_turn",
          usage: { input_tokens: 8, output_tokens: 2 },
        }),
      );
      return;
    }
    reply.writeHead(200, { "Content-Type": "text/event-stream" });
    event("message_start", { message });
    await delay(latency);
    event("content_block_start", {
      index: 0,
      content_block: { type: "text", text: "" },
    });
    event("content_block_delta", {
      index: 0,
      delta: { type: "text_delta", text: name },
    });
    event("content_block_stop", { index: 0 });
    event("message_delta", {
      delta: { stop_reason: "end_turn" },
      usage: { output_tokens: 2 },
    });
    event("message_stop");
    reply.end();
  });
  servers.push(server);
  server.listen(0, "127.0.0.1");
  await once(server, "listening");
  return { control, url: `http://127.0.0.1:${server.address().port}` };
}

async function until(read, accept, label) {
  for (let i = 0; i < 55; i++) {
    const result = await read();
    if (accept(result)) return result;
    await delay(200);
  }
  assert.fail(label);
}

try {
  const token = randomUUID();
  child = spawn(
    process.env.LOCAL_AGENT_TEST_SERVICE_BINARY ??
      "target/debug/local-agent-service",
    ["--data-dir", data],
    {
      env: {
        ...process.env,
        LOCAL_AGENT_SERVICE_TOKEN: token,
        LOCAL_AGENT_SOURCE_HOME: source,
        LOCAL_AGENT_TEST_MEMORY_VAULT: "1",
        LOCAL_AGENT_TEST_IDLE_AGENTS: "1",
      },
      stdio: ["ignore", "pipe", "pipe"],
    },
  );
  child.stderr.on("data", (chunk) => (stderr += chunk));
  stopped = once(child, "exit");
  const first = createInterface({ input: child.stdout });
  const runtime = await Promise.race([
    once(first, "line", { signal: AbortSignal.timeout(15000) }).then(([line]) =>
      JSON.parse(line),
    ),
    stopped.then(() => {
      throw Error(`Service did not start ${stderr}`);
    }),
  ]);
  const base = `http://127.0.0.1:${runtime.port}`;
  async function api(
    route,
    payload,
    method = payload === undefined ? "GET" : "POST",
    expected = 200,
  ) {
    const result = await fetch(base + route, {
      method,
      headers: {
        authorization: `Bearer ${token}`,
        "content-type": "application/json",
      },
      body: payload === undefined ? undefined : JSON.stringify(payload),
      signal: AbortSignal.timeout(10000),
    });
    const text = await result.text();
    assert.equal(result.status, expected, text);
    return JSON.parse(text);
  }
  const providerPath = "/api/provider-model-latency";
  const servicePath = "/api/model-service-latency";
  async function publish(
    name,
    url,
    model = "latency-fixture",
    protocol = "messages",
  ) {
    const provider = {
      id: "custom-" + randomUUID(),
      name,
      vendor: "custom",
      protocol,
      endpoint: url,
      model,
      models: [model],
      configured: true,
      credentialRef: null,
      credentialLabel: null,
      revision: 0,
      category: "local",
    };
    await api("/api/providers", provider, "PUT");
    const verified = await api(`/api/providers/${provider.id}/verify`, {
      expectedRevision: 1,
      model,
    });
    assert.equal(verified.state, "verified");
    return { ...provider, revision: 1 };
  }
  const slow = await fixture("slow", 300);
  const fast = await fixture("fast", 30);
  const other = await fixture("different", 5);
  const left = await publish("Slow", slow.url);
  const right = await publish("Fast", fast.url);
  const unrelated = await publish(
    "Different model",
    other.url,
    "other-fixture",
  );
  const models = [left, right, unrelated].map((item) => ({
    id: randomUUID(),
    name: item.name,
    providerId: item.id,
    model: item.model,
    capabilities: {
      contextWindow: 32000,
      maxOutputTokens: 4096,
      tools: true,
      thinking: false,
      inputModalities: ["text"],
    },
  }));
  const service = await api(
    "/api/model-services",
    {
      id: randomUUID(),
      revision: 0,
      name: "Latency fixture service",
      defaultModelId: models[0].id,
      models,
      routingPolicy: {
        enabled: true,
        order: models.map((m) => m.id),
        disabledModels: [],
        fallbackOnFailure: true,
        fallbackOnRateLimit: true,
        maxAttempts: 3,
        deadlineSeconds: 30,
        cooldownSeconds: 60,
        limits: [],
      },
    },
    "PUT",
  );
  const scope = { kind: "service", id: service.id };
  const view = () => api(servicePath, { kind: "view", scope });
  const usage = () => api(providerPath, { kind: "usage" });
  const configure = (expectedRevision, preference, intervalMinutes = null) =>
    api(servicePath, {
      kind: "configure",
      scope,
      settings: {
        expectedRevision,
        targetRevision: service.revision,
        intervalMinutes,
        preference,
      },
    });

  assert.equal((await view()).profile, null);
  assert.deepEqual(await usage(), {
    attempts: 0,
    reportedAttempts: 0,
    reportedTokens: 0,
  });
  assert.equal(
    network.some((call) => call.probe),
    false,
  );
  const preference = { freshnessSeconds: 1800, slowThresholdMs: 200 };
  const profile = await configure(0, preference, 5);
  assert.equal(profile.intervalMinutes, 5);
  assert(profile.nextDueMs > Date.now() + 4 * 60_000);
  const queued = await api(servicePath, {
    kind: "measure",
    scope,
    targetRevision: service.revision,
  });
  assert.equal(queued.queued, true);
  const measured = await until(
    view,
    (value) =>
      value.candidates.length === 3 &&
      value.candidates.every(({ metrics }) => metrics.result === "measured"),
    "Did not capture all three isolated probe samples",
  );
  const samples = measured.candidates.map(({ metrics }) => metrics.probeTtftMs);
  assert(samples[0] > samples[1] && samples[1] > 0);
  assert.deepEqual(await usage(), {
    attempts: 3,
    reportedAttempts: 3,
    reportedTokens: 30,
  });
  assert(
    network
      .filter((call) => call.probe)
      .every(
        ({ body }) =>
          body.stream &&
          body.max_tokens === 16 &&
          body.thinking?.type === "disabled" &&
          !body.tools,
      ),
  );
  const observed = await api("/api/requests");
  assert.deepEqual(
    Array.isArray(observed) ? observed : observed.items,
    [],
    "Probe calls must stay out of user requests",
  );

  const status = await api("/api/provider-status");
  const config = status.configs.find((item) => item.agentId === "opencode");
  const tx = await api("/api/model-service-connections", {
    agentId: "opencode",
    expectedRevision: config.revision,
    serviceId: service.id,
    expectedServiceRevision: service.revision,
  });
  await api(`/api/provider-switches/${tx.id}/apply`, {});
  const attached = JSON.parse(readFileSync(configPath, "utf8"));
  const upstream = attached.provider[attached.model.split("/")[0]].options;
  const session = "ses_latencyfixture" + randomUUID().replaceAll("-", "");
  async function request(
    messages,
    model = "local-agent-default",
    sessionId = session,
  ) {
    const response = await fetch(upstream.baseURL + "/messages", {
      method: "POST",
      headers: {
        "x-api-key": upstream.apiKey,
        "content-type": "application/json",
        "x-opencode-session": sessionId,
      },
      body: JSON.stringify({ messages, model, max_tokens: 40, stream: true }),
      signal: AbortSignal.timeout(15000),
    });
    const content = await response.text();
    assert.equal(response.status, 200, content);
    return content;
  }
  const firstPrompt = [{ role: "user", content: "first turn" }];
  await request(firstPrompt);
  assert.equal(
    network.at(-1).name,
    "fast",
    "Confirmed new default turn must select the faster matching model, not an unrelated model",
  );
  await request(
    firstPrompt,
    `local-agent-model-${models[0].id}`,
    "ses_explicitlatencyfixture",
  );
  assert.equal(
    network.at(-1).name,
    "slow",
    "Explicit model alias takes priority over TTFT",
  );
  const priority = await configure(profile.revision, null);
  assert.equal(priority.intervalMinutes, null);
  const continuation = [
    ...firstPrompt,
    {
      role: "assistant",
      content: [{ type: "tool_use", id: "tool-one", name: "read", input: {} }],
    },
    {
      role: "user",
      content: [
        { type: "tool_result", tool_use_id: "tool-one", content: "fixture" },
      ],
    },
  ];
  await request(continuation, `local-agent-model-${models[0].id}`);
  assert.equal(
    network.at(-1).name,
    "fast",
    "Tool continuation must stay on the accepted per-turn route",
  );
  await request([
    ...firstPrompt,
    { role: "assistant", content: "fast" },
    { role: "user", content: "second turn" },
  ]);
  assert.equal(
    network.at(-1).name,
    "slow",
    "Fixed priority applies to the next confirmed turn after switching off TTFT",
  );
  const rightScope = { kind: "provider", id: right.id, model: right.model };
  const probeCount = network.filter((call) => call.probe).length;
  await api(providerPath, {
    kind: "measure",
    scope: rightScope,
    targetRevision: right.revision,
  });
  await until(
    () => api(providerPath, { kind: "view", scope: rightScope }),
    (value) => value.candidates[0]?.metrics.result === "recentTraffic",
    "Expected a recent real call to suppress paid probes",
  );
  assert.equal(network.filter((call) => call.probe).length, probeCount);

  async function measureProvider(provider) {
    const scope = { kind: "provider", id: provider.id, model: provider.model };
    await api(providerPath, {
      kind: "measure",
      scope,
      targetRevision: provider.revision,
    });
    return () => api(providerPath, { kind: "view", scope });
  }
  for (const protocol of ["chat-completions", "responses"]) {
    const upstream = await fixture(protocol, 65, protocol);
    const provider = await publish(
      protocol,
      upstream.url,
      "probe-wire",
      protocol,
    );
    const read = await measureProvider(provider);
    const wired = await until(
      read,
      ({ candidates }) => candidates[0].metrics.result === "measured",
      `Expected ${protocol} streaming sample`,
    );
    const { metrics } = wired.candidates[0];
    assert(
      metrics.probeTtftMs >= 45,
      `Only visible text starts ${protocol} TTFT`,
    );
    assert.equal(metrics.reportedTokens, 10);
    const probe = network.find((call) => call.name === protocol && call.probe);
    assert(probe && !probe.body.tools);
    if (protocol === "chat-completions")
      assert.equal(probe.body.stream_options.include_usage, true);
  }
  for (const [status, reason] of [
    [403, "authRejected"],
    [429, "cooling"],
  ]) {
    const name = `rejected-${status}`;
    const upstream = await fixture(name, 10);
    const provider = await publish(name, upstream.url);
    upstream.control.status = status;
    const read = await measureProvider(provider);
    const rejected = await until(
      read,
      ({ candidates }) => candidates[0].metrics.httpStatus === status,
      `Expected HTTP ${status} probe rejection`,
    );
    assert.equal(rejected.candidates[0].metrics.reportedAttempts, 0);
    await measureProvider(provider);
    await until(
      read,
      ({ profile, candidates }) =>
        !profile.queued && candidates[0].metrics.result === reason,
      `Expected subsequent probe blocked after HTTP ${status}`,
    );
    assert.equal(
      network.filter((call) => call.name === name && call.probe).length,
      1,
    );
  }
  assert.deepEqual(await usage(), {
    attempts: 7,
    reportedAttempts: 5,
    reportedTokens: 50,
  });

  const restore = await api(`/api/provider-switches/${tx.id}/restore`, {});
  await api(`/api/provider-switches/${restore.id}/apply`, {});
  assert.equal(readFileSync(configPath, "utf8"), original);
  console.log(
    "Verified all three streaming wires, opt-in probes, separate usage, same-model TTFT routing, explicit selection, pinned continuation, passive-traffic suppression, 403/429 holds, and byte-for-byte restore.",
  );
} finally {
  if (child) {
    if (child.exitCode == null && child.signalCode == null)
      child.kill("SIGTERM");
    await stopped;
  }
  for (const server of servers) {
    server.closeAllConnections();
    server.close();
  }
  rmSync(directory, { recursive: true, force: true });
}
