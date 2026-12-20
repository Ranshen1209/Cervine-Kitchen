use crate::KitchenEngine;
use serde_json::{json, Value};
use std::path::Path;

fn ok_response(id: &Value, result: Value) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "result": result,
    })
}

fn error_response(id: &Value, code: i64, message: impl Into<String>) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "error": {
            "code": code,
            "message": message.into(),
        }
    })
}

fn tool_text_result(payload: Value, is_error: bool) -> Value {
    let text = match payload {
        Value::String(s) => s,
        other => serde_json::to_string_pretty(&other).unwrap_or_else(|_| other.to_string()),
    };
    json!({
        "content": [
            {
                "type": "text",
                "text": text,
            }
        ],
        "isError": is_error,
    })
}

fn tools_schema_list() -> Value {
    json!({
        "tools": [
            {
                "name": "list_projects",
                "description": "List all Cervine Kitchen ROM projects in the current workspace along with active project info.",
                "inputSchema": {
                    "type": "object",
                    "properties": {},
                    "additionalProperties": false
                }
            },
            {
                "name": "get_project_summary",
                "description": "Get disk usage, parsed Android build.prop device metadata, and partition inventory for a project.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "project": {
                            "type": "string",
                            "description": "Project name"
                        }
                    },
                    "required": ["project"],
                    "additionalProperties": false
                }
            },
            {
                "name": "list_partitions",
                "description": "List partitions and images discovered in a project's work and output directories.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "project": {
                            "type": "string",
                            "description": "Project name"
                        }
                    },
                    "required": ["project"],
                    "additionalProperties": false
                }
            },
            {
                "name": "inspect_file",
                "description": "Inspect an image or firmware file (sparse, super, payload, ext4, erofs, boot, dtbo, gpt, vbmeta, mpk).",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "path": {
                            "type": "string",
                            "description": "Absolute or workspace path to the file"
                        },
                        "sha256": {
                            "type": "boolean",
                            "description": "Compute SHA-256 digest (defaults to false)"
                        }
                    },
                    "required": ["path"],
                    "additionalProperties": false
                }
            },
            {
                "name": "list_toolchains",
                "description": "List built-in pure-Rust ROM engines and optional external native tools with availability status.",
                "inputSchema": {
                    "type": "object",
                    "properties": {},
                    "additionalProperties": false
                }
            }
        ]
    })
}

/// Handles a single JSON-RPC 2.0 MCP request (`initialize`, `tools/list`, `tools/call`).
pub fn handle_mcp_request(engine: &KitchenEngine, body: &Value) -> Value {
    handle_mcp_request_optional(engine, body).unwrap_or(Value::Null)
}

pub fn handle_mcp_request_optional(engine: &KitchenEngine, body: &Value) -> Option<Value> {
    let id = body.get("id").cloned().unwrap_or(Value::Null);
    if !matches!(id, Value::Null | Value::Number(_) | Value::String(_)) {
        return Some(error_response(
            &Value::Null,
            -32600,
            "Invalid Request: invalid id",
        ));
    }
    if body.get("jsonrpc").and_then(Value::as_str) != Some("2.0") {
        return Some(error_response(
            &id,
            -32600,
            "Invalid Request: expected JSON-RPC 2.0",
        ));
    }
    let Some(method) = body.get("method").and_then(Value::as_str) else {
        return Some(error_response(
            &id,
            -32600,
            "Invalid Request: missing method",
        ));
    };

    let response = dispatch(engine, body, method, id);
    body.get("id").map(|_| response)
}

fn dispatch(engine: &KitchenEngine, body: &Value, method: &str, id: Value) -> Value {
    match method {
        "initialize" => ok_response(
            &id,
            json!({
                "protocolVersion": "2024-11-05",
                "capabilities": {
                    "tools": {}
                },
                "serverInfo": {
                    "name": "cervine-kitchen",
                    "version": env!("CARGO_PKG_VERSION"),
                }
            }),
        ),
        "notifications/initialized" | "ping" => ok_response(&id, json!({})),
        "tools/list" => ok_response(&id, tools_schema_list()),
        "tools/call" => {
            let Some(params) = body.get("params").and_then(Value::as_object) else {
                return error_response(&id, -32602, "Invalid params: expected object");
            };
            let Some(name) = params.get("name").and_then(Value::as_str) else {
                return error_response(&id, -32602, "Invalid params: missing tool name");
            };
            let empty = serde_json::Map::new();
            let args = match params.get("arguments") {
                Some(Value::Object(args)) => args,
                None | Some(Value::Null) => &empty,
                _ => {
                    return error_response(
                        &id,
                        -32602,
                        "Invalid params: arguments must be an object",
                    )
                }
            };

            let result = match name {
                "list_projects" => match engine.list_projects() {
                    Ok(projects) => {
                        let active = engine.settings().active_project;
                        tool_text_result(
                            json!({
                                "activeProject": active,
                                "projects": projects,
                            }),
                            false,
                        )
                    }
                    Err(e) => tool_text_result(Value::String(e.to_string()), true),
                },
                "get_project_summary" => {
                    let Some(project) = args.get("project").and_then(Value::as_str) else {
                        return error_response(
                            &id,
                            -32602,
                            "Invalid params: 'project' string is required",
                        );
                    };
                    match engine.project_summary(project) {
                        Ok(summary) => tool_text_result(
                            serde_json::to_value(summary).unwrap_or(Value::Null),
                            false,
                        ),
                        Err(e) => tool_text_result(Value::String(e.to_string()), true),
                    }
                }
                "list_partitions" => {
                    let Some(project) = args.get("project").and_then(Value::as_str) else {
                        return error_response(
                            &id,
                            -32602,
                            "Invalid params: 'project' string is required",
                        );
                    };
                    match engine.scan_partitions(project) {
                        Ok(partitions) => {
                            tool_text_result(json!({ "partitions": partitions }), false)
                        }
                        Err(e) => tool_text_result(Value::String(e.to_string()), true),
                    }
                }
                "inspect_file" => {
                    let Some(path) = args.get("path").and_then(Value::as_str) else {
                        return error_response(
                            &id,
                            -32602,
                            "Invalid params: 'path' string is required",
                        );
                    };
                    let compute_sha256 =
                        args.get("sha256").and_then(Value::as_bool).unwrap_or(false);
                    match engine.inspect_file(Path::new(path), compute_sha256) {
                        Ok(info) => tool_text_result(
                            serde_json::to_value(info).unwrap_or(Value::Null),
                            false,
                        ),
                        Err(e) => tool_text_result(Value::String(e.to_string()), true),
                    }
                }
                "list_toolchains" => {
                    let tools = engine.list_toolchains();
                    tool_text_result(json!({ "tools": tools }), false)
                }
                other => {
                    return error_response(
                        &id,
                        -32602,
                        format!("Invalid params: unknown tool {other}"),
                    );
                }
            };

            ok_response(&id, result)
        }
        other => error_response(&id, -32601, format!("Method not found: {other}")),
    }
}
