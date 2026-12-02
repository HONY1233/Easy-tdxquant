#[path = "../../eltdx-tools/src/bin/mcp/f10.rs"]
mod f10;
#[path = "../../eltdx-tools/src/bin/mcp/hq.rs"]
mod hq;
#[path = "../../eltdx-tools/src/bin/mcp/tools.rs"]
mod tools;

use std::error::Error;
use std::io::{self, BufRead, Write};
use std::path::PathBuf;
use std::time::{Duration, Instant};

use eltdx::{OperationOptions, RawPolicy};
use eltdx_store::Store;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

type ToolResult = Result<Value, Box<dyn Error>>;

const DOCS: &[(&str, &str, &str)] = &[
    (
        "overview",
        "overview",
        include_str!("../../../docs/index.md"),
    ),
    ("API", "api", include_str!("../../../docs/API_REFERENCE.md")),
    (
        "methods",
        "methods",
        include_str!("../../../docs/METHOD_REFERENCE.md"),
    ),
    (
        "fields",
        "fields",
        include_str!("../../../docs/FIELD_REFERENCE.md"),
    ),
    (
        "7709_commands",
        "commands",
        include_str!("../../../docs/COMMANDS_7709.md"),
    ),
    ("F10", "f10", include_str!("../../../docs/F10_7615.md")),
    (
        "helpers",
        "helpers",
        include_str!("../../../docs/helpers/README.md"),
    ),
    ("MCP", "mcp", include_str!("../../../docs/MCP.md")),
];

#[allow(dead_code)]
fn main() -> io::Result<()> {
    run()
}

pub fn run() -> io::Result<()> {
    let mut clients = hq::Clients::default();
    let store = open_store();
    let mut output = io::stdout().lock();
    for line in io::stdin().lock().lines() {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }
        let response = match serde_json::from_str::<Value>(&line) {
            Ok(request) => process(&request, &mut clients, store.as_ref()),
            Err(_) => Some(rpc_error(Value::Null, -32700, "Parse error")),
        };
        if let Some(response) = response {
            serde_json::to_writer(&mut output, &response)?;
            writeln!(output)?;
            output.flush()?;
        }
    }
    Ok(())
}

/// Resolves the console database used by the data tools.
///
/// Explicit `--db` wins, then `ELTDX_CONSOLE_DB`, then the same default the
/// desktop app uses. A missing file is not an error: the live-quote tools still
/// work, and the data tools report "database not configured" per call.
fn database_path() -> Option<PathBuf> {
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        if arg == "--db" {
            return args.next().map(PathBuf::from);
        }
        if let Some(value) = arg.strip_prefix("--db=") {
            return Some(PathBuf::from(value));
        }
    }
    if let Some(path) = std::env::var_os("ELTDX_CONSOLE_DB") {
        return Some(PathBuf::from(path));
    }
    // Portable mode: same rule as the desktop GUI.
    if let Some(directory) = std::env::var_os("ELTDX_DATA_DIR") {
        return Some(PathBuf::from(directory).join("console.db"));
    }
    if cfg!(windows) {
        std::env::var_os("APPDATA").map(|base| PathBuf::from(base).join("eltdx").join("console.db"))
    } else {
        std::env::var_os("XDG_DATA_HOME")
            .map(|base| PathBuf::from(base).join("eltdx").join("console.db"))
            .or_else(|| {
                std::env::var_os("HOME")
                    .map(|home| PathBuf::from(home).join(".local/share/eltdx/console.db"))
            })
    }
}

fn open_store() -> Option<Store> {
    let path = database_path()?;
    if !path.exists() {
        return None;
    }
    match Store::open(&path) {
        Ok(store) => Some(store),
        Err(error) => {
            eprintln!("eltdx mcp: cannot open {}: {error}", path.display());
            None
        }
    }
}

fn params_digest(params: &Value) -> String {
    let mut hasher = Sha256::new();
    hasher.update(serde_json::to_vec(params).unwrap_or_default());
    let digest = hasher.finalize();
    let mut out = String::with_capacity(64);
    for byte in digest {
        out.push_str(&format!("{byte:02x}"));
    }
    out
}

fn process(request: &Value, clients: &mut hq::Clients, store: Option<&Store>) -> Option<Value> {
    let id = request.get("id");
    let method = request["method"].as_str();
    if request["jsonrpc"] != "2.0"
        || method.is_none()
        || id.is_some_and(|id| !id.is_string() && !id.is_number())
    {
        return Some(rpc_error(
            id.cloned().unwrap_or_default(),
            -32600,
            "Invalid request",
        ));
    }
    let id = id?.clone();
    let params = &request["params"];
    let result = match method? {
        "initialize" => {
            let version = match params["protocolVersion"].as_str() {
                Some(version @ ("2024-11-05" | "2025-03-26" | "2025-06-18" | "2025-11-25")) => {
                    version
                }
                Some(_) => "2025-11-25",
                None => return Some(rpc_error(id, -32602, "Expected protocolVersion")),
            };
            json!({
                "protocolVersion": version,
                "serverInfo": {
                    "name": "eltdx",
                    "title": "eltdx A-share data",
                    "version": env!("CARGO_PKG_VERSION")
                },
                "capabilities": {"tools": {}, "resources": {}},
                "instructions": "Use full stock codes such as sz000001 or sh600000. Prefer bounded page tools and request only the data needed."
            })
        }
        "ping" => json!({}),
        "tools/list" => json!({"tools": tools::schemas()}),
        "tools/call" => {
            let name = params["name"]
                .as_str()
                .and_then(|name| name.strip_prefix("eltdx_"));
            let Some(tool) = name.and_then(tools::lookup) else {
                return Some(rpc_error(id, -32602, "Unknown tool"));
            };
            if let Some(store) = store {
                match store.mcp_tool_enabled(tool.name) {
                    Ok(true) => {}
                    Ok(false) => {
                        return Some(rpc_error(id, -32602, "Tool disabled by the local console"))
                    }
                    Err(error) => {
                        eprintln!("eltdx mcp: cannot read tool state: {error}");
                    }
                }
            }
            let empty = json!({});
            let args = params.get("arguments").unwrap_or(&empty);
            let started = Instant::now();
            let result =
                tools::validate(tool, args).and_then(|()| call(tool, args, clients, store));
            if let Some(store) = store {
                let digest = params_digest(args);
                let duration = i64::try_from(started.elapsed().as_millis()).unwrap_or(i64::MAX);
                let error_code = result.as_ref().err().map(|error| error.to_string());
                let _ = store.log_mcp_call(
                    tool.name,
                    &digest,
                    duration,
                    result.is_ok(),
                    error_code.as_deref(),
                );
            }
            match result {
                Ok(value) => json!({"content": [{"type": "text", "text": format!("{value}")}]}),
                Err(error) => {
                    json!({"content": [{"type": "text", "text": format!("{error}")}], "isError": true})
                }
            }
        }
        "resources/list" => json!({"resources": DOCS.iter().map(|(_, name, _)| json!({
            "uri": format!("eltdx://docs/{name}"),
            "name": format!("eltdx_docs_{name}"),
            "title": format!("eltdx {name} documentation"),
            "description": format!("Bundled eltdx {name} documentation."),
            "mimeType": "text/markdown",
        })).collect::<Vec<_>>()}),
        "resources/templates/list" => json!({"resourceTemplates": []}),
        "resources/read" => {
            let uri = params["uri"].as_str().unwrap_or_default();
            let name = uri.strip_prefix("eltdx://docs/");
            let Some((_, _, text)) = DOCS.iter().find(|(_, key, _)| name == Some(*key)) else {
                return Some(rpc_error(id, -32002, "Resource not found"));
            };
            json!({"contents": [{"uri": uri, "mimeType": "text/markdown", "text": text}]})
        }
        _ => return Some(rpc_error(id, -32601, "Method not found")),
    };
    Some(json!({"jsonrpc": "2.0", "id": id, "result": result}))
}

fn rpc_error(id: Value, code: i32, message: &str) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": message}})
}

fn call(
    tool: &tools::Tool,
    args: &Value,
    clients: &mut hq::Clients,
    store: Option<&Store>,
) -> ToolResult {
    if tool.name == "docs_index" {
        return Ok(DOCS
            .iter()
            .map(|(label, name, _)| ((*label).to_owned(), json!(format!("eltdx://docs/{name}"))))
            .collect::<serde_json::Map<_, _>>()
            .into());
    }
    match tool.name {
        "data_query" => return data_query(args, store),
        "data_status" => return data_status(args, store),
        "data_changes" => return data_changes(args, store),
        _ => {}
    }
    let default_timeout = if tool.name.starts_with("macro_") {
        10.0
    } else {
        8.0
    };
    let timeout = args["timeout"].as_f64().unwrap_or(default_timeout);
    if !timeout.is_finite() || !(0.0..=120.0).contains(&timeout) || timeout == 0.0 {
        return Err("timeout must be greater than 0 and no more than 120 seconds".into());
    }
    let mut options = OperationOptions::default().with_timeout(Duration::from_secs_f64(timeout));
    if args["include_raw"] == true {
        options = options.with_raw(RawPolicy::RetainPayload);
    }
    if tool.hq {
        clients.call(tool.name, args, &options)
    } else {
        f10::call(tool.name, args, &options)
    }
}

fn require_store(store: Option<&Store>) -> Result<&Store, Box<dyn Error>> {
    store
        .ok_or_else(|| "local database is not configured; pass --db or set ELTDX_CONSOLE_DB".into())
}

fn data_query(args: &Value, store: Option<&Store>) -> ToolResult {
    let store = require_store(store)?;
    let dataset = args["dataset"].as_str().ok_or("dataset must be a string")?;
    let empty = serde_json::Map::new();
    let filters = args["filters"].as_object().unwrap_or(&empty);
    let limit = args["limit"].as_i64();
    let cursor = args["cursor"].as_str();
    let page = eltdx_store::data_query::query(store, dataset, filters, limit, cursor)?;
    let fields = args["fields"]
        .as_array()
        .filter(|fields| !fields.is_empty());
    if let Some(fields) = fields {
        let wanted: Result<Vec<&str>, Box<dyn Error>> = fields
            .iter()
            .map(|field| {
                field
                    .as_str()
                    .ok_or_else(|| "fields must contain strings".into())
            })
            .collect();
        let wanted = wanted?;
        for field in &wanted {
            if !page.columns.contains(field) {
                return Err(format!(
                    "unknown field {field}; available: {}",
                    page.columns.join(", ")
                )
                .into());
            }
        }
        let rows: Vec<Value> = page
            .rows
            .into_iter()
            .map(|row| -> Value {
                let source = row.as_object().cloned().unwrap_or_default();
                wanted
                    .iter()
                    .map(|field| {
                        (
                            (*field).to_owned(),
                            source.get(*field).cloned().unwrap_or(Value::Null),
                        )
                    })
                    .collect::<serde_json::Map<_, _>>()
                    .into()
            })
            .collect();
        return Ok(json!({
            "dataset": page.dataset,
            "columns": wanted,
            "rows": rows,
            "next_cursor": page.next_cursor,
        }));
    }
    Ok(json!({
        "dataset": page.dataset,
        "columns": page.columns,
        "rows": page.rows,
        "next_cursor": page.next_cursor,
    }))
}

fn data_status(args: &Value, store: Option<&Store>) -> ToolResult {
    let store = require_store(store)?;
    let dataset = args["dataset"].as_str();
    let mut states = store.list_dataset_states()?;
    if let Some(dataset) = dataset {
        states.retain(|state| state.dataset == dataset);
    }
    Ok(json!({
        "datasets": states,
        "latest_change_seq": store.latest_change_seq()?,
    }))
}

fn data_changes(args: &Value, store: Option<&Store>) -> ToolResult {
    let store = require_store(store)?;
    let since_seq = args["since_seq"].as_i64().unwrap_or(0);
    let limit = args["limit"].as_i64().unwrap_or(100);
    let dataset = args["dataset"].as_str();
    let changes = store.changes_since(since_seq, dataset, limit)?;
    let next_seq = changes.last().map_or(since_seq, |change| change.seq);
    Ok(json!({
        "changes": changes,
        "since_seq": since_seq,
        "next_seq": next_seq,
        "limit": limit.clamp(1, 1000),
    }))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use super::*;
    use eltdx_store::Store;
    use std::path::Path;

    fn temp_store(tag: &str) -> (Store, std::path::PathBuf) {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = std::env::temp_dir().join(format!("eltdx-mcp-{tag}-{nanos}.db"));
        (Store::open(&path).unwrap(), path)
    }

    fn cleanup(path: &Path) {
        for suffix in ["", "-wal", "-shm"] {
            let _ = std::fs::remove_file(format!("{}{suffix}", path.display()));
        }
    }

    #[test]
    fn data_tools_need_a_configured_database() {
        let error = data_status(&json!({}), None).unwrap_err().to_string();
        assert!(error.contains("not configured"), "{error}");
        let error = data_query(&json!({"dataset": "klines"}), None)
            .unwrap_err()
            .to_string();
        assert!(error.contains("not configured"), "{error}");
        let error = data_changes(&json!({}), None).unwrap_err().to_string();
        assert!(error.contains("not configured"), "{error}");
    }

    #[test]
    fn data_query_projects_and_validates_fields() {
        let (store, path) = temp_store("query");
        let value = data_query(
            &json!({"dataset": "klines", "fields": ["code", "trade_date"]}),
            Some(&store),
        )
        .unwrap();
        assert_eq!(value["dataset"], "klines");
        assert_eq!(value["columns"], json!(["code", "trade_date"]));
        assert_eq!(value["rows"], json!([]));
        assert!(value["next_cursor"].is_null());

        let error = data_query(
            &json!({"dataset": "klines", "fields": ["nope"]}),
            Some(&store),
        )
        .unwrap_err()
        .to_string();
        assert!(error.contains("unknown field nope"), "{error}");

        let error = data_query(&json!({"dataset": "nope"}), Some(&store))
            .unwrap_err()
            .to_string();
        assert!(error.contains("nope"), "{error}");
        drop(store);
        cleanup(&path);
    }

    #[test]
    fn tools_call_logs_and_respects_the_disable_switch() {
        let (store, path) = temp_store("call");
        let request = json!({
            "jsonrpc": "2.0",
            "id": 7,
            "method": "tools/call",
            "params": {"name": "eltdx_data_status", "arguments": {}}
        });
        let mut clients = hq::Clients::default();
        let response = process(&request, &mut clients, Some(&store)).unwrap();
        assert_eq!(response["id"], 7);
        assert!(response["result"]["isError"].is_null() || response["result"]["isError"] == false);
        let text = response["result"]["content"][0]["text"].as_str().unwrap();
        assert!(text.contains("latest_change_seq"), "{text}");

        let calls = store.recent_mcp_calls(1).unwrap();
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].tool, "data_status");
        assert!(calls[0].ok);

        store.set_mcp_tool_enabled("data_status", false).unwrap();
        let response = process(&request, &mut clients, Some(&store)).unwrap();
        assert_eq!(response["error"]["code"], -32602);
        drop(store);
        cleanup(&path);
    }
}
