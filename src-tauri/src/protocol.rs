use serde_json::{json, Value};

pub fn anthropic_req_to_openai(req: &Value, model: &str) -> Value {
    let mut messages = Vec::new();
    if let Some(sys) = req.get("system") {
        match sys {
            Value::String(s) => messages.push(json!({"role": "system", "content": s})),
            Value::Array(arr) => {
                let text: Vec<&str> = arr.iter().filter_map(|b| b.get("text").and_then(|t| t.as_str())).collect();
                if !text.is_empty() {
                    messages.push(json!({"role": "system", "content": text.join("\n")}));
                }
            }
            _ => {}
        }
    }
    if let Some(msgs) = req.get("messages").and_then(|m| m.as_array()) {
        for m in msgs {
            let role = m.get("role").and_then(|r| r.as_str()).unwrap_or("user");
            match m.get("content") {
                Some(Value::String(s)) => messages.push(json!({"role": role, "content": s})),
                Some(Value::Array(blocks)) => {
                    let mut text_parts = Vec::new();
                    let mut tool_calls = Vec::new();
                    for b in blocks {
                        match b.get("type").and_then(|t| t.as_str()) {
                            Some("text") => {
                                if let Some(t) = b.get("text").and_then(|v| v.as_str()) {
                                    text_parts.push(t.to_string());
                                }
                            }
                            Some("tool_use") => {
                                tool_calls.push(json!({
                                    "id": b.get("id").cloned().unwrap_or(json!("call_1")),
                                    "type": "function",
                                    "function": {
                                        "name": b.get("name").cloned().unwrap_or(json!("tool")),
                                        "arguments": b.get("input").cloned().unwrap_or(json!({})).to_string()
                                    }
                                }));
                            }
                            Some("tool_result") => {
                                let content = match b.get("content") {
                                    Some(Value::String(s)) => s.clone(),
                                    Some(v) => v.to_string(),
                                    None => String::new(),
                                };
                                messages.push(json!({
                                    "role": "tool",
                                    "tool_call_id": b.get("tool_use_id").cloned().unwrap_or(json!("call_1")),
                                    "content": content,
                                }));
                            }
                            _ => {}
                        }
                    }
                    if !text_parts.is_empty() || !tool_calls.is_empty() {
                        let mut msg = json!({
                            "role": role,
                            "content": if text_parts.is_empty() { Value::Null } else { json!(text_parts.join("\n")) }
                        });
                        if !tool_calls.is_empty() {
                            msg["tool_calls"] = json!(tool_calls);
                        }
                        messages.push(msg);
                    }
                }
                _ => messages.push(json!({"role": role, "content": ""})),
            }
        }
    }
    let mut out = json!({
        "model": model,
        "messages": messages,
        "max_tokens": req.get("max_tokens").cloned().unwrap_or(json!(4096)),
        "stream": req.get("stream").cloned().unwrap_or(json!(false)),
    });
    for k in ["temperature", "top_p", "stop_sequences"] {
        if let Some(v) = req.get(k) {
            let target = if k == "stop_sequences" { "stop" } else { k };
            out[target] = v.clone();
        }
    }
    if let Some(tools) = req.get("tools").and_then(|t| t.as_array()) {
        let converted: Vec<Value> = tools
            .iter()
            .map(|t| {
                json!({
                    "type": "function",
                    "function": {
                        "name": t.get("name").cloned().unwrap_or(json!("tool")),
                        "description": t.get("description").cloned().unwrap_or(json!("")),
                        "parameters": t.get("input_schema").cloned().unwrap_or(json!({"type":"object","properties":{}}))
                    }
                })
            })
            .collect();
        if !converted.is_empty() {
            out["tools"] = json!(converted);
        }
    }
    out
}

pub fn openai_req_to_anthropic(req: &Value, model: &str) -> Value {
    let mut system = String::new();
    let mut messages = Vec::new();
    if let Some(msgs) = req.get("messages").and_then(|m| m.as_array()) {
        for m in msgs {
            let role = m.get("role").and_then(|r| r.as_str()).unwrap_or("user");
            if role == "system" {
                if let Some(s) = m.get("content").and_then(|c| c.as_str()) {
                    system.push_str(s);
                    system.push('\n');
                }
                continue;
            }
            let mut blocks = Vec::new();
            if let Some(s) = m.get("content").and_then(|c| c.as_str()) {
                if !s.is_empty() {
                    blocks.push(json!({"type": "text", "text": s}));
                }
            } else if let Some(arr) = m.get("content").and_then(|c| c.as_array()) {
                for p in arr {
                    if p.get("type").and_then(|t| t.as_str()) == Some("text") {
                        blocks.push(json!({"type": "text", "text": p.get("text").cloned().unwrap_or(json!(""))}));
                    }
                }
            }
            if role == "assistant" {
                if let Some(tcs) = m.get("tool_calls").and_then(|t| t.as_array()) {
                    for tc in tcs {
                        let input = tc
                            .get("function")
                            .and_then(|f| f.get("arguments"))
                            .and_then(|a| a.as_str())
                            .and_then(|s| serde_json::from_str::<Value>(s).ok())
                            .unwrap_or(json!({}));
                        blocks.push(json!({
                            "type": "tool_use",
                            "id": tc.get("id").cloned().unwrap_or(json!("toolu_1")),
                            "name": tc.get("function").and_then(|f| f.get("name")).cloned().unwrap_or(json!("tool")),
                            "input": input,
                        }));
                    }
                }
            }
            if role == "tool" {
                blocks.push(json!({
                    "type": "tool_result",
                    "tool_use_id": m.get("tool_call_id").cloned().unwrap_or(json!("toolu_1")),
                    "content": m.get("content").cloned().unwrap_or(json!("")),
                }));
            }
            let r = if role == "assistant" { "assistant" } else { "user" };
            if !blocks.is_empty() {
                messages.push(json!({"role": r, "content": blocks}));
            }
        }
    }
    let mut out = json!({
        "model": model,
        "messages": messages,
        "max_tokens": req.get("max_tokens").cloned().unwrap_or(json!(4096)),
        "stream": req.get("stream").cloned().unwrap_or(json!(false)),
    });
    if !system.trim().is_empty() {
        out["system"] = json!(system.trim());
    }
    if let Some(tools) = req.get("tools").and_then(|t| t.as_array()) {
        let converted: Vec<Value> = tools
            .iter()
            .filter_map(|t| {
                let f = t.get("function")?;
                Some(json!({
                    "name": f.get("name").cloned().unwrap_or(json!("tool")),
                    "description": f.get("description").cloned().unwrap_or(json!("")),
                    "input_schema": f.get("parameters").cloned().unwrap_or(json!({"type":"object","properties":{}}))
                }))
            })
            .collect();
        if !converted.is_empty() {
            out["tools"] = json!(converted);
        }
    }
    out
}

pub fn openai_resp_to_anthropic(resp: &Value) -> Value {
    let choice = resp.get("choices").and_then(|c| c.as_array()).and_then(|a| a.first());
    let msg = choice.and_then(|c| c.get("message"));
    let mut content = Vec::new();
    if let Some(text) = msg.and_then(|m| m.get("content")).and_then(|c| c.as_str()) {
        if !text.is_empty() {
            content.push(json!({"type": "text", "text": text}));
        }
    }
    let mut has_tool = false;
    if let Some(tcs) = msg.and_then(|m| m.get("tool_calls")).and_then(|t| t.as_array()) {
        for tc in tcs {
            has_tool = true;
            let input = tc
                .get("function")
                .and_then(|f| f.get("arguments"))
                .and_then(|a| a.as_str())
                .and_then(|s| serde_json::from_str::<Value>(s).ok())
                .unwrap_or(json!({}));
            content.push(json!({
                "type": "tool_use",
                "id": tc.get("id").cloned().unwrap_or(json!("toolu_1")),
                "name": tc.get("function").and_then(|f| f.get("name")).cloned().unwrap_or(json!("tool")),
                "input": input,
            }));
        }
    }
    let finish = choice.and_then(|c| c.get("finish_reason")).and_then(|f| f.as_str()).unwrap_or("stop");
    let stop_reason = if has_tool { "tool_use" } else if finish == "length" { "max_tokens" } else { "end_turn" };
    let usage = resp.get("usage");
    json!({
        "id": resp.get("id").cloned().unwrap_or(json!(format!("msg_{}", uuid::Uuid::new_v4().simple()))),
        "type": "message",
        "role": "assistant",
        "model": resp.get("model").cloned().unwrap_or(json!("")),
        "content": content,
        "stop_reason": stop_reason,
        "stop_sequence": null,
        "usage": {
            "input_tokens": usage.and_then(|u| u.get("prompt_tokens")).cloned().unwrap_or(json!(0)),
            "output_tokens": usage.and_then(|u| u.get("completion_tokens")).cloned().unwrap_or(json!(0)),
        }
    })
}

pub fn anthropic_resp_to_openai(resp: &Value) -> Value {
    let mut text = String::new();
    let mut tool_calls = Vec::new();
    if let Some(blocks) = resp.get("content").and_then(|c| c.as_array()) {
        for b in blocks {
            match b.get("type").and_then(|t| t.as_str()) {
                Some("text") => text.push_str(b.get("text").and_then(|v| v.as_str()).unwrap_or("")),
                Some("tool_use") => {
                    let args = b.get("input").cloned().unwrap_or(json!({})).to_string();
                    tool_calls.push(json!({
                        "id": b.get("id").cloned().unwrap_or(json!("call_1")),
                        "type": "function",
                        "function": {
                            "name": b.get("name").cloned().unwrap_or(json!("tool")),
                            "arguments": args,
                        }
                    }));
                }
                _ => {}
            }
        }
    }
    let stop = resp.get("stop_reason").and_then(|s| s.as_str()).unwrap_or("end_turn");
    let finish = match stop {
        "tool_use" => "tool_calls",
        "max_tokens" => "length",
        _ => "stop",
    };
    let usage = resp.get("usage");
    let prompt = usage.and_then(|u| u.get("input_tokens")).and_then(|v| v.as_i64()).unwrap_or(0);
    let completion = usage.and_then(|u| u.get("output_tokens")).and_then(|v| v.as_i64()).unwrap_or(0);
    let mut msg = json!({"role": "assistant", "content": if text.is_empty() { Value::Null } else { json!(text) }});
    if !tool_calls.is_empty() {
        msg["tool_calls"] = json!(tool_calls);
    }
    json!({
        "id": resp.get("id").cloned().unwrap_or(json!("chatcmpl-1")),
        "object": "chat.completion",
        "created": chrono::Utc::now().timestamp(),
        "model": resp.get("model").cloned().unwrap_or(json!("")),
        "choices": [{"index": 0, "message": msg, "finish_reason": finish}],
        "usage": {
            "prompt_tokens": prompt,
            "completion_tokens": completion,
            "total_tokens": prompt + completion,
        }
    })
}

pub fn extract_usage(resp: &Value) -> (i64, i64) {
    let u = resp.get("usage");
    let p = u
        .and_then(|u| u.get("prompt_tokens").or_else(|| u.get("input_tokens")))
        .and_then(|v| v.as_i64())
        .unwrap_or(0);
    let c = u
        .and_then(|u| u.get("completion_tokens").or_else(|| u.get("output_tokens")))
        .and_then(|v| v.as_i64())
        .unwrap_or(0);
    (p, c)
}

pub struct OpenAIToAnthropicStream {
    started: bool,
    block_kind: Option<&'static str>,
    block_index: usize,
    finished: bool,
}

impl OpenAIToAnthropicStream {
    pub fn new() -> Self {
        Self { started: false, block_kind: None, block_index: 0, finished: false }
    }

    fn close_block(&mut self, out: &mut String) {
        if self.block_kind.is_some() {
            out.push_str(&sse_event("content_block_stop", json!({"type": "content_block_stop", "index": self.block_index})));
            self.block_kind = None;
            self.block_index += 1;
        }
    }

    pub fn push_line(&mut self, line: &str) -> String {
        let trimmed = line.trim();
        if !trimmed.starts_with("data:") {
            return String::new();
        }
        let data = trimmed[5..].trim();
        if data == "[DONE]" {
            return self.finish_events();
        }
        let Ok(val) = serde_json::from_str::<Value>(data) else {
            return String::new();
        };
        let mut out = String::new();
        if !self.started {
            self.started = true;
            let id = val.get("id").and_then(|v| v.as_str()).unwrap_or("msg_1");
            let model = val.get("model").and_then(|v| v.as_str()).unwrap_or("");
            let input_tokens = val.get("usage").and_then(|u| u.get("prompt_tokens")).cloned().unwrap_or(json!(0));
            out.push_str(&sse_event("message_start", json!({
                "type": "message_start",
                "message": {
                    "id": id, "type": "message", "role": "assistant", "model": model,
                    "content": [], "stop_reason": null, "stop_sequence": null,
                    "usage": {"input_tokens": input_tokens, "output_tokens": 0}
                }
            })));
        }
        if let Some(choice) = val.get("choices").and_then(|c| c.as_array()).and_then(|a| a.first()) {
            if let Some(delta) = choice.get("delta") {
                if let Some(text) = delta.get("content").and_then(|c| c.as_str()) {
                    if !text.is_empty() {
                        if self.block_kind != Some("text") {
                            self.close_block(&mut out);
                            self.block_kind = Some("text");
                            out.push_str(&sse_event("content_block_start", json!({
                                "type": "content_block_start", "index": self.block_index,
                                "content_block": {"type": "text", "text": ""}
                            })));
                        }
                        out.push_str(&sse_event("content_block_delta", json!({
                            "type": "content_block_delta", "index": self.block_index,
                            "delta": {"type": "text_delta", "text": text}
                        })));
                    }
                }
                if let Some(tcs) = delta.get("tool_calls").and_then(|t| t.as_array()) {
                    for tc in tcs {
                        let id = tc.get("id").and_then(|v| v.as_str()).unwrap_or("");
                        let name = tc.get("function").and_then(|f| f.get("name")).and_then(|v| v.as_str()).unwrap_or("");
                        if !id.is_empty() || !name.is_empty() {
                            self.close_block(&mut out);
                            self.block_kind = Some("tool_use");
                            out.push_str(&sse_event("content_block_start", json!({
                                "type": "content_block_start", "index": self.block_index,
                                "content_block": {"type": "tool_use", "id": id, "name": name, "input": {}}
                            })));
                        }
                        let args = tc.get("function").and_then(|f| f.get("arguments")).and_then(|a| a.as_str()).unwrap_or("");
                        if !args.is_empty() && self.block_kind == Some("tool_use") {
                            out.push_str(&sse_event("content_block_delta", json!({
                                "type": "content_block_delta", "index": self.block_index,
                                "delta": {"type": "input_json_delta", "partial_json": args}
                            })));
                        }
                    }
                }
            }
            if let Some(finish) = choice.get("finish_reason").and_then(|f| f.as_str()) {
                let sr = match finish {
                    "tool_calls" => "tool_use",
                    "length" => "max_tokens",
                    _ => "end_turn",
                };
                self.close_block(&mut out);
                let output_tokens = val.get("usage").and_then(|u| u.get("completion_tokens")).cloned().unwrap_or(json!(0));
                out.push_str(&sse_event("message_delta", json!({
                    "type": "message_delta",
                    "delta": {"stop_reason": sr, "stop_sequence": null},
                    "usage": {"output_tokens": output_tokens}
                })));
                out.push_str(&sse_event("message_stop", json!({"type": "message_stop"})));
                self.finished = true;
            }
        }
        out
    }

    fn finish_events(&mut self) -> String {
        if self.finished {
            return String::new();
        }
        self.finished = true;
        let mut out = String::new();
        self.close_block(&mut out);
        out.push_str(&sse_event("message_stop", json!({"type": "message_stop"})));
        out
    }
}

fn sse_event(event: &str, data: Value) -> String {
    format!("event: {event}\ndata: {data}\n\n")
}

pub fn responses_req_to_chat(req: &Value) -> Value {
    let mut messages = Vec::new();
    if let Some(inp) = req.get("input") {
        match inp {
            Value::String(s) => messages.push(json!({"role": "user", "content": s})),
            Value::Array(arr) => {
                for item in arr {
                    let role = item.get("role").and_then(|r| r.as_str()).unwrap_or("user");
                    if let Some(s) = item.get("content").and_then(|c| c.as_str()) {
                        messages.push(json!({"role": role, "content": s}));
                    } else if let Some(parts) = item.get("content").and_then(|c| c.as_array()) {
                        let texts: Vec<&str> = parts
                            .iter()
                            .filter_map(|p| p.get("text").and_then(|t| t.as_str()))
                            .collect();
                        if !texts.is_empty() {
                            messages.push(json!({"role": role, "content": texts.join("\n")}));
                        }
                    }
                }
            }
            _ => {}
        }
    }
    let mut out = json!({
        "model": req.get("model").cloned().unwrap_or(json!("auto")),
        "messages": messages,
        "stream": req.get("stream").cloned().unwrap_or(json!(false)),
    });
    for k in ["max_output_tokens", "temperature", "top_p"] {
        if let Some(v) = req.get(k) {
            let target = if k == "max_output_tokens" { "max_tokens" } else { k };
            out[target] = v.clone();
        }
    }
    out
}

pub fn chat_resp_to_responses(chat: &Value) -> Value {
    let text = chat
        .get("choices")
        .and_then(|c| c.as_array())
        .and_then(|a| a.first())
        .and_then(|c| c.get("message"))
        .and_then(|m| m.get("content"))
        .and_then(|c| c.as_str())
        .unwrap_or("");
    let (p, c) = extract_usage(chat);
    json!({
        "id": chat.get("id").cloned().unwrap_or(json!("resp_1")),
        "object": "response",
        "created_at": chrono::Utc::now().timestamp(),
        "status": "completed",
        "model": chat.get("model").cloned().unwrap_or(json!("")),
        "output": [{
            "type": "message",
            "id": format!("msg_{}", uuid::Uuid::new_v4().simple()),
            "role": "assistant",
            "status": "completed",
            "content": [{"type": "output_text", "text": text, "annotations": []}]
        }],
        "usage": {"input_tokens": p, "output_tokens": c, "total_tokens": p + c}
    })
}
