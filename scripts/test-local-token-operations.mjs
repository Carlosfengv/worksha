import assert from "node:assert/strict";
import fs from "node:fs";
import path from "node:path";
import http from "node:http";
import {tmpdir} from "node:os";
import {spawn} from "node:child_process";
import {once} from "node:events";
import {createInterface} from "node:readline";
import {createHash, randomUUID} from "node:crypto";
import {DatabaseSync} from "node:sqlite";

const binary = path.resolve(process.env.LOCAL_AGENT_TEST_SERVICE_BINARY ?? "target/debug/local-agent-service");
const previous = process.env.LOCAL_TOKEN_PREVIOUS_BINARY && path.resolve(process.env.LOCAL_TOKEN_PREVIOUS_BINARY);
const root = fs.realpathSync(fs.mkdtempSync(path.join(tmpdir(), "local-token-operations-")));
const hash = file => createHash("sha256").update(fs.readFileSync(file)).digest("hex");
const report = {passed: false, binarySha256: hash(binary), cases: [], realKeychainCalls: 0, realModelCalls: 0, simulatedUpstreamCalls: 0};
const children = new Set();
const upstream = http.createServer(async (request, response) => {
  let raw = ""; for await (const bytes of request) raw += bytes;
  const body = JSON.parse(raw); report.simulatedUpstreamCalls++;
  response.writeHead(200, {"content-type": "application/json"});
  response.end(JSON.stringify({id: randomUUID(), type: "message", role: "assistant", model: body.model, content: [{type: "text", text: "OK"}], stop_reason: "end_turn", usage: {input_tokens: 5, output_tokens: 2}}));
});
await new Promise(resolve => upstream.listen(0, "127.0.0.1", resolve));
const record = text => report.cases.push(text);
function sql(context, fn) {const db = new DatabaseSync(path.join(context.data, "local-agent.sqlite3")); try {return fn(db);} finally {db.close();}}
async function stop(child) {
  if (!child || child.exitCode !== null || child.signalCode !== null) return;
  const done = once(child, "exit"), timer = setTimeout(() => child.kill("SIGKILL"), 8000); timer.unref(); child.kill("SIGTERM");
  try {await done;} finally {clearTimeout(timer);}
}
async function boot(context, executable = binary) {
  const child = spawn(executable, ["--data-dir", context.data], {env: {...process.env, LOCAL_AGENT_SOURCE_HOME: context.home, LOCAL_AGENT_SERVICE_TOKEN: context.token, LOCAL_AGENT_TEST_MEMORY_VAULT: "1", LOCAL_AGENT_TEST_IDLE_AGENTS: "1"}, stdio: ["ignore", "pipe", "pipe"]});
  children.add(child); child.once("exit", () => children.delete(child)); context.child = child;
  let stderr = ""; child.stderr.on("data", bytes => {stderr += bytes;});
  const lines = createInterface({input: child.stdout});
  try {const [line] = await Promise.race([once(lines, "line", {signal: AbortSignal.timeout(15000)}), once(child, "exit").then(() => {throw Error(stderr);})]); context.base = "http://127.0.0.1:" + JSON.parse(line).port;}
  finally {lines.close();}
  return context;
}
async function api(context, route, body, status = 200, method = body === undefined ? "GET" : "POST", headers = {}) {
  const response = await fetch(context.base + route, {method, headers: {Authorization: "Bearer " + context.token, "content-type": "application/json", ...headers}, body: body === undefined ? undefined : JSON.stringify(body), signal: AbortSignal.timeout(15000)});
  const raw = await response.text(); assert.equal(response.status, status, raw); return JSON.parse(raw);
}
function context(name) {
  const folder = path.join(root, name), home = path.join(folder, "home"), data = path.join(folder, "data");
  fs.mkdirSync(path.join(home, ".claude"), {recursive: true}); fs.mkdirSync(path.join(home, ".codex"));
  const file = path.join(home, ".claude/settings.json"); fs.writeFileSync(file, '{"env":{"KEEP_ME":"yes"},"permissions":{"allow":["Read"]}}\n', {mode: 0o600});
  fs.writeFileSync(path.join(home, ".codex/config.toml"), "model='fixture'\nmodel_provider='local'\n[model_providers.local]\nbase_url='http://localhost:11434/v1'\nwire_api='chat'\n", {mode: 0o600});
  return {home, data, file, token: randomUUID(), sourceHash: hash(file)};
}
const protocol = context => api(context, "/api/local-tokens/protocol");
const query = (context, identity, status = 200) => api(context, "/api/local-tokens/query", identity, status);
const resume = (context, identity, status = 200) => api(context, "/api/local-tokens/continue", identity, status);
const cancel = (context, identity, status = 200) => api(context, "/api/local-tokens/cancel", identity, status);
const bindings = context => sql(context, db => Object.fromEntries(["gateway_bindings", "gateway_route_versions", "model_service_bindings"].map(table => [table, db.prepare(`SELECT count(*) n FROM ${table}`).get().n])));
const tokenValues = context => sql(context, db => db.prepare("SELECT domain,name,hex(value) value,value_hash,revision FROM local_token_values ORDER BY domain,name").all());
const originalMaterial = context => sql(context, db => Object.fromEntries(["credential_recovery_scope", "credential_recovery_values", "credential_legacy_scope", "credential_legacy_operations", "native_import_scope", "native_import_operations", "providers", "provider_operation_scope", "provider_operations"].map(table => [table, db.prepare(`SELECT * FROM ${table} ORDER BY rowid`).all()])));
async function fixture(name, executable = binary, contextWindow = 32768) {
  const c = await boot(context(name), executable);
  const p = {id: "custom-" + randomUUID(), name: "Owned local token", vendor: "custom", endpoint: "http://127.0.0.1:" + upstream.address().port, protocol: "messages", model: "fixture-model", models: ["fixture-model"], disabledModels: [], configured: true, revision: 0, credentialRef: null, credentialLabel: null, category: "local"};
  await api(c, "/api/providers", p, 200, "PUT"); c.provider = {...p, revision: 1};
  assert.equal((await api(c, `/api/providers/${p.id}/verify`, {expectedRevision: 1, model: p.model})).state, "verified");
  const modelId = randomUUID(); c.service = await api(c, "/api/model-services", {id: randomUUID(), revision: 0, name: "Owned service", defaultModelId: modelId, models: [{id: modelId, name: "Default", providerId: p.id, model: p.model, capabilities: {contextWindow, maxOutputTokens: 8192, tools: true, thinking: false, inputModalities: ["text"]}}]}, 200, "PUT");
  c.config = (await api(c, "/api/provider-status")).configs.find(v => v.agentId === "claude");
  const pcol = await protocol(c); c.identity = {storeId: pcol.storeId, namespaceId: pcol.namespaceId, operationId: randomUUID()};
  assert.equal(pcol.schemaVersion, 18); return c;
}
function input(c, purpose) {return purpose === "model_service" ? {agentId: "claude", expectedRevision: c.config.revision, serviceId: c.service.id, expectedServiceRevision: c.service.revision, operation: c.identity} : {agentId: "claude", expectedRevision: c.config.revision, providerId: c.provider.id, expectedProviderRevision: 1, model: c.provider.model, operation: c.identity};}
const routes = {fixed_route: "/api/provider-switches", dynamic_binding: "/api/dynamic-connections", model_service: "/api/model-service-connections"};
async function refused(executable, c) {
  const child = spawn(executable, ["--data-dir", c.data], {env: {...process.env, LOCAL_AGENT_SOURCE_HOME: c.home, LOCAL_AGENT_SERVICE_TOKEN: randomUUID(), LOCAL_AGENT_TEST_MEMORY_VAULT: "1", LOCAL_AGENT_TEST_IDLE_AGENTS: "1"}, stdio: ["ignore", "pipe", "pipe"]});
  children.add(child); child.once("exit", () => children.delete(child)); let output = ""; child.stdout.on("data", bytes => {output += bytes;}); child.stderr.resume();
  await Promise.race([once(child, "exit"), new Promise((_, reject) => {const timer = setTimeout(() => reject(Error("reader barrier timeout")), 15000); timer.unref(); child.once("exit", () => clearTimeout(timer));})]);
  assert.equal(output.trim(), ""); assert.notEqual(child.exitCode, 0);
}
try {
  // A synthetic, first-turn Messages request, including Claude's tool schema.
  // Match context_budget.rs exactly, then cross the real loopback HTTP boundary.
  for (const window of [32000, 128000]) {
    const c = await fixture("messages-first-"+window, binary, window);
    const {operation, ...target} = input(c, "model_service");
    const config = (await api(c, "/api/provider-status")).configs.find(row=>row.agentId==="opencode");
    target.agentId = "opencode";
    target.expectedRevision = config.revision;
    const plan = await api(c, "/api/model-services/connection-plan", {...target, storeId:operation.storeId});
    const preview = await api(c, routes.model_service, {...target,operation,approval:plan.approval});
    await api(c, "/api/provider-switches/"+preview.id+"/apply", {});
    const file = path.join(c.home,".config/opencode/opencode.json");
    const client = JSON.parse(fs.readFileSync(file));
    const {baseURL,apiKey} = client.provider[client.model.split("/")[0]].options;
    const url = new URL(baseURL);
    assert.equal(url.protocol,"http:");
    assert.equal(url.hostname,"127.0.0.1");
    assert.equal(url.pathname,"/gateway/"+preview.routing.id+"/v1");
    const original = hash(file), calls = report.simulatedUpstreamCalls;
    const body = {system:"",messages:[{role:"user",content:"OK"}],tools:[{name:"read",input_schema:{type:"object"}}],tool_choice:null};
    body.system = "s".repeat(47014*3-Buffer.byteLength(JSON.stringify(body)));
    const response = await fetch(baseURL+"/messages", {
      method:"POST", headers:{"content-type":"application/json","anthropic-version":"2023-06-01","x-api-key":apiKey},
      body:JSON.stringify({...body,model:"local-agent-default",max_tokens:8192}),
    });
    const result = await response.json();
    if (window === 32000) {
      assert.equal(response.status,400);
      assert.equal(result.error.budget.inputTokens,51988);
      assert.equal(result.error.budget.outputTokens,8192);
      assert.equal(report.simulatedUpstreamCalls,calls);
    } else {
      assert.equal(response.status,200);
      assert.equal(result.content[0].text,"OK");
      assert.equal(report.simulatedUpstreamCalls,calls+1);
    }
    assert.equal(hash(file),original);
    await stop(c.child);
    record("OpenCode Messages 51988 + 8192 first turn via HTTP, window "+window+", status "+response.status);
  }
  {
    const c = await fixture("adapter-projection");
    const inventory = () => api(c, "/api/agents/connections");
    const before = await inventory();
    // Exercise additive migration on an isolated database from before catalog profiles.
    await stop(c.child);
    sql(c, db => db.exec("DROP TABLE model_service_binding_profiles"));
    await boot(c);
    assert.deepEqual(await inventory(), before);
    const narrow = c.service.models[0], large = randomUUID();
    const p = { ...c.provider, id: "custom-" + randomUUID(), name: "Second local target", model: "large", models: ["large"], revision: 0 };
    await api(c, "/api/providers", p, 200, "PUT");
    await api(c, "/api/providers/" + p.id + "/verify", {expectedRevision: 1, model: p.model});
    const model = (m, id, source, size) => ({id, name:m, providerId:source.id, model:source.model, capabilities:{...narrow.capabilities,contextWindow:size}});
    const draft = {id:randomUUID(), revision:0, name:"128K and 32K",defaultModelId:large, models:[model("Large",large,p,128000),model("Local",randomUUID(),c.provider,32000)]};
    c.service=await api(c,"/api/model-services",draft,200,"PUT");
    const planPath="/api/model-services/connection-plan";
    const {operation, ...target}=input(c,"model_service");
    const intent={...target,storeId:operation.storeId};
    const calls=report.simulatedUpstreamCalls;
    const plan=await api(c,planPath,intent);
    assert.equal(plan.capabilities.contextWindow,128000);
    assert.equal(plan.capabilities.maxOutputTokens,8192);
    assert(plan.limitedCatalog);
    assert.deepEqual(plan.verification,[]);
    await api(c,planPath,{...intent,storeId:randomUUID()},409);
    const originalBytes=fs.readFileSync(c.file);
    const approved={...target,operation,approval:plan.approval};
    fs.writeFileSync(c.file,'{"env":{"USER_EDIT":"keep"}}');
    await api(c,routes.model_service,approved,409);
    assert.equal(JSON.parse(fs.readFileSync(c.file)).env.USER_EDIT,"keep");
    assert.equal(bindings(c).gateway_bindings,0);
    fs.writeFileSync(c.file,originalBytes);
    const preview=await api(c,routes.model_service,approved);
    const owned=bindings(c), values=tokenValues(c);
    const pending=await inventory();
    assert(pending.records.some(r=>r.state==="pending" && r.agentId==="claude"));
    assert.deepEqual(await inventory(),pending);
    assert.equal((await api(c,routes.model_service,approved)).id,preview.id);
    const apply="/api/provider-switches/"+preview.id+"/apply";
    assert.equal((await api(c,apply,{})).state,"applied");
    const written=hash(c.file);
    const client=JSON.parse(fs.readFileSync(c.file));
    assert.equal(client.env.CLAUDE_CODE_MAX_CONTEXT_TOKENS,"128000");
    assert.equal(client.env.CLAUDE_CODE_MAX_OUTPUT_TOKENS,"8192");
    assert.equal(client.env.KEEP_ME,"yes");
    const read=await api(c,"/api/model-services");
    assert.equal(read.services.find(s=>s.id===draft.id).revision,1);
    assert.deepEqual(read.services.find(s=>s.id===draft.id).models.map(m=>m.capabilities.contextWindow),[128000,32000]);
    const installed=read.attachments.find(a=>a.bindingId===preview.routing.id);
    assert.equal(installed.directorySyncRequired,false);
    assert.deepEqual(installed.installed.models.map(m=>m.id),[large]);
    const applied=await inventory();
    assert(applied.records.some(r=>r.state==="managed"&&r.source==="service"));
    assert.deepEqual(await inventory(),applied);
    assert.equal((await api(c,apply,{})).state,"applied");
    assert.equal(hash(c.file),written);
    assert.deepEqual(bindings(c),owned);
    assert.deepEqual(tokenValues(c),values);
    assert.equal(report.simulatedUpstreamCalls,calls);
    const restore=await api(c,"/api/provider-switches/"+preview.id+"/restore",{});
    await api(c,"/api/provider-switches/"+restore.id+"/apply",{});
    assert.equal(hash(c.file),c.sourceHash);
    await stop(c.child);
    await boot(c);
    assert.equal(hash(c.file),c.sourceHash);
    assert.deepEqual(tokenValues(c),values);
    assert.deepEqual(bindings(c),owned);
    const reloaded=(await api(c,"/api/model-services")).attachments.find(a=>a.bindingId===preview.routing.id);
    assert.deepEqual(reloaded.installed.models.map(m=>m.id),[large]);
    await stop(c.child);
    record("additive upgrade, scoped 128K Claude menu, stale plan, stable inventory, no duplicate tokens, exact restore and restart");
  }
  {
    // The in-memory vault deliberately loses the backup key on restart.
    // Replay must find the same preview and refuse to write without that key.
    const c=await fixture("adapter-lost-backup-key"), draft=input(c,"model_service");
    const preview=await api(c,routes.model_service,draft);
    const pending=await api(c,"/api/agents/connections");
    const values=tokenValues(c), owned=bindings(c);
    await stop(c.child);
    await boot(c);
    assert.deepEqual(await api(c,"/api/agents/connections"),pending);
    assert.equal((await api(c,routes.model_service,draft)).id,preview.id);
    const refused=await api(c,"/api/provider-switches/"+preview.id+"/apply",{},400);
    assert.equal(refused.code,"credential_not_found");
    assert.equal(hash(c.file),c.sourceHash);
    assert.deepEqual(tokenValues(c),values);
    assert.deepEqual(bindings(c),owned);
    await stop(c.child);
    record("missing backup key after restart preserves pending identity and original configuration");
  }
  for (const purpose of Object.keys(routes)) {
    const c = await fixture(purpose), request = input(c, purpose), nativeBefore = hash(c.file), old = originalMaterial(c), calls = report.simulatedUpstreamCalls;
    const plan = path.join(c.data, "provider-configs", c.identity.operationId + ".sealed");
    if (purpose === "fixed_route") fs.writeFileSync(plan, "retained unknown material", {mode: 0o600});
    else sql(c, db => db.exec(`CREATE TRIGGER fault BEFORE INSERT ON ${purpose === "model_service" ? "model_service_bindings" : "gateway_bindings"} BEGIN SELECT RAISE(IGNORE); END;`));
    assert.equal((await api(c, routes[purpose], request, 503)).code, "local_token_result_unknown");
    const pending = await query(c, c.identity); assert.equal(pending.operation.status, "pending"); assert.equal(pending.operation.request.purpose, purpose); assert.equal(pending.credential.status, "ready"); assert.equal(pending.preview, null);
    const originalReference = pending.operation.credentialRef, savedTokenValues = tokenValues(c);
    assert.equal((await protocol(c)).pending[0].ownerId, c.identity.operationId); assert.equal(pending.credential.receipt.credentialRef, originalReference);
    if (purpose !== "fixed_route") assert.deepEqual(bindings(c), {gateway_bindings: 0, gateway_route_versions: 0, model_service_bindings: 0});
    if (purpose === "fixed_route") fs.unlinkSync(plan); else sql(c, db => db.exec("DROP TRIGGER fault"));
    assert.equal((await api(c, routes[purpose], request, 503)).code, "local_token_result_unknown");
    assert.deepEqual(tokenValues(c), savedTokenValues);
    fs.writeFileSync(c.file, '{"env":{"KEEP_ME":"changed"}}\n');
    assert.equal((await query(c, c.identity)).canContinue, false); await resume(c, c.identity, 409); assert.deepEqual(tokenValues(c), savedTokenValues);
    fs.writeFileSync(c.file, '{"env":{"KEEP_ME":"yes"},"permissions":{"allow":["Read"]}}\n'); assert.equal(hash(c.file), nativeBefore);
    assert.equal((await query(c, c.identity)).canContinue, true);
    const continued = await resume(c, c.identity); assert.equal(continued.operation.status, "committed"); assert.equal(continued.operation.credentialRef, originalReference); assert.equal(continued.preview.id, c.identity.operationId); assert.equal(continued.preview.state, "pending");
    assert.deepEqual(tokenValues(c), savedTokenValues); assert.deepEqual(originalMaterial(c), old); assert.equal(report.simulatedUpstreamCalls, calls); assert.equal(hash(c.file), nativeBefore);
    const replay = await api(c, routes[purpose], request); assert.equal(replay.id, c.identity.operationId);
    assert.equal((await query(c, c.identity)).preview.id, c.identity.operationId);
    assert.equal((await cancel(c, c.identity)).preview.state, "cancelled"); assert.deepEqual(tokenValues(c), savedTokenValues);
    if (purpose !== "fixed_route") {
      const retired = await query(c,c.identity);
      assert.equal(retired.credential.status,"removed");
      assert.equal(retired.preview.state,"cancelled");
      assert.equal(retired.canContinue,false);
      assert.equal((await resume(c,c.identity,409)).code,"local_token_cancelled");
      assert.equal((await api(c,routes[purpose],request,409)).code,"local_token_cancelled");
      assert.equal((await cancel(c,c.identity)).preview.state,"cancelled");
      assert.equal((await api(c,"/api/agents/connections")).records.filter(r=>r.state==="retired").length,1);
      assert.deepEqual(bindings(c),{gateway_bindings:0,gateway_route_versions:0,model_service_bindings:0});
      assert.deepEqual(originalMaterial(c),old);
      assert.equal(sql(c,db=>db.prepare("SELECT json_extract(value,'$.protectedToken') token FROM local_token_owners").get().token),null);
      assert.deepEqual(sql(c,db=>db.prepare("PRAGMA foreign_key_check").all()),[]);
      assert.equal(report.simulatedUpstreamCalls,calls);
    }
    await query(c, {...c.identity, storeId: randomUUID()}, 409); await query(c, {...c.identity, namespaceId: randomUUID()}, 409);
    const unseen = {...c.identity, operationId: randomUUID()};
    await query(c, unseen, 503);
    const stopped = await cancel(c, unseen); assert.deepEqual(stopped.cancellation, {version: 1, identity: unseen});
    assert.deepEqual((await query(c, unseen)).cancellation, stopped.cancellation);
    assert.equal((await resume(c, unseen, 409)).code, "local_token_cancelled");
    assert.equal(hash(c.file), nativeBefore); record(`${purpose}: staged ready credential survives owner/preview failure; ordinary replay does not write, changed source blocks, explicit same-ID continuation preserves token and finds native preview, cancelled native bindings are retired with receipts intact, fixed route credentials are preserved`);
    await stop(c.child);
  }
  {
    const c = await fixture("native-archive");
    const directory = path.join(c.home,".config/opencode");
    fs.mkdirSync(directory,{recursive:true});
    const file = path.join(directory,"opencode.jsonc");
    const old = "local_agent_0123456789abcdef";
    const temp = http.createServer();
    temp.listen(0,"127.0.0.1"); await once(temp,"listening");
    const port = temp.address().port;
    const oldGroup = {name:"Local Agent · Offline Ollama",npm:"@ai-sdk/anthropic",options:{baseURL:"http://127.0.0.1:"+port+"/gateway/"+randomUUID()+"/v1",apiKey:"old-private-sentinel"},models:{"local-agent-default":{name:"original"}}};
    const profiles = {default_agent:"chat",model:"user/test",small_model:"user/test",provider:{[old]:oldGroup,user:{npm:"@ai-sdk/anthropic"}},mcp:{keep:{type:"local",command:["fixture"]}}};
    const comment = "// Keep this line\n";
    fs.writeFileSync(file,comment+JSON.stringify(profiles)+"\n",{mode:0o600});
    const status = async agent => (await api(c,"/api/provider-status")).configs.find(v=>v.agentId===agent);
    const inventory = async () => (await api(c,"/api/agents/connections")).records.filter(v=>v.source==="service").map(v=>v.state).sort();
    const install = async (agentId,action) => {
      const expectedRevision = (await status(agentId)).revision;
      const draft = {...input(c,"model_service"),operation:{...c.identity,operationId:randomUUID()},agentId,expectedRevision};
      const t = await api(c,routes.model_service,draft);
      assert.equal((await api(c,"/api/provider-switches/"+t.id+"/"+action,{})).state,action==="apply"?"applied":"cancelled");
      return t;
    };
    try {
      await install("opencode","apply");
      for(let n=0;n<5;n++) await install("opencode","cancel");
      await install("opencode","apply");
      for(let n=0;n<4;n++) await install("claude","apply");
      const expected=[...Array(2).fill("managed"),...Array(4).fill("archived"),...Array(5).fill("retired")].sort();
      assert.deepEqual(await inventory(),expected);
      assert.equal(bindings(c).gateway_bindings,6);
      const original=fs.readFileSync(file,"utf8");
      const pin=path.join(directory,"agents","chat.md");
      const metadata="---\r\nmode: primary\r\n";
      const modelLine="model: "+old+"/local-agent-default\r\n";
      const body="permission:\r\n  edit: deny\r\n---\r\nPreserve model: prompt text.\r\n";
      fs.mkdirSync(path.dirname(pin),{recursive:true});
      fs.writeFileSync(pin,metadata+modelLine+body,{mode:0o600});
      const doc = JSON.parse(original.slice(comment.length));
      assert.deepEqual(doc.provider[old],oldGroup);
      const archive = "/api/agents/connections";
      const plan = {storeId:c.identity.storeId,expectedRevision:(await status("opencode")).revision};
      const calls=report.simulatedUpstreamCalls;
      await api(c,archive,plan,409);
      temp.close(); await once(temp,"close");
      await api(c,archive,{...plan,storeId:randomUUID()},409);
      await api(c,archive,{...plan,expectedRevision:"stale"},409);
      const preview = await api(c,archive,plan);
      assert.equal(preview.id,(await api(c,archive,plan)).id);
      assert(!JSON.stringify(preview).includes("old-private-sentinel"));
      assert.equal(preview.removedProviderGroups,1);
      assert.match(preview.targetName,/agents\/chat\.md.*跟随 OpenCode 当前默认模型/);
      assert.equal(fs.readFileSync(pin,"utf8"),metadata+modelLine+body);
      assert.equal(fs.readFileSync(file,"utf8"),original);
      const guard = path.join(directory,"agents","pinned.md");
      fs.mkdirSync(path.dirname(guard),{recursive:true});
      fs.writeFileSync(guard,"---\nmodel: "+old+"/local-agent-default\n---\n");
      await api(c,"/api/provider-switches/"+preview.id+"/apply",{},409);
      assert.equal(fs.readFileSync(file,"utf8"),original);
      fs.unlinkSync(guard);
      assert.equal(fs.readFileSync(pin,"utf8"),metadata+modelLine+body);
      fs.appendFileSync(pin,"extra");
      await api(c,"/api/provider-switches/"+preview.id+"/apply",{},409);
      assert.equal(fs.readFileSync(file,"utf8"),original);
      assert.equal(fs.readFileSync(pin,"utf8"),metadata+modelLine+body+"extra");
      await api(c,"/api/provider-switches/"+preview.id+"/cancel",{});
      fs.writeFileSync(pin,metadata+modelLine+body);
      const confirmed = await api(c,archive,plan);
      await api(c,"/api/provider-switches/"+confirmed.id+"/apply",{});
      assert.equal(fs.readFileSync(pin,"utf8"),metadata+body);
      const after = fs.readFileSync(file,"utf8");
      assert(after.startsWith(comment));
      assert(!after.includes("old-private-sentinel"));
      delete doc.provider[old];
      assert.deepEqual(JSON.parse(after.slice(comment.length)),doc);
      await api(c,archive,{...plan,expectedRevision:(await status("opencode")).revision},409);
      const undo = await api(c,"/api/provider-switches/"+confirmed.id+"/restore",{});
      await api(c,"/api/provider-switches/"+undo.id+"/apply",{});
      assert.equal(fs.readFileSync(file,"utf8"),original);
      assert.equal(fs.readFileSync(pin,"utf8"),metadata+modelLine+body);
      assert.deepEqual(await inventory(),expected);
      assert.deepEqual(sql(c,db=>db.prepare("PRAGMA foreign_key_check").all()),[]);
      assert.equal(report.simulatedUpstreamCalls,calls);
      record("11 bindings: two current, four archived, five retired. Archive rejects busy port, stale scope and changed overrides, preserves custom models and MCP, default agent inherits only upon approval, restores JSONC and Markdown byte-for-byte");
    } finally {
      if(temp.listening)temp.close();
      await stop(c.child);
    }
  }
  {
    const c = await fixture("retire-crash");
    const inputDraft = input(c,"model_service");
    const preview = await api(c,routes.model_service,inputDraft);
    const op = c.identity.operationId;
    const inventory = async () => (await api(c,"/api/agents/connections")).records.find(r=>r.source==="service").state;
    assert.equal(await inventory(),"pending");
    const after = () => sql(c,db=>db.prepare("SELECT cleaned FROM gateway_binding_retirements WHERE binding=?").get(op)?.cleaned);
    const original = fs.readFileSync(c.file);
    const count = bindings(c);
    fs.writeFileSync(c.file,JSON.stringify({env:{ANTHROPIC_BASE_URL:preview.routing.localEndpoint}}));
    await api(c,"/api/provider-switches/"+op+"/cancel",{});
    assert.deepEqual(bindings(c),count);
    assert.equal(after(),undefined);
    fs.writeFileSync(c.file,"{");
    await cancel(c,c.identity);
    assert.equal(await inventory(),"needsReview");
    assert.deepEqual(bindings(c),count);
    fs.writeFileSync(c.file,original);
    sql(c,db=>db.exec("CREATE TRIGGER retire_fault BEFORE DELETE ON gateway_route_versions BEGIN SELECT RAISE(IGNORE); END;"));
    await cancel(c,c.identity);
    assert.equal(await inventory(),"cleanupPending");
    assert.deepEqual(bindings(c),count);
    assert.equal(after(),undefined);
    assert.equal((await query(c,c.identity)).credential.status,"ready");
    sql(c,db=>db.exec("DROP TRIGGER retire_fault; CREATE TRIGGER after_delete BEFORE UPDATE ON gateway_binding_retirements BEGIN SELECT RAISE(IGNORE); END;"));
    await cancel(c,c.identity);
    assert.equal(after(),0);
    assert.equal(bindings(c).gateway_bindings,0);
    assert.equal((await resume(c,c.identity,409)).code,"local_token_cancelled");
    sql(c,db=>db.exec("DROP TRIGGER after_delete"));
    await cancel(c,c.identity);
    assert.equal(after(),1);
    assert.equal(await inventory(),"retired");
    await stop(c.child); await boot(c);
    assert.equal(await inventory(),"retired");
    assert.equal((await query(c,c.identity)).credential.status,"removed");
    assert.equal((await api(c,routes.model_service,inputDraft,409)).code,"local_token_cancelled");
    assert.deepEqual(fs.readFileSync(c.file),original);
    assert.deepEqual(sql(c,db=>db.prepare("PRAGMA foreign_key_check").all()),[]);
    await stop(c.child);
    record("retirement protects current and unreadable configs, rolls back interrupted SQL, retries post-vault failure and fences replay after restart");
  }
  const c = await fixture("before-external-write"), request = input(c, "dynamic_binding");
  const providerBytes = sql(c, db => db.prepare("SELECT value FROM providers WHERE id=?").get(c.provider.id).value);
  sql(c, db => db.exec("CREATE TRIGGER fault AFTER INSERT ON local_token_owners BEGIN UPDATE providers SET value=json_set(value,'$.name','source changed after intent') WHERE id=json_extract(NEW.value,'$.operation.request.provider.id');END;"));
  await api(c, routes.dynamic_binding, request, 409); assert.equal(tokenValues(c).length, 0);
  assert.equal((await query(c, c.identity)).credential, null); const nativeHash = hash(c.file);
  await stop(c.child); await boot(c); assert.equal((await query(c, c.identity)).operation.ownerId, c.identity.operationId);
  sql(c, db => {db.exec("DROP TRIGGER fault"); db.prepare("UPDATE providers SET value=? WHERE id=?").run(providerBytes, c.provider.id);}); assert.equal((await resume(c, c.identity)).preview.id, c.identity.operationId); assert.equal(hash(c.file), nativeHash);
  record("actual process restart before target credential creation preserves intent and continues only on explicit original-ID request");
  const beforeAuth = tokenValues(c); await api(c, "/api/local-tokens/protocol", undefined, 401, "GET", {Origin: "https://foreign.invalid"}); await api(c, "/api/local-tokens/query", c.identity, 401, "POST", {Authorization: "Bearer invalid"}); assert.deepEqual(tokenValues(c), beforeAuth);
  record("actual management Origin and token checks reject before local-token changes"); await stop(c.child);

  if (process.env.LOCAL_TOKEN_ADAPTER_BASELINE) {
    const legacy = path.resolve(process.env.LOCAL_TOKEN_ADAPTER_BASELINE);
    assert.notEqual(hash(legacy), report.binarySha256, "old and new binaries must differ");
    report.adapterBaselineSha256 = hash(legacy);
    for (const state of ["pending", "applied"]) {
      const c = await fixture("baseline-"+state, legacy);
      const draft = input(c, "model_service");
      const preview = await api(c, routes.model_service, draft);
      if (state === "applied") await api(c, "/api/provider-switches/"+preview.id+"/apply", {});
      const original = hash(c.file), count = bindings(c), keys = tokenValues(c);
      const calls = report.simulatedUpstreamCalls;
      await stop(c.child);
      let last;
      for (let restart = 0; restart < 2; restart++) {
        await boot(c);
        const current = await api(c, "/api/agents/connections");
        assert.deepEqual(current.incompleteSources, []);
        assert.equal(current.total, new Set(current.records.map(r=>r.key)).size);
        if (last) assert.deepEqual(current, last);
        last = current;
        const receipt = await api(c, routes.model_service, draft);
        assert.equal(receipt.id, preview.id);
        assert.equal(receipt.state, state);
        assert.equal(receipt.routing.id, preview.routing.id);
        assert.deepEqual(bindings(c), count);
        assert.deepEqual(tokenValues(c), keys);
        assert.equal(hash(c.file), original);
        assert.equal(report.simulatedUpstreamCalls, calls);
        await stop(c.child);
      }
      record("actual pre-Adapter "+state+" service survives two starts, same operation, route, keys and file");
    }
  }
  if (previous) {
    const old = await boot(context("actual-schema13"), previous);
    assert.equal(sql(old, db => db.prepare("PRAGMA user_version").get().user_version), 13);
    const snapshot = await api(old, "/api/snapshot"), storeId = snapshot.settingsWriteProtocol.storeId;
    const scope = await api(old, `/api/provider-credentials/v3/protocol?storeId=${storeId}`);
    await api(old, "/api/provider-credentials/v3", {storeId, namespaceId: scope.namespaceId, operationId: randomUUID(), label: "Old owned fixture", secret: "offline-schema13-fixture"});
    const ip = await api(old, "/api/provider-imports/protocol"), candidate = (await api(old, "/api/provider-imports")).find(v => v.agentId === "codex" && v.canImport); assert(candidate);
    await api(old, "/api/provider-imports", {candidateId: candidate.id, expectedRevision: candidate.revision, model: "fixture", operation: {storeId, namespaceId: scope.namespaceId, operationId: randomUUID(), expectedSequence: ip.sequence}});
    const original = originalMaterial(old); await refused(binary, old); assert(!fs.existsSync(path.join(old.data, "local-agent.pre-local-token-v13.sqlite3"))); await stop(old.child);
    await boot(old); const upgraded = await protocol(old); assert.equal(upgraded.storeId, storeId); assert.equal(upgraded.namespaceId, scope.namespaceId); assert.deepEqual(originalMaterial(old), original);
    const backupPath = path.join(old.data, "local-agent.pre-local-token-v13.sqlite3"), backup = new DatabaseSync(backupPath, {readOnly: true});
    try {assert.equal(backup.prepare("PRAGMA user_version").get().user_version, 13); assert.equal(backup.prepare("PRAGMA quick_check").get().quick_check, "ok"); for (const [table, rows] of Object.entries(original)) assert.deepEqual(backup.prepare(`SELECT * FROM ${table} ORDER BY rowid`).all(), rows);} finally {backup.close();}
    assert.equal(fs.statSync(backupPath).mode & 0o777, 0o600); const saved = hash(backupPath); await refused(previous, old); await stop(old.child); await refused(previous, old); assert.equal(hash(backupPath), saved);
    report.actualSchema13Upgrade = {previousBinarySha256: hash(previous), targetSchema: 16, originalMaterialUnchanged: true, privateBackupUnchanged: true, oldWriterRefused: true};
    record("actual signed schema-13 upgrade preserves API-key/native-import/provider bytes and source IDs with a private consistent backup; live ownership and old schema reader barriers are enforced");
  }
  assert.equal(hash(binary), report.binarySha256); report.passed = true;
} finally {
  for (const child of [...children]) await stop(child); await new Promise(resolve => upstream.close(resolve));
  assert.equal(children.size, 0); report.allOwnedProcessesExited = true; fs.rmSync(root, {recursive: true, force: true}); report.temporaryRootRemoved = !fs.existsSync(root);
  if (process.env.LOCAL_TOKEN_REPORT) fs.writeFileSync(path.resolve(process.env.LOCAL_TOKEN_REPORT), JSON.stringify(report, null, 2) + "\n");
  console.log(JSON.stringify(report, null, 2));
}
