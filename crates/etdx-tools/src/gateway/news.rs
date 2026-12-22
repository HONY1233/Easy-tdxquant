use etdx::news::{
    ClsClient, ClsTelegraphItem, ClsTelegraphQuery, SinaClient, SinaLiveItem, SinaLiveQuery,
};
use etdx::OperationOptions;
use serde_json::{json, Value};

use super::{Arguments, Result, RpcError};

const SIGNATURES: &[(&str, &str)] = &[
    ("cls_telegraph", "category=: last_time=null rn=20"),
    ("cls_diagnostics", ""),
    ("sina_7x24", "page=1 rn=20"),
    ("sina_diagnostics", ""),
];

pub(super) fn methods() -> impl Iterator<Item = &'static str> {
    SIGNATURES
        .iter()
        .flat_map(|(names, _)| names.split_whitespace())
}

pub(super) fn call(
    cls: Option<&ClsClient>,
    sina: Option<&SinaClient>,
    method: &str,
    params: Value,
) -> Result<Value> {
    if method == "cls_diagnostics" {
        let _ = Arguments::bind(params, &[])?;
        let client =
            cls.ok_or_else(|| RpcError::internal("Cailianshe client is not configured"))?;
        return Ok(diagnostics_json(&client.diagnostics()?));
    }
    if method == "sina_diagnostics" {
        let _ = Arguments::bind(params, &[])?;
        let client = sina.ok_or_else(|| RpcError::internal("Sina client is not configured"))?;
        return Ok(diagnostics_json(&client.diagnostics()?));
    }
    if method == "sina_7x24" {
        let args = Arguments::bind(params, &["page", "rn"])?;
        let page_number = args.optional::<u32>("page")?.unwrap_or(1);
        let rn = args.optional::<u32>("rn")?.unwrap_or(20);
        let client = sina.ok_or_else(|| RpcError::internal("Sina client is not configured"))?;
        let page = client.live_list(
            &SinaLiveQuery::new().with_page(page_number).with_rn(rn),
            &OperationOptions::default(),
        )?;
        return Ok(json!({
            "page": page_number,
            "rn": rn,
            "next_page": page.next_page,
            "items": page.items.iter().map(sina_item_json).collect::<Vec<_>>(),
        }));
    }
    if method != "cls_telegraph" {
        return Err(RpcError::unknown(&format!("news.{method}")));
    }
    let args = Arguments::bind(params, &["category", "last_time", "rn"])?;
    let category = args.optional::<String>("category")?.unwrap_or_default();
    let last_time = args.optional::<i64>("last_time")?;
    let rn = args.optional::<u32>("rn")?.unwrap_or(20);
    let mut query = ClsTelegraphQuery::new()
        .with_category(category.clone())
        .with_rn(rn);
    if let Some(last_time) = last_time {
        query = query.with_last_time(last_time);
    }
    let client = cls.ok_or_else(|| RpcError::internal("Cailianshe client is not configured"))?;
    let page = client.telegraph_list(&query, &OperationOptions::default())?;
    Ok(json!({
        "category": category,
        "rn": rn,
        "next_last_time": page.next_last_time,
        "items": page.items.iter().map(item_json).collect::<Vec<_>>(),
    }))
}

fn diagnostics_json(diagnostics: &etdx::news::NewsDiagnostics) -> Value {
    json!({
        "min_interval_ms": diagnostics.min_interval_ms,
        "jitter_percent": diagnostics.jitter_percent,
        "max_retries": diagnostics.max_retries,
        "retry_base_delay_ms": diagnostics.retry_base_delay_ms,
        "cooldown_ms": diagnostics.cooldown_ms,
        "completed_requests": diagnostics.completed_requests,
        "retries": diagnostics.retries,
        "consecutive_failures": diagnostics.consecutive_failures,
        "cooldown_remaining_ms": diagnostics.cooldown_remaining_ms,
        "last_success_at": diagnostics.last_success_at,
        "last_error_at": diagnostics.last_error_at,
        "last_error": diagnostics.last_error,
    })
}

fn sina_item_json(item: &SinaLiveItem) -> Value {
    json!({
        "id": item.id,
        "title": item.title,
        "brief": item.brief,
        "content": item.content,
        "published_at": item.published_at,
        "url": item.url,
        "stocks": item.stocks.iter().map(|stock| json!({
            "code": stock.code,
            "name": stock.name,
            "change_percent": stock.change_percent,
        })).collect::<Vec<_>>(),
        "tags": item.tags,
    })
}

fn item_json(item: &ClsTelegraphItem) -> Value {
    json!({
        "id": item.id,
        "title": item.title,
        "brief": item.brief,
        "content": item.content,
        "published_at": item.published_at,
        "timestamp": item.timestamp,
        "level": item.level,
        "category": item.category,
        "type": item.item_type,
        "share_url": item.share_url,
        "url": item.url,
        "is_top": item.is_top,
        "is_ad": item.is_ad,
        "is_important": item.is_important,
        "reading_num": item.reading_num,
        "share_num": item.share_num,
        "stocks": item.stocks.iter().map(|stock| json!({
            "code": stock.code,
            "name": stock.name,
            "change_percent": stock.change_percent,
        })).collect::<Vec<_>>(),
        "subjects": item.subjects,
        "images": item.images,
    })
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use super::*;
    use std::io::{Read as _, Write as _};
    use std::net::TcpListener;
    use std::thread;
    use std::time::Duration;

    #[test]
    fn rejects_unknown_method_and_missing_client() {
        let error = call(None, None, "cls_telegraph", json!({})).unwrap_err();
        assert_eq!(error.status, axum::http::StatusCode::INTERNAL_SERVER_ERROR);
        let error = call(None, None, "other", json!({})).unwrap_err();
        assert_eq!(error.status, axum::http::StatusCode::NOT_FOUND);
        let error = call(None, None, "cls_diagnostics", json!({})).unwrap_err();
        assert_eq!(error.status, axum::http::StatusCode::INTERNAL_SERVER_ERROR);
        let error = call(None, None, "sina_7x24", json!({})).unwrap_err();
        assert_eq!(error.status, axum::http::StatusCode::INTERNAL_SERVER_ERROR);
        let error = call(None, None, "sina_diagnostics", json!({})).unwrap_err();
        assert_eq!(error.status, axum::http::StatusCode::INTERNAL_SERVER_ERROR);
    }

    #[test]
    fn calls_local_cls_server_and_shapes_gateway_result() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut buffer = [0_u8; 2048];
            let _ = stream.read(&mut buffer);
            let body = r#"{"errno":0,"msg":"","data":{"roll_data":[{"id":11,"ctime":1700000000,"title":"测试标题","brief":"摘要","content":"正文","level":"C","category":"red","shareurl":"https://api3.cls.cn/share/article/11","stock_list":[{"StockID":"sh600000","name":"浦发银行","RiseRange":1.23}],"subjects":[{"subject_name":"盘面直播"}]}]}}"#;
            let response = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            let _ = stream.write_all(response.as_bytes());
        });
        let cls = ClsClient::builder()
            .with_base_url(format!("http://{address}/"))
            .with_timeout(Duration::from_secs(5))
            .build()
            .unwrap();
        let result = call(
            Some(&cls),
            None,
            "cls_telegraph",
            json!({"category": "red", "last_time": 1700000000, "rn": 20}),
        )
        .unwrap();
        assert_eq!(result["next_last_time"], 1700000000);
        assert_eq!(result["items"][0]["id"], "11");
        assert_eq!(result["items"][0]["title"], "测试标题");
        assert_eq!(result["items"][0]["stocks"][0]["code"], "sh600000");
        assert_eq!(result["items"][0]["stocks"][0]["change_percent"], 1.23);
        let diagnostics = call(Some(&cls), None, "cls_diagnostics", json!({})).unwrap();
        assert_eq!(diagnostics["completed_requests"], 1);
        assert_eq!(diagnostics["min_interval_ms"], 1200);
        assert_eq!(diagnostics["cooldown_remaining_ms"], 0);
        server.join().unwrap();
        cls.close().unwrap();
    }
}
