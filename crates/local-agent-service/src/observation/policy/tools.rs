//! Only a self-contained client tool exchange can cross model boundaries.
//! The gateway never invokes a tool. It forwards complete history and checks
//! the replacement model's calls before releasing any of its response.
use crate::gateway::{
    protocol::Answer,
    stream::{Decoder, Delta},
};
use axum::{
    body::Body,
    http::{HeaderValue, StatusCode},
    response::Response,
};
use local_agent_core::providers::files::hash;
use serde_json::Value;
use std::collections::{BTreeMap, HashSet};

#[derive(Clone, Default)]
pub(in crate::observation) struct ToolHistory {
    pub(super) batches: Vec<String>,
    ids: HashSet<String>,
    actions: HashSet<String>,
}

fn action(name: &str, mut args: Value) -> Option<String> {
    if name.is_empty() || !args.is_object() {
        return None;
    }
    args.sort_all_objects();
    Some(hash(&serde_json::to_vec(&(name, args)).ok()?))
}

impl ToolHistory {
    pub(in crate::observation) fn parse(input: &Value) -> Option<Self> {
        let messages = input["messages"].as_array()?;
        let start = messages.iter().rposition(|m| {
            m["role"] == "user"
                && !m["content"]
                    .as_array()
                    .is_some_and(|a| a.iter().any(|p| p["type"] == "tool_result"))
        })?;
        let mut history = Self::default();
        let mut pending = BTreeMap::new();
        let mut batch = BTreeMap::new();
        for message in &messages[start + 1..] {
            if message["role"] == "system" {
                continue;
            }
            for p in message["content"].as_array()? {
                match (message["role"].as_str()?, p["type"].as_str()?) {
                    ("assistant", "tool_use") => {
                        let id = p["id"].as_str()?;
                        if id.is_empty()
                            || !batch.is_empty()
                            || !history.ids.insert(hash(id.as_bytes()))
                        {
                            return None;
                        }
                        let key = action(p["name"].as_str()?, p["input"].clone())?;
                        pending.insert(id, key.clone());
                        history.actions.insert(key);
                    }
                    ("user", "tool_result") => {
                        let id = p["tool_use_id"].as_str()?;
                        let call = pending.remove(id)?;
                        // Claude moves cache_control to the newest result every
                        // step. Transport hints are not part of call identity.
                        let result = (&p["content"], p["is_error"].as_bool().unwrap_or(false));
                        batch.insert(id, (call, hash(&serde_json::to_vec(&result).ok()?)));
                        if pending.is_empty() {
                            history
                                .batches
                                .push(hash(&serde_json::to_vec(&batch).ok()?));
                            batch.clear();
                        }
                    }
                    ("assistant" | "user", "text") => (),
                    _ => return None,
                }
            }
        }
        (pending.is_empty() && !history.batches.is_empty()).then_some(history)
    }

    fn allows(&self, calls: impl IntoIterator<Item = Call>) -> bool {
        let mut ids = HashSet::new();
        let mut actions = HashSet::new();
        for Call { id, name, args } in calls {
            let Some(input) = serde_json::from_str(if args.is_empty() { "{}" } else { &args }).ok()
            else {
                return false;
            };
            let Some(key) = action(&name, input) else {
                return false;
            };
            if id.is_empty()
                || self.ids.contains(&hash(id.as_bytes()))
                || !ids.insert(id)
                || self.actions.contains(&key)
                || !actions.insert(key)
            {
                return false;
            }
        }
        true
    }
    fn answer(&self, answer: &Answer) -> bool {
        self.allows(answer.tools.iter().map(|v| {
            Call {
                id: v["id"].as_str().unwrap_or_default().into(),
                name: v["function"]["name"].as_str().unwrap_or_default().into(),
                args: v["function"]["arguments"]
                    .as_str()
                    .unwrap_or_default()
                    .into(),
            }
        }))
    }
    fn check(&self, raw: &[u8], protocol: &str, stream: bool) -> Result<bool, &'static str> {
        if !stream {
            let value = serde_json::from_slice(raw).map_err(|_| "invalid reply")?;
            return Ok(self.answer(&Answer::parse(protocol, &value)?));
        }
        let mut decoder = Decoder::new(protocol);
        let mut calls = BTreeMap::<usize, Call>::new();
        let mut complete = false;
        let mut inspect = |d| {
            match d {
                Delta::Tool(index, id, name, args) => {
                    let call = calls.entry(index).or_default();
                    if let Some(id) = id {
                        call.id = id
                    }
                    if let Some(name) = name {
                        call.name = name
                    }
                    call.args.push_str(&args);
                }
                Delta::ToolDone(index, args) => calls.entry(index).or_default().args = args,
                Delta::Snapshot(answer) if !self.answer(&answer) => return Err("replayed tool"),
                Delta::End => complete = true,
                _ => (),
            }
            Ok(())
        };
        decoder.feed_each(raw, &mut inspect)?;
        for delta in decoder.end()? {
            inspect(delta)?;
        }
        if !complete {
            return Err("truncated stream");
        }
        Ok(self.allows(calls.into_values()))
    }

    // Only a model handoff buffers the answer. A split tool call can finish
    // after arbitrary text deltas, so checking the SSE prelude alone is unsafe.
    pub(super) async fn protect(
        &self,
        response: Response,
        protocol: &str,
        stream: bool,
    ) -> Result<Response, Response> {
        let (parts, body) = response.into_parts();
        let failed = || {
            crate::observation::proxy::uncertain_response(
                "无法核对备用模型的完整工具输出，已停止重试",
            )
        };
        let raw = axum::body::to_bytes(body, 8 * 1024 * 1024)
            .await
            .map_err(|_| failed())?;
        match self.check(&raw, protocol, stream) {
            Ok(true) => Ok(Response::from_parts(parts, Body::from(raw))),
            Ok(false) | Err("replayed tool") => Ok(conflict(
                "备用模型请求重复执行已完成的工具，已拦截。请核对结果后开始新轮次。",
            )),
            Err(_) => Err(failed()),
        }
    }
}

#[derive(Default)]
struct Call {
    id: String,
    name: String,
    args: String,
}

pub(super) fn conflict(message: &str) -> Response {
    let mut response = super::rejection(StatusCode::CONFLICT, message);
    response
        .headers_mut()
        .insert("x-should-retry", HeaderValue::from_static("false"));
    response
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn history() -> Value {
        json!({"messages":[
            {"role":"user","content":"start"},
            {"role":"assistant","content":[
                {"type":"tool_use","id":"one","name":"write","input":{"path":"file","value":1}},
                {"type":"tool_use","id":"two","name":"read","input":{}}]},
            {"role":"user","content":[
                {"type":"tool_result","tool_use_id":"two","content":"success"},
                {"type":"tool_result","tool_use_id":"one","content":"ok"}]}
        ]})
    }
    #[test]
    fn parallel_results_must_be_complete_and_unique() {
        let mut body = history();
        let proof = ToolHistory::parse(&body).unwrap();
        assert_eq!(proof.batches.len(), 1);
        body["messages"][2]["content"][0]["cache_control"] = json!({"type":"ephemeral"});
        assert_eq!(ToolHistory::parse(&body).unwrap().batches, proof.batches);
        body["messages"][2]["content"]
            .as_array_mut()
            .unwrap()
            .reverse();
        assert_eq!(ToolHistory::parse(&body).unwrap().batches, proof.batches);
        for id in ["missing", "two", ""] {
            body["messages"][2]["content"][0]["tool_use_id"] = json!(id);
            assert!(ToolHistory::parse(&body).is_none());
        }
        body["messages"][2]["content"]
            .as_array_mut()
            .unwrap()
            .remove(0);
        assert!(ToolHistory::parse(&body).is_none());
    }

    #[test]
    fn handoff_rejects_reused_ids_and_reissued_calls_even_with_reordered_keys() {
        let proof = ToolHistory::parse(&history()).unwrap();
        let packet = |id: &str, value: u32| {
            json!({"type":"message","stop_reason":"tool_use","content":[
            {"type":"tool_use","id":id,"name":"write","input":{"value":value,"path":"file"}}]})
        };
        for (id, value, ok) in [("one", 2, false), ("three", 1, false), ("three", 2, true)] {
            assert_eq!(
                proof.check(packet(id, value).to_string().as_bytes(), "messages", false),
                Ok(ok)
            );
        }
    }

    #[test]
    fn streamed_replacement_checks_the_entire_answer_including_fragmented_calls() {
        let proof = ToolHistory::parse(&history()).unwrap();
        let sse = |value: u32| {
            let mut data = String::new();
            for delta in [
                json!({"content":"Here is the result."}),
                json!({"tool_calls":[{"index":0,"type":"function","id":"new","function":{"name":"write","arguments":"{\"path\":\"file\","}}]}),
                json!({"tool_calls":[{"index":0,"function":{"arguments":format!("\"value\":{value}}}")}}]}),
            ] {
                data.push_str(&format!(
                    "data: {}\n\n",
                    json!({"choices":[{"index":0,"delta":delta}]})
                ));
            }
            data
        };
        assert!(
            proof
                .check(sse(1).as_bytes(), "chat-completions", true)
                .is_err()
        );
        for (value, ok) in [(1, false), (2, true)] {
            let raw = sse(value) + "data: [DONE]\n\n";
            assert_eq!(
                proof.check(raw.as_bytes(), "chat-completions", true),
                Ok(ok)
            );
        }
    }
}
