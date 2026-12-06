import assert from "node:assert/strict";
import { test } from "node:test";
import {
  collectionHash,
  createHistory,
  initialNavigation,
  isDetailRoute,
  navigateState,
  normalizeHash,
  pushHistory,
  replaceHistory,
  sectionForPage,
  stepHistoryEntry,
} from "../src/app/router.ts";

test("single-stack navigation tracks collection queries and clears detail titles on collection views", () => {
  let state = initialNavigation("#/requests?range=7");
  state = navigateState(state, "#/requests?range=7", { page: "requests" });
  assert.equal(collectionHash(state, "requests", "tab=calls"), "#/requests?range=7");
  assert.equal(collectionHash(state, "providers", "tab=models"), "#/providers?tab=models");

  state = navigateState(
    state,
    "#/requests/req-1?range=7",
    { page: "requests", objectId: "req-1" },
    "#req-1",
  );
  assert.equal(state.resourceTitle, "#req-1");
  assert.equal(isDetailRoute({ page: "requests", objectId: "req-1" }), true);
  assert.equal(collectionHash(state, "requests", "tab=calls"), "#/requests?range=7");

  state = navigateState(state, "#/sessions", { page: "sessions" });
  assert.equal(state.resourceTitle, undefined);
});

test("sectionForPage maps sub-pages to their unified sidebar sections", () => {
  assert.equal(sectionForPage("mcp"), "requests");
  assert.equal(sectionForPage("lan-gateway"), "model-services");
  assert.equal(sectionForPage("iam"), "settings");
  assert.equal(sectionForPage("providers"), "providers");
});

test("history stack supports push, replace, back, forward, and branch truncation", () => {
  let history = createHistory("#/overview");
  history = pushHistory(history, "#/agents");
  history = pushHistory(history, "#/agents/claude");
  assert.deepEqual(history.entries, ["#/overview", "#/agents", "#/agents/claude"]);
  assert.equal(history.index, 2);

  let step = stepHistoryEntry(history, -1);
  assert.equal(step.target, "#/agents");
  history = step.history;

  history = pushHistory(history, "#/models");
  assert.deepEqual(history.entries, ["#/overview", "#/agents", "#/models"]);
  assert.equal(history.index, 2);

  history = replaceHistory(history, "#/models?tab=connections");
  assert.equal(history.entries[2], "#/models?tab=connections");

  step = stepHistoryEntry(history, 1);
  assert.equal(step.target, undefined);
  assert.equal(normalizeHash("/gateway"), "#/gateway");
});
