//! Local news/telegraph matching for the Sector Center.
//!
//! Matching deliberately avoids FTS and `LIKE` so keyword characters such as
//! `%`, `_` and `\` are literal, stock codes are matched through JSON1 against
//! the exact `$.code` field, and an article with several `news_bodies` rows is
//! still counted and paged once.

use std::collections::HashMap;

use rusqlite::types::Value as SqlValue;
use rusqlite::{params_from_iter, Connection};
use serde_json::Value;

use crate::model::{NewsStock, SectorNewsKind, SectorNewsMatch, SectorNewsTerm};
use crate::Result;

fn sqlite_lower(text: &str) -> String {
    text.to_lowercase()
}

fn kind_label(kind: SectorNewsKind) -> &'static str {
    match kind {
        SectorNewsKind::Alias => "alias",
        SectorNewsKind::Name => "name",
        SectorNewsKind::Stock => "stock",
    }
}

fn text_matches(needle: &str, title: &str, summary: Option<&str>, bodies: &[String]) -> bool {
    let needle = sqlite_lower(needle);
    if sqlite_lower(title).contains(&needle) {
        return true;
    }
    if summary
        .map(|text| sqlite_lower(text).contains(&needle))
        .unwrap_or(false)
    {
        return true;
    }
    bodies
        .iter()
        .any(|body| sqlite_lower(body).contains(&needle))
}

fn stock_matches(code: &str, stocks_json: Option<&str>) -> bool {
    let Some(raw) = stocks_json else {
        return false;
    };
    let Ok(value) = serde_json::from_str::<Value>(raw) else {
        return false;
    };
    let Some(items) = value.as_array() else {
        return false;
    };
    items.iter().any(|item| {
        item.get("code")
            .and_then(Value::as_str)
            .map(|item_code| item_code == code)
            .unwrap_or(false)
    })
}

fn matched_by(
    active: &[(SectorNewsKind, String)],
    title: &str,
    summary: Option<&str>,
    stocks_json: Option<&str>,
    bodies: &[String],
) -> String {
    for kind in [
        SectorNewsKind::Alias,
        SectorNewsKind::Name,
        SectorNewsKind::Stock,
    ] {
        for (term_kind, text) in active {
            if *term_kind != kind {
                continue;
            }
            let hit = match kind {
                SectorNewsKind::Stock => stock_matches(text, stocks_json),
                SectorNewsKind::Alias | SectorNewsKind::Name => {
                    text_matches(text, title, summary, bodies)
                }
            };
            if hit {
                return format!("{}:{text}", kind_label(kind));
            }
        }
    }
    // SQLite's `lower()` is ASCII-only; a non-ASCII case-insensitive SQL hit
    // could fall through the Rust check above. Keep the reason meaningful.
    if let Some((kind, text)) = active.first() {
        return format!("{}:{text}", kind_label(*kind));
    }
    String::new()
}

fn parse_stocks(stocks_json: Option<&str>) -> Vec<NewsStock> {
    stocks_json
        .and_then(|raw| serde_json::from_str::<Vec<NewsStock>>(raw).ok())
        .unwrap_or_default()
}

pub(crate) fn list_sector_news_matches(
    conn: &Connection,
    terms: &[SectorNewsTerm],
    from: Option<&str>,
    to: Option<&str>,
    limit: i64,
    offset: i64,
) -> Result<(Vec<SectorNewsMatch>, i64)> {
    let active: Vec<(SectorNewsKind, String)> = terms
        .iter()
        .filter_map(|term| {
            let text = term.text.trim();
            if text.is_empty() {
                None
            } else {
                Some((term.kind, text.to_owned()))
            }
        })
        .collect();
    if active.is_empty() {
        return Ok((Vec::new(), 0));
    }

    let day_expr = "CASE WHEN date(substr(a.published_at, 1, 10)) IS NOT NULL \
                    THEN substr(a.published_at, 1, 10) \
                    ELSE substr(a.first_seen_at, 1, 10) END";
    let mut clauses: Vec<String> = Vec::new();
    let mut values: Vec<SqlValue> = Vec::new();
    if let Some(from) = from.map(str::trim).filter(|text| !text.is_empty()) {
        clauses.push(format!("{day_expr} >= ?"));
        values.push(SqlValue::Text(from.to_owned()));
    }
    if let Some(to) = to.map(str::trim).filter(|text| !text.is_empty()) {
        clauses.push(format!("{day_expr} <= ?"));
        values.push(SqlValue::Text(to.to_owned()));
    }

    let mut term_clauses: Vec<String> = Vec::new();
    for (kind, text) in &active {
        match kind {
            SectorNewsKind::Stock => {
                term_clauses.push(
                    "EXISTS (SELECT 1 FROM json_each(CASE WHEN json_valid(a.stocks_json) \
                     THEN a.stocks_json ELSE '[]' END) \
                     WHERE json_extract(value, '$.code') = ?)"
                        .to_owned(),
                );
                values.push(SqlValue::Text(text.clone()));
            }
            SectorNewsKind::Alias | SectorNewsKind::Name => {
                term_clauses.push(
                    "(instr(lower(COALESCE(a.title, '')), lower(?)) > 0 \
                      OR instr(lower(COALESCE(a.summary, '')), lower(?)) > 0 \
                      OR EXISTS (SELECT 1 FROM news_bodies b \
                                 WHERE b.article_id = a.id \
                                 AND instr(lower(b.content), lower(?)) > 0))"
                        .to_owned(),
                );
                // The keyword is bound once per textual match surface.
                // (The body is checked through a correlated EXISTS, never a
                // JOIN, so multiple bodies cannot duplicate the article.)
                for _ in 0..3 {
                    values.push(SqlValue::Text(text.clone()));
                }
            }
        }
    }
    clauses.push(format!("({})", term_clauses.join(" OR ")));
    let where_sql = format!("WHERE {}", clauses.join(" AND "));

    let total: i64 = conn.query_row(
        &format!("SELECT COUNT(*) FROM news_articles a {where_sql}"),
        params_from_iter(values.iter()),
        |row| row.get(0),
    )?;
    if total == 0 {
        return Ok((Vec::new(), 0));
    }

    let mut row_values = values.clone();
    row_values.push(SqlValue::Integer(limit.clamp(1, 1000)));
    row_values.push(SqlValue::Integer(offset.max(0)));
    let mut statement = conn.prepare(&format!(
        "SELECT a.id, a.dataset, a.source, a.scope_type, a.scope_key, a.code, \
         a.channel_id, a.kind, a.rec_id, a.article_key, a.title, a.published_at, \
         a.summary, a.info_src, a.url, a.attach_file, a.is_research, a.content_hash, \
         a.first_seen_at, a.last_seen_at, a.run_id, a.stocks_json, a.category \
         FROM news_articles a {where_sql} \
         ORDER BY a.published_at DESC, a.id DESC LIMIT ? OFFSET ?"
    ))?;
    let mut rows = statement.query(params_from_iter(row_values.iter()))?;
    let mut drafts: Vec<(SectorNewsMatch, Option<String>)> = Vec::new();
    while let Some(row) = rows.next()? {
        let stocks_json: Option<String> = row.get(21)?;
        let news_category: Option<String> = row.get(22)?;
        let is_research: i64 = row.get(16)?;
        drafts.push((
            SectorNewsMatch {
                id: row.get(0)?,
                dataset: row.get(1)?,
                source: row.get(2)?,
                scope_type: row.get(3)?,
                scope_key: row.get(4)?,
                code: row.get(5)?,
                channel_id: row.get(6)?,
                kind: row.get(7)?,
                rec_id: row.get(8)?,
                article_key: row.get(9)?,
                title: row.get(10)?,
                published_at: row.get(11)?,
                summary: row.get(12)?,
                info_src: row.get(13)?,
                url: row.get(14)?,
                attach_file: row.get(15)?,
                is_research: is_research != 0,
                content_hash: row.get(17)?,
                first_seen_at: row.get(18)?,
                last_seen_at: row.get(19)?,
                run_id: row.get(20)?,
                stocks: parse_stocks(stocks_json.as_deref()),
                news_category,
                matched_by: String::new(),
            },
            stocks_json,
        ));
    }
    drop(rows);
    drop(statement);

    let ids: Vec<i64> = drafts.iter().map(|(draft, _)| draft.id).collect();
    let bodies = if ids.is_empty() {
        HashMap::new()
    } else {
        let placeholders = vec!["?"; ids.len()].join(",");
        let sql = format!(
            "SELECT article_id, content FROM news_bodies WHERE article_id IN ({placeholders})"
        );
        let body_values: Vec<SqlValue> = ids.iter().map(|id| SqlValue::Integer(*id)).collect();
        let mut body_statement = conn.prepare(&sql)?;
        let mut body_rows = body_statement.query(params_from_iter(body_values.iter()))?;
        let mut map: HashMap<i64, Vec<String>> = HashMap::new();
        while let Some(row) = body_rows.next()? {
            let article_id: i64 = row.get(0)?;
            let content: String = row.get(1)?;
            map.entry(article_id).or_default().push(content);
        }
        map
    };

    let out: Vec<SectorNewsMatch> = drafts
        .into_iter()
        .map(|(mut draft, stocks_json)| {
            let article_bodies = bodies.get(&draft.id).map(Vec::as_slice).unwrap_or(&[]);
            draft.matched_by = matched_by(
                &active,
                &draft.title,
                draft.summary.as_deref(),
                stocks_json.as_deref(),
                article_bodies,
            );
            draft
        })
        .collect();
    Ok((out, total))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use crate::model::{
        Classification, NewsArticleInput, NewsStock, SectorNewsKind, SectorNewsTerm,
    };
    use crate::Store;

    fn store() -> Store {
        Store::open_in_memory().expect("open in-memory store")
    }

    #[allow(clippy::too_many_arguments)]
    fn seed_article(
        store: &Store,
        key: &str,
        title: &str,
        summary: Option<&str>,
        published_at: &str,
        stocks: Vec<NewsStock>,
    ) -> i64 {
        let mut article = NewsArticleInput::new(
            "news.telegraph",
            "cls",
            "market",
            "all",
            "telegraph",
            key,
            key,
            title,
        );
        article.published_at = Some(published_at.to_owned());
        article.summary = summary.map(str::to_owned);
        article.stocks = stocks;
        store
            .upsert_news_article(&article)
            .expect("upsert news article")
    }

    fn stock(code: &str) -> NewsStock {
        NewsStock {
            code: code.to_owned(),
            name: "测试".to_owned(),
            change_percent: None,
        }
    }

    fn fixture() -> (Store, i64) {
        let store = store();
        let a = seed_article(
            &store,
            "a1",
            "券商板块午后走强",
            Some("中信证券领涨"),
            "2026-12-23 10:00:00",
            vec![stock("600030")],
        );
        store
            .apply_classification(
                &Classification {
                    article_id: a,
                    category: "news.market".to_owned(),
                    importance: 2,
                    sentiment: Some(1),
                    confidence: 0.9,
                    tags: vec![("券商".to_owned(), 0.8)],
                },
                "test",
            )
            .expect("classify");
        // Two detail types both contain the alias: the article must still be
        // counted and paged once.
        store
            .upsert_news_body(a, "tele", "券商板块拉升", None, None)
            .expect("body 1");
        store
            .upsert_news_body(a, "full", "券商板块午后走强，多股涨停", None, None)
            .expect("body 2");
        seed_article(
            &store,
            "a2",
            "市场周报",
            Some("半导体设备"),
            "2026-12-23 11:00:00",
            vec![stock("6000300")],
        );
        seed_article(
            &store,
            "a3",
            "1600030 特殊代码",
            None,
            "2026-12-22 09:00:00",
            vec![stock("1600030")],
        );
        seed_article(
            &store,
            "a4",
            "涨幅 5% 的股票",
            None,
            "2026-12-22 10:00:00",
            Vec::new(),
        );
        seed_article(
            &store,
            "a5",
            "涨幅 5x 的股票",
            None,
            "2026-12-22 11:00:00",
            Vec::new(),
        );
        seed_article(
            &store,
            "a6",
            "BROKER UPDATE",
            None,
            "2026-12-21 10:00:00",
            Vec::new(),
        );
        let g = seed_article(
            &store,
            "a7",
            "板块观察",
            None,
            "2026-12-20 10:00:00",
            Vec::new(),
        );
        store
            .upsert_news_body(g, "full", "正文这里讨论券商板块", None, None)
            .expect("body");
        seed_article(
            &store,
            "a8",
            "100%_下划线\\反斜杠",
            None,
            "2026-12-19 10:00:00",
            Vec::new(),
        );
        (store, a)
    }

    fn term(kind: SectorNewsKind, text: &str) -> Vec<SectorNewsTerm> {
        vec![SectorNewsTerm {
            kind,
            text: text.to_owned(),
        }]
    }

    #[test]
    fn alias_matches_title_summary_body_once_with_category_and_matched_by() {
        let (store, a) = fixture();
        let (items, total) = store
            .list_sector_news_matches(&term(SectorNewsKind::Alias, "券商"), None, None, 20, 0)
            .expect("news match");
        // a1 has two bodies and matches title+summary+both bodies; a7 matches body.
        assert_eq!(total, 2);
        assert_eq!(items.len(), 2);
        assert_eq!(items[0].id, a);
        assert_eq!(items[0].title, "券商板块午后走强");
        assert_eq!(items[0].news_category.as_deref(), Some("news.market"));
        assert_eq!(items[0].matched_by, "alias:券商");
        assert_eq!(items[0].stocks[0].code, "600030");
        assert_eq!(items[1].title, "板块观察");
        assert_eq!(items[1].matched_by, "alias:券商");
    }

    #[test]
    fn stock_terms_match_exact_json_code_only() {
        let (store, a) = fixture();
        let (items, total) = store
            .list_sector_news_matches(&term(SectorNewsKind::Stock, "600030"), None, None, 20, 0)
            .expect("news match");
        assert_eq!(total, 1);
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].id, a);
        assert_eq!(items[0].matched_by, "stock:600030");
    }

    #[test]
    fn case_insensitive_alias_and_special_characters_are_literal() {
        let (store, _) = fixture();
        let (items, total) = store
            .list_sector_news_matches(&term(SectorNewsKind::Alias, "broker"), None, None, 20, 0)
            .expect("news match");
        assert_eq!(total, 1);
        assert_eq!(items[0].title, "BROKER UPDATE");

        let (items, total) = store
            .list_sector_news_matches(&term(SectorNewsKind::Alias, "5%"), None, None, 20, 0)
            .expect("news match");
        assert_eq!(total, 1);
        assert_eq!(items[0].title, "涨幅 5% 的股票");

        let (_, total) = store
            .list_sector_news_matches(&term(SectorNewsKind::Alias, "_"), None, None, 20, 0)
            .expect("news match");
        assert_eq!(total, 1);
        let (items, total) = store
            .list_sector_news_matches(&term(SectorNewsKind::Alias, "%"), None, None, 20, 0)
            .expect("news match");
        assert_eq!(total, 2);
        assert!(items.iter().any(|item| item.title.contains('5')));
        let (_, total) = store
            .list_sector_news_matches(&term(SectorNewsKind::Alias, "\\"), None, None, 20, 0)
            .expect("news match");
        assert_eq!(total, 1);
    }

    #[test]
    fn matched_by_prefers_alias_over_name_over_stock() {
        let (store, a) = fixture();
        let terms = vec![
            SectorNewsTerm {
                kind: SectorNewsKind::Stock,
                text: "600030".to_owned(),
            },
            SectorNewsTerm {
                kind: SectorNewsKind::Alias,
                text: "券商".to_owned(),
            },
        ];
        let (items, _) = store
            .list_sector_news_matches(&terms, None, None, 20, 0)
            .expect("news match");
        let matched = items.iter().find(|item| item.id == a).unwrap();
        assert_eq!(matched.matched_by, "alias:券商");

        let name_terms = term(SectorNewsKind::Name, "市场周报");
        let (items, total) = store
            .list_sector_news_matches(&name_terms, None, None, 20, 0)
            .expect("news match");
        assert_eq!(total, 1);
        assert_eq!(items[0].matched_by, "name:市场周报");
    }

    #[test]
    fn date_range_pagination_and_empty_terms() {
        let (store, a) = fixture();
        let terms = term(SectorNewsKind::Alias, "券商");
        let (items, total) = store
            .list_sector_news_matches(&terms, Some("2026-12-22"), Some("2026-12-23"), 20, 0)
            .expect("news match");
        assert_eq!(total, 1);
        assert_eq!(items[0].id, a);

        let (page1, total) = store
            .list_sector_news_matches(&terms, None, None, 1, 0)
            .expect("page 1");
        let (page2, total2) = store
            .list_sector_news_matches(&terms, None, None, 1, 1)
            .expect("page 2");
        assert_eq!(total, 2);
        assert_eq!(total2, 2);
        assert_eq!(page1.len(), 1);
        assert_eq!(page2.len(), 1);
        assert_ne!(page1[0].id, page2[0].id);

        let (items, total) = store
            .list_sector_news_matches(&[], None, None, 20, 0)
            .expect("no terms");
        assert!(items.is_empty());
        assert_eq!(total, 0);
        let (items, total) = store
            .list_sector_news_matches(&term(SectorNewsKind::Alias, "不存在"), None, None, 20, 0)
            .expect("no match");
        assert!(items.is_empty());
        assert_eq!(total, 0);
    }
}
