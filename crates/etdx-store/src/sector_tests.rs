//! Sector Center storage tests.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use rusqlite::{params, Connection};
use serde_json::json;

use crate::{
    SectorCatalogFilter, SectorCatalogRow, SectorFlowRow, SectorFlowScope, SectorMemberRow,
    SectorOverviewQuery, SectorSnapshotRow, StockResearchReportRow, Store,
};

type Result<T> = crate::Result<T>;

fn store() -> Store {
    match Store::open_in_memory() {
        Ok(store) => store,
        Err(error) => panic!("open in-memory store: {error}"),
    }
}

fn temp_path(name: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    std::env::temp_dir().join(format!("etdx-store-{}-{nanos}-{name}", std::process::id()))
}

fn remove_database(path: &Path) {
    let _ = fs::remove_file(path);
    let _ = fs::remove_file(path.with_extension("db-wal"));
    let _ = fs::remove_file(path.with_extension("db-shm"));
    if let (Some(dir), Some(name)) = (path.parent(), path.file_name().and_then(|n| n.to_str())) {
        let prefix = format!("{name}.pre-v");
        if let Ok(entries) = fs::read_dir(dir) {
            for entry in entries.flatten() {
                if entry.file_name().to_string_lossy().starts_with(&prefix) {
                    let _ = fs::remove_file(entry.path());
                }
            }
        }
    }
}

fn catalog_row(
    sector_id: &str,
    namespace: &str,
    code: &str,
    name: &str,
    category: &str,
) -> SectorCatalogRow {
    SectorCatalogRow {
        sector_id: sector_id.to_owned(),
        source: namespace.to_owned(),
        sector_code: code.to_owned(),
        sector_name: name.to_owned(),
        category: category.to_owned(),
        level: None,
        parent_id: None,
        member_count: None,
        raw_json: Some("{}".to_owned()),
        fetched_at: "2026-12-24T00:00:00.000Z".to_owned(),
        run_id: None,
    }
}

fn member_row(
    sector_id: &str,
    stock_code: &str,
    stock_name: &str,
    source: &str,
    fetched_at: &str,
) -> SectorMemberRow {
    SectorMemberRow {
        sector_id: sector_id.to_owned(),
        stock_code: stock_code.to_owned(),
        stock_name: Some(stock_name.to_owned()),
        exchange: Some("sh".to_owned()),
        weight: None,
        in_date: None,
        source: source.to_owned(),
        raw_json: None,
        fetched_at: fetched_at.to_owned(),
        run_id: None,
    }
}

#[allow(clippy::too_many_arguments)]
fn snapshot_row(
    sector_id: &str,
    trade_date: &str,
    source: &str,
    index_value: Option<f64>,
    change_pct: Option<f64>,
    change_pct_unit: &str,
    fetched_at: &str,
) -> SectorSnapshotRow {
    SectorSnapshotRow {
        sector_id: sector_id.to_owned(),
        trade_date: trade_date.to_owned(),
        source: source.to_owned(),
        index_value,
        change_pct,
        change_pct_unit: change_pct_unit.to_owned(),
        turnover_amount: Some(1_000.0),
        amount_unit: "unknown".to_owned(),
        turnover_rate: None,
        amplitude: None,
        up_count: Some(5),
        down_count: Some(4),
        member_count: Some(9),
        lead_stock_code: None,
        lead_stock_name: None,
        lead_stock_change_pct: None,
        raw_json: Some("{}".to_owned()),
        fetched_at: fetched_at.to_owned(),
        run_id: None,
    }
}

fn flow_row(
    sector_id: &str,
    trade_date: &str,
    source: &str,
    stock_code: &str,
    main_net: Option<f64>,
    extra_json: Option<&str>,
    fetched_at: &str,
) -> SectorFlowRow {
    SectorFlowRow {
        sector_id: sector_id.to_owned(),
        trade_date: trade_date.to_owned(),
        source: source.to_owned(),
        stock_code: stock_code.to_owned(),
        main_net,
        main_net_ratio: None,
        super_large_net: None,
        large_net: None,
        medium_net: None,
        small_net: None,
        main_buy_net: None,
        amount_unit: "unknown".to_owned(),
        ratio_unit: "unknown".to_owned(),
        extra_json: extra_json.map(str::to_owned),
        raw_json: Some("{}".to_owned()),
        fetched_at: fetched_at.to_owned(),
        run_id: None,
    }
}

#[test]
fn sector_catalog_crud_filters_and_minimal_upsert() -> Result<()> {
    let store = store();
    store.upsert_sector_catalog(&catalog_row(
        "tdx:880472",
        "tdx",
        "880472",
        "证券",
        "industry",
    ))?;
    store.upsert_sector_catalog(&catalog_row("em:BK0475", "em", "BK0475", "证券", "concept"))?;
    assert_eq!(
        store
            .get_sector_catalog("tdx:880472")?
            .map(|row| row.sector_name),
        Some("证券".to_owned())
    );

    let mut conflicting = catalog_row("tdx:880472", "tdx", "880472", "覆盖", "other");
    conflicting.member_count = Some(99);
    store.upsert_sector_catalog_minimal(&conflicting)?;
    let existing = store.get_sector_catalog("tdx:880472")?.unwrap();
    assert_eq!(existing.sector_name, "证券");
    assert_eq!(existing.category, "industry");
    store.upsert_sector_catalog_minimal(&catalog_row(
        "kph:1234", "kph", "1234", "光伏", "concept",
    ))?;
    assert!(store.get_sector_catalog("kph:1234")?.is_some());

    let (alias, created) = store.add_sector_alias("tdx:880472", "Broker", Some("简称"))?;
    assert!(created);
    assert_eq!(alias.alias_key, "broker");
    let (_, created) = store.add_sector_alias("tdx:880472", "Broker", Some("更新"))?;
    assert!(!created);
    let (_, created) = store.add_sector_watch("tdx:880472", Some("主线"))?;
    assert!(created);

    let mut filter = SectorCatalogFilter {
        q: Some("broker".to_owned()),
        ..SectorCatalogFilter::default()
    };
    let (items, total) = store.list_sector_catalog(&filter)?;
    assert_eq!(total, 1);
    assert_eq!(items[0].sector_id, "tdx:880472");

    filter.q = Some("证券".to_owned());
    let (items, total) = store.list_sector_catalog(&filter)?;
    assert_eq!(total, 2);
    assert_eq!(items[0].sector_id, "em:BK0475");
    assert_eq!(items[1].sector_id, "tdx:880472");

    filter.q = None;
    filter.source = Some("em".to_owned());
    let (items, total) = store.list_sector_catalog(&filter)?;
    assert_eq!(total, 1);
    assert_eq!(items[0].category, "concept");

    let watched = SectorCatalogFilter {
        watched_only: true,
        ..SectorCatalogFilter::default()
    };
    let (items, total) = store.list_sector_catalog(&watched)?;
    assert_eq!(total, 1);
    assert_eq!(items[0].sector_id, "tdx:880472");

    let page = SectorCatalogFilter {
        limit: 1,
        offset: 1,
        ..SectorCatalogFilter::default()
    };
    let (items, total) = store.list_sector_catalog(&page)?;
    assert_eq!(total, 3);
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].sector_id, "kph:1234");

    let detail = store.get_sector_detail("tdx:880472")?.unwrap();
    assert_eq!(detail.watch.unwrap().note.as_deref(), Some("主线"));
    assert_eq!(detail.aliases.len(), 1);
    assert!(store.get_sector_detail("missing")?.is_none());
    Ok(())
}

#[test]
fn sector_members_replace_and_stock_memberships() -> Result<()> {
    let store = store();
    store.upsert_sector_catalog(&catalog_row(
        "tdx:880472",
        "tdx",
        "880472",
        "证券",
        "industry",
    ))?;
    let members = vec![
        member_row(
            "tdx:880472",
            "600030",
            "中信证券",
            "f10",
            "2026-12-24T00:00:00.000Z",
        ),
        member_row(
            "tdx:880472",
            "600519",
            "贵州茅台",
            "f10",
            "2026-12-24T00:00:00.000Z",
        ),
    ];
    assert_eq!(
        store.replace_sector_members("tdx:880472", "f10", &members)?,
        2
    );
    let (rows, total) = store.list_sector_members("tdx:880472", None, 100, 0)?;
    assert_eq!(total, 2);
    assert_eq!(rows[0].stock_code, "600030");
    let (rows, total) = store.list_sector_members("tdx:880472", Some("中信"), 100, 0)?;
    assert_eq!(total, 1);
    assert_eq!(rows[0].stock_code, "600030");
    let (_, total) = store.list_sector_members("tdx:880472", Some("6005"), 100, 0)?;
    assert_eq!(total, 1);
    let (_, total) = store.list_sector_members("tdx:880472", Some("证券"), 100, 0)?;
    assert_eq!(total, 2);

    let membership = store.list_sectors_for_stock("600030")?;
    assert_eq!(membership.len(), 1);
    assert_eq!(membership[0].sector_name, "证券");
    assert_eq!(membership[0].source, "tdx");
    assert_eq!(membership[0].category, "industry");
    assert!(!membership[0].as_of.is_empty());
    assert!(store.list_sectors_for_stock("999999")?.is_empty());

    let one = vec![member_row(
        "tdx:880472",
        "601318",
        "中国平安",
        "f10",
        "2026-12-24T01:00:00.000Z",
    )];
    assert_eq!(store.replace_sector_members("tdx:880472", "f10", &one)?, 1);
    let (rows, total) = store.list_sector_members("tdx:880472", None, 100, 0)?;
    assert_eq!(total, 1);
    assert_eq!(rows[0].stock_code, "601318");

    assert_eq!(store.replace_sector_members("tdx:880472", "f10", &[])?, 0);
    let (_, total) = store.list_sector_members("tdx:880472", None, 100, 0)?;
    assert_eq!(total, 1);
    Ok(())
}

#[test]
fn sector_series_picks_one_source_and_dedupes_dates() -> Result<()> {
    let store = store();
    store.upsert_sector_catalog(&catalog_row(
        "tdx:880472",
        "tdx",
        "880472",
        "证券",
        "industry",
    ))?;
    for (date, index) in [
        ("2026-12-20", 100.0),
        ("2026-12-21", 101.0),
        ("2026-12-22", 102.0),
        ("2026-12-23", 103.0),
    ] {
        store.upsert_sector_snapshot(&snapshot_row(
            "tdx:880472",
            date,
            "f10",
            Some(index),
            None,
            "unknown",
            "2026-12-24T00:00:00.000Z",
        ))?;
    }
    for (date, pct) in [
        ("2026-12-21", 1.0),
        ("2026-12-22", 2.0),
        ("2026-12-23", 3.0),
    ] {
        store.upsert_sector_snapshot(&snapshot_row(
            "tdx:880472",
            date,
            "em",
            None,
            Some(pct),
            "percent_points",
            "2026-12-24T00:00:00.000Z",
        ))?;
    }
    for date in [
        "2026-12-15",
        "2026-12-16",
        "2026-12-17",
        "2026-12-18",
        "2026-12-19",
    ] {
        store.upsert_sector_snapshot(&snapshot_row(
            "tdx:880472",
            date,
            "tdx",
            Some(500.0),
            None,
            "unknown",
            "2026-12-24T00:00:00.000Z",
        ))?;
    }

    let series = store.list_sector_series("tdx:880472", "2026-12-23", 2, None)?;
    assert_eq!(series.series_source.as_deref(), Some("f10"));
    assert_eq!(series.series.len(), 2);
    assert_eq!(series.series[0].trade_date, "2026-12-23");
    assert_eq!(series.series[1].trade_date, "2026-12-22");
    assert!(series.series.iter().all(|point| point.source == "f10"));
    assert_eq!(series.chart_metric.as_deref(), Some("index_value"));
    assert!(series.available_sources.contains(&"em".to_owned()));
    assert!(series.available_sources.contains(&"tdx".to_owned()));

    let em = store.list_sector_series("tdx:880472", "2026-12-23", 2, Some("em"))?;
    assert_eq!(em.series_source.as_deref(), Some("em"));
    assert_eq!(em.chart_metric.as_deref(), Some("change_pct"));
    assert_eq!(em.series[0].change_pct, Some(3.0));
    assert_eq!(em.series[0].change_pct_unit, "percent_points");

    let tdx_only = store.list_sector_series("tdx:880472", "2026-12-23", 7, Some("tdx"))?;
    assert_eq!(tdx_only.series_source, None);
    assert!(tdx_only.series.is_empty());

    let cutoff = store.list_sector_series("tdx:880472", "2026-12-21", 7, None)?;
    assert_eq!(cutoff.series_source.as_deref(), Some("f10"));
    assert_eq!(cutoff.series.len(), 2);
    assert_eq!(cutoff.series[0].trade_date, "2026-12-21");
    assert_eq!(cutoff.series[0].index_value, Some(101.0));

    store.upsert_sector_catalog(&catalog_row(
        "tdx:880475",
        "tdx",
        "880475",
        "银行",
        "industry",
    ))?;
    store.upsert_sector_snapshot(&snapshot_row(
        "tdx:880475",
        "2026-12-23",
        "f10",
        Some(1.0),
        None,
        "unknown",
        "2026-12-24T00:00:00.000Z",
    ))?;
    for date in ["2026-12-22", "2026-12-23"] {
        store.upsert_sector_snapshot(&snapshot_row(
            "tdx:880475",
            date,
            "em",
            Some(2.0),
            None,
            "unknown",
            "2026-12-24T00:00:00.000Z",
        ))?;
    }
    let chosen = store.list_sector_series("tdx:880475", "2026-12-23", 7, None)?;
    assert_eq!(chosen.series_source.as_deref(), Some("em"));
    assert_eq!(chosen.series.len(), 2);

    let snapshots =
        store.list_sector_snapshots("tdx:880472", Some("2026-12-21"), Some("2026-12-22"), 10)?;
    assert_eq!(snapshots.len(), 4);
    assert!(snapshots
        .iter()
        .all(|row| row.trade_date.as_str() <= "2026-12-22"));
    assert!(snapshots
        .iter()
        .any(|row| row.trade_date == "2026-12-21" && row.source == "em"));
    Ok(())
}

#[test]
fn sector_flow_series_scope_and_single_source() -> Result<()> {
    let store = store();
    store.upsert_sector_catalog(&catalog_row(
        "tdx:880472",
        "tdx",
        "880472",
        "证券",
        "industry",
    ))?;
    for (date, net) in [
        ("2026-12-20", 1.0),
        ("2026-12-21", 2.0),
        ("2026-12-22", 3.0),
        ("2026-12-23", 4.0),
    ] {
        store.upsert_sector_flow(&flow_row(
            "tdx:880472",
            date,
            "f10",
            "",
            Some(net),
            (date == "2026-12-23").then_some(r#"{"N006":123}"#),
            "2026-12-24T00:00:00.000Z",
        ))?;
    }
    store.upsert_sector_flow(&flow_row(
        "tdx:880472",
        "2026-12-23",
        "em",
        "",
        Some(99.0),
        None,
        "2026-12-24T00:00:00.000Z",
    ))?;
    for (date, code, net) in [
        ("2026-12-22", "600030", 10.0),
        ("2026-12-23", "600030", 11.0),
        ("2026-12-23", "600519", 20.0),
    ] {
        store.upsert_sector_flow(&flow_row(
            "tdx:880472",
            date,
            "money_flow.daily",
            code,
            Some(net),
            Some(r#"{"x":1}"#),
            "2026-12-24T00:00:00.000Z",
        ))?;
    }

    let sector_series = store.list_sector_flow_series(
        "tdx:880472",
        SectorFlowScope::Sector,
        "2026-12-23",
        2,
        None,
    )?;
    assert_eq!(sector_series.flow_source.as_deref(), Some("f10"));
    assert_eq!(sector_series.series.len(), 2);
    assert_eq!(sector_series.series[0].trade_date, "2026-12-23");
    assert_eq!(sector_series.series[0].main_net, Some(4.0));
    assert_eq!(
        sector_series.series[0].extra_json.as_deref(),
        Some(r#"{"N006":123}"#)
    );
    assert_eq!(sector_series.series[1].main_net, Some(3.0));

    let em_series = store.list_sector_flow_series(
        "tdx:880472",
        SectorFlowScope::Sector,
        "2026-12-23",
        7,
        Some("em"),
    )?;
    assert_eq!(em_series.flow_source.as_deref(), Some("em"));
    assert_eq!(em_series.series.len(), 1);
    assert_eq!(em_series.series[0].main_net, Some(99.0));

    let member_series = store.list_sector_flow_series(
        "tdx:880472",
        SectorFlowScope::Member,
        "2026-12-23",
        2,
        None,
    )?;
    assert_eq!(
        member_series.flow_source.as_deref(),
        Some("money_flow.daily")
    );
    assert_eq!(member_series.series.len(), 3);
    assert!(member_series
        .series
        .iter()
        .all(|point| !point.stock_code.is_empty()));
    assert_eq!(member_series.series[0].trade_date, "2026-12-23");
    assert_eq!(member_series.series[0].stock_code, "600030");

    let no_member_f10 = store.list_sector_flow_series(
        "tdx:880472",
        SectorFlowScope::Member,
        "2026-12-23",
        7,
        Some("f10"),
    )?;
    assert_eq!(no_member_f10.flow_source, None);

    let flows = store.list_sector_flows(
        "tdx:880472",
        SectorFlowScope::Sector,
        Some("2026-12-21"),
        Some("2026-12-22"),
        10,
    )?;
    assert_eq!(flows.len(), 2);
    assert_eq!(flows[0].trade_date, "2026-12-22");
    assert_eq!(flows[1].trade_date, "2026-12-21");

    let member_flows = store.list_sector_flows(
        "tdx:880472",
        SectorFlowScope::Member,
        Some("2026-12-23"),
        Some("2026-12-23"),
        10,
    )?;
    assert_eq!(member_flows.len(), 2);
    Ok(())
}

#[test]
fn sector_overview_sorts_filters_and_pages_in_sql() -> Result<()> {
    let store = store();
    for row in [
        catalog_row("tdx:880472", "tdx", "880472", "证券", "industry"),
        catalog_row("tdx:880475", "tdx", "880475", "银行", "industry"),
        catalog_row("em:BK0475", "em", "BK0475", "半导体", "concept"),
        catalog_row("kph:1234", "kph", "1234", "光伏", "concept"),
    ] {
        store.upsert_sector_catalog(&row)?;
    }
    store.add_sector_watch("tdx:880472", Some("主线"))?;
    store.add_sector_watch("em:BK0475", None)?;
    store.add_sector_alias("tdx:880472", "券商", None)?;

    for (date, index, pct) in [("2026-12-22", 100.0, 2.5), ("2026-12-23", 101.0, 4.0)] {
        store.upsert_sector_snapshot(&snapshot_row(
            "tdx:880472",
            date,
            "f10",
            Some(index),
            Some(pct),
            "percent_points",
            "2026-12-24T00:00:00.000Z",
        ))?;
    }
    store.upsert_sector_snapshot(&snapshot_row(
        "tdx:880472",
        "2026-12-23",
        "em",
        Some(200.0),
        Some(9.9),
        "unknown",
        "2026-12-24T00:00:00.000Z",
    ))?;
    store.upsert_sector_snapshot(&snapshot_row(
        "tdx:880475",
        "2026-12-23",
        "f10",
        Some(50.0),
        Some(5.0),
        "percent_points",
        "2026-12-24T00:00:00.000Z",
    ))?;
    store.upsert_sector_snapshot(&snapshot_row(
        "em:BK0475",
        "2026-12-23",
        "em",
        Some(300.0),
        Some(-1.0),
        "unknown",
        "2026-12-24T00:00:00.000Z",
    ))?;
    for (sector, date, net) in [
        ("tdx:880472", "2026-12-22", 5.0),
        ("tdx:880472", "2026-12-23", 10.0),
        ("tdx:880475", "2026-12-23", 20.0),
        ("em:BK0475", "2026-12-23", -3.0),
    ] {
        store.upsert_sector_flow(&flow_row(
            sector,
            date,
            if sector.starts_with("em") {
                "em"
            } else {
                "f10"
            },
            "",
            Some(net),
            None,
            "2026-12-24T00:00:00.000Z",
        ))?;
    }

    let by_pct = SectorOverviewQuery {
        sort: "change_pct".to_owned(),
        ..SectorOverviewQuery::new("2026-12-23")
    };
    let (rows, total) = store.list_sector_overview(&by_pct)?;
    assert_eq!(total, 4);
    let ids: Vec<&str> = rows.iter().map(|row| row.sector_id.as_str()).collect();
    assert_eq!(
        ids,
        vec!["tdx:880475", "tdx:880472", "em:BK0475", "kph:1234"]
    );
    let sec = &rows[1];
    assert!(sec.watched);
    assert_eq!(sec.aliases, vec!["券商".to_owned()]);
    assert_eq!(sec.series_source.as_deref(), Some("f10"));
    assert_eq!(sec.latest.as_ref().unwrap().change_pct, Some(4.0));
    assert_eq!(sec.seven_day.len(), 2);
    assert_eq!(sec.flow_source.as_deref(), Some("f10"));
    assert_eq!(sec.flow_latest.as_ref().unwrap().main_net, Some(10.0));

    let by_net = SectorOverviewQuery {
        sort: "main_net".to_owned(),
        ..SectorOverviewQuery::new("2026-12-23")
    };
    let (rows, _) = store.list_sector_overview(&by_net)?;
    let ids: Vec<&str> = rows.iter().map(|row| row.sector_id.as_str()).collect();
    assert_eq!(
        ids,
        vec!["tdx:880475", "tdx:880472", "em:BK0475", "kph:1234"]
    );

    let (rows, _) = store.list_sector_overview(&SectorOverviewQuery::new("2026-12-23"))?;
    let ids: Vec<&str> = rows.iter().map(|row| row.sector_id.as_str()).collect();
    assert_eq!(
        ids,
        vec!["em:BK0475", "tdx:880472", "kph:1234", "tdx:880475"]
    );

    let by_date = SectorOverviewQuery {
        sort: "date".to_owned(),
        ..SectorOverviewQuery::new("2026-12-23")
    };
    let (rows, _) = store.list_sector_overview(&by_date)?;
    assert_eq!(rows.last().unwrap().sector_id, "kph:1234");

    let aliased = SectorOverviewQuery {
        q: Some("券商".to_owned()),
        ..SectorOverviewQuery::new("2026-12-23")
    };
    let (rows, total) = store.list_sector_overview(&aliased)?;
    assert_eq!(total, 1);
    assert_eq!(rows[0].sector_id, "tdx:880472");

    let tdx_em = SectorOverviewQuery {
        namespace: Some("tdx".to_owned()),
        source: Some("em".to_owned()),
        limit: 1,
        offset: 1,
        sort: "name".to_owned(),
        ..SectorOverviewQuery::new("2026-12-23")
    };
    let (rows, total) = store.list_sector_overview(&tdx_em)?;
    assert_eq!(total, 2);
    assert_eq!(rows.len(), 1);
    assert!(rows[0].sector_id.starts_with("tdx:"));
    let (all_tdx_em, _) = store.list_sector_overview(&SectorOverviewQuery {
        namespace: Some("tdx".to_owned()),
        source: Some("em".to_owned()),
        sort: "date".to_owned(),
        ..SectorOverviewQuery::new("2026-12-23")
    })?;
    let sec = all_tdx_em
        .iter()
        .find(|row| row.sector_id == "tdx:880472")
        .unwrap();
    assert_eq!(sec.series_source.as_deref(), Some("em"));
    assert_eq!(sec.latest.as_ref().unwrap().change_pct, Some(9.9));
    assert!(sec.seven_day.iter().all(|point| point.source == "em"));

    let watched_only = SectorOverviewQuery {
        watched: Some(true),
        ..SectorOverviewQuery::new("2026-12-23")
    };
    let (_, total) = store.list_sector_overview(&watched_only)?;
    assert_eq!(total, 2);
    let unwatched = SectorOverviewQuery {
        watched: Some(false),
        ..SectorOverviewQuery::new("2026-12-23")
    };
    let (_, total) = store.list_sector_overview(&unwatched)?;
    assert_eq!(total, 2);
    Ok(())
}

#[test]
fn sector_watchlist_alias_counts_recent_and_prune() -> Result<()> {
    let store = store();
    for row in [
        catalog_row("tdx:000001", "tdx", "000001", "甲", "concept"),
        catalog_row("tdx:000002", "tdx", "000002", "乙", "concept"),
        catalog_row("tdx:000003", "tdx", "000003", "丙", "concept"),
    ] {
        store.upsert_sector_catalog(&row)?;
    }

    let (first, created) = store.add_sector_watch("tdx:000001", Some("观察"))?;
    assert!(created);
    let (second, created) = store.add_sector_watch("tdx:000001", Some("更新观察"))?;
    assert!(!created);
    assert_eq!(second.created_at, first.created_at);
    assert_eq!(second.note.as_deref(), Some("更新观察"));
    assert_eq!(store.list_sector_watch()?.len(), 1);
    assert!(store.get_sector_watch("tdx:000001")?.is_some());
    assert!(store.remove_sector_watch("tdx:000001")?);
    assert!(!store.remove_sector_watch("tdx:000001")?);
    assert_eq!(store.list_sector_watch()?.len(), 0);

    let (alias, created) = store.add_sector_alias("tdx:000001", " 券商/龙头 ", Some("a"))?;
    assert!(created);
    assert_eq!(alias.alias_key, "券商/龙头");
    assert_eq!(alias.alias, "券商/龙头");
    let (_, created) = store.add_sector_alias("tdx:000001", "券商/龙头", Some("b"))?;
    assert!(!created);
    store.add_sector_alias("tdx:000002", "券商/龙头", None)?;
    store.add_sector_alias("tdx:000003", "BROKER", None)?;
    assert_eq!(
        store.find_sectors_by_alias_key("broker")?[0].sector_id,
        "tdx:000003"
    );
    assert_eq!(store.find_sectors_by_alias_key("券商/龙头")?.len(), 2);
    assert_eq!(store.list_all_sector_aliases()?.len(), 3);
    assert_eq!(store.list_sector_aliases("tdx:000001")?.len(), 1);
    assert!(store.remove_sector_alias("tdx:000001", "券商/龙头")?);
    assert!(!store.remove_sector_alias("tdx:000001", "券商/龙头")?);

    store.replace_sector_members(
        "tdx:000001",
        "f10",
        &[member_row(
            "tdx:000001",
            "600030",
            "中信证券",
            "f10",
            "2026-12-24T00:00:00.000Z",
        )],
    )?;
    store.upsert_sector_snapshot(&snapshot_row(
        "tdx:000001",
        "2026-12-20",
        "f10",
        Some(1.0),
        None,
        "unknown",
        "2026-12-20T10:00:00.000Z",
    ))?;
    store.upsert_sector_snapshot(&snapshot_row(
        "tdx:000001",
        "2026-12-22",
        "f10",
        Some(2.0),
        None,
        "unknown",
        "2026-12-22T10:00:00.000Z",
    ))?;
    store.upsert_sector_snapshot(&snapshot_row(
        "tdx:000002",
        "2026-12-22",
        "f10",
        Some(3.0),
        None,
        "unknown",
        "2026-12-21T10:00:00.000Z",
    ))?;
    store.upsert_sector_snapshot(&snapshot_row(
        "tdx:000003",
        "2026-12-23",
        "f10",
        Some(4.0),
        None,
        "unknown",
        "2026-12-23T10:00:00.000Z",
    ))?;
    store.upsert_sector_flow(&flow_row(
        "tdx:000001",
        "2026-12-20",
        "f10",
        "",
        Some(1.0),
        None,
        "2026-12-20T10:00:00.000Z",
    ))?;
    store.upsert_sector_flow(&flow_row(
        "tdx:000001",
        "2026-12-22",
        "f10",
        "",
        Some(2.0),
        None,
        "2026-12-22T10:00:00.000Z",
    ))?;

    store.add_sector_watch("tdx:000003", None)?;
    let counts = store.sector_counts()?;
    assert_eq!(counts.catalog, 3);
    assert_eq!(counts.members, 1);
    assert_eq!(counts.snapshots, 4);
    assert_eq!(counts.flows, 2);
    assert_eq!(counts.watchlist, 1);
    assert_eq!(counts.aliases, 2);
    assert_eq!(
        counts.last_snapshot_at.as_deref(),
        Some("2026-12-23T10:00:00.000Z")
    );
    assert_eq!(
        counts.last_flow_at.as_deref(),
        Some("2026-12-22T10:00:00.000Z")
    );

    assert_eq!(
        store.list_recent_sector_ids(10, false)?,
        vec![
            "tdx:000003".to_owned(),
            "tdx:000001".to_owned(),
            "tdx:000002".to_owned()
        ]
    );
    assert_eq!(
        store.list_recent_sector_ids(2, false)?,
        vec!["tdx:000003".to_owned(), "tdx:000001".to_owned()]
    );
    assert_eq!(
        store.list_recent_sector_ids(10, true)?,
        vec!["tdx:000001".to_owned(), "tdx:000002".to_owned()]
    );
    assert!(store.list_recent_sector_ids(0, false)?.is_empty());

    assert_eq!(store.prune_sector_snapshots_before("2026-12-22")?, 1);
    assert_eq!(
        store
            .list_sector_snapshots("tdx:000001", None, None, 10)?
            .len(),
        1
    );
    assert_eq!(store.prune_sector_flows_before("2026-12-22")?, 1);
    assert_eq!(
        store
            .list_sector_flows("tdx:000001", SectorFlowScope::Sector, None, None, 10)?
            .len(),
        1
    );
    Ok(())
}

#[test]
fn upgrading_v39_adds_sector_tables_without_touching_stock_v39() -> Result<()> {
    let path = temp_path("migrate-v40.db");
    {
        let store = Store::open(&path)?;
        store.upsert_f10_document(
            "000034",
            "CWServ.tdxf10_gg_gszx",
            "gsyj",
            &json!({"entry": "CWServ.tdxf10_gg_gszx", "result_sets": []}),
            "2026-12-24T00:00:00.000Z",
            None,
        )?;
        store.upsert_stock_research_report(&StockResearchReportRow {
            code: "000034".to_owned(),
            row_key: "T011:1".to_owned(),
            detail_id: Some("1".to_owned()),
            title: Some("研报".to_owned()),
            rating: Some("买入".to_owned()),
            analyst: Some("研究员".to_owned()),
            report_date: Some("2026-05-05".to_owned()),
            server_flag: None,
            attachment: None,
            query_key: "q1:r".to_owned(),
            source: "f10.company_news:gsyj".to_owned(),
            fetched_at: "2026-12-24T00:00:00.000Z".to_owned(),
            run_id: Some(1),
            raw_json: "{}".to_owned(),
        })?;
        store.upsert_sector_catalog(&catalog_row(
            "tdx:880472",
            "tdx",
            "880472",
            "证券",
            "industry",
        ))?;
    }
    {
        let conn = Connection::open(&path)?;
        conn.execute_batch(
            "DROP TABLE sector_members;
             DROP TABLE sector_snapshots;
             DROP TABLE sector_flows;
             DROP TABLE sector_watchlist;
             DROP TABLE sector_aliases;
             DROP TABLE sector_catalog;
             DELETE FROM dataset_expectations WHERE dataset_prefix = 'sector.';
             PRAGMA user_version = 39;",
        )?;
    }
    let upgraded = Store::open(&path)?;
    assert_eq!(crate::schema::SCHEMA_VERSION, 40);
    assert_eq!(upgraded.schema_version()?, 40);
    assert!(upgraded
        .get_f10_document("000034", "CWServ.tdxf10_gg_gszx", "gsyj")?
        .is_some());
    assert_eq!(
        upgraded.list_stock_research_reports("000034", 10, 0)?.len(),
        1
    );
    assert!(upgraded.get_sector_catalog("tdx:880472")?.is_none());
    upgraded.upsert_sector_catalog(&catalog_row(
        "tdx:880472",
        "tdx",
        "880472",
        "证券",
        "industry",
    ))?;
    upgraded.migrate()?;
    assert!(upgraded.get_sector_catalog("tdx:880472")?.is_some());
    drop(upgraded);

    let mut backup_name = path.clone().into_os_string();
    backup_name.push(".pre-v39.bak");
    let backup = PathBuf::from(backup_name);
    assert!(backup.exists());
    {
        let backup_conn = Connection::open(&backup)?;
        let backup_version: i64 =
            backup_conn.query_row("PRAGMA user_version", [], |row| row.get(0))?;
        assert_eq!(backup_version, 39);
        let sector_exists: i64 = backup_conn.query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' \
             AND name = 'sector_catalog'",
            [],
            |row| row.get(0),
        )?;
        assert_eq!(sector_exists, 0);
        let stock_exists: i64 = backup_conn.query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' \
             AND name = 'stock_research_reports'",
            [],
            |row| row.get(0),
        )?;
        assert_eq!(stock_exists, 1);
    }

    let conn = Connection::open(&path)?;
    for table in [
        "sector_catalog",
        "sector_members",
        "sector_snapshots",
        "sector_flows",
        "sector_watchlist",
        "sector_aliases",
    ] {
        let count: i64 = conn.query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = ?1",
            params![table],
            |row| row.get(0),
        )?;
        assert_eq!(count, 1, "missing table {table}");
    }
    for index in [
        "idx_sector_catalog_category",
        "idx_sector_catalog_name",
        "idx_sector_members_stock",
        "idx_sector_members_fetched",
        "idx_sector_snapshots_date",
        "idx_sector_flows_sector_date",
        "idx_sector_flows_stock_date",
        "idx_sector_aliases_sector",
    ] {
        let count: i64 = conn.query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE type = 'index' AND name = ?1",
            params![index],
            |row| row.get(0),
        )?;
        assert_eq!(count, 1, "missing index {index}");
    }
    let expectation: (i64, i64) = conn.query_row(
        "SELECT max_lag_hours, stale_lag_hours FROM dataset_expectations \
         WHERE dataset_prefix = 'sector.'",
        [],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    assert_eq!(expectation, (24, 72));
    let research: i64 = conn.query_row(
        "SELECT COUNT(*) FROM stock_research_reports WHERE code = '000034'",
        [],
        |row| row.get(0),
    )?;
    assert_eq!(research, 1);
    drop(conn);
    remove_database(&path);
    Ok(())
}

#[test]
fn sector_series_window_is_shared_across_sources_and_keeps_gaps_null() -> Result<()> {
    let store = store();
    store.upsert_sector_catalog(&catalog_row(
        "tdx:990001",
        "tdx",
        "990001",
        "共享窗口",
        "industry",
    ))?;
    for date in [
        "2026-12-10",
        "2026-12-11",
        "2026-12-12",
        "2026-12-13",
        "2026-12-14",
        "2026-12-15",
        "2026-12-16",
    ] {
        store.upsert_sector_snapshot(&snapshot_row(
            "tdx:990001",
            date,
            "f10",
            Some(100.0),
            None,
            "unknown",
            "2026-12-17T00:00:00.000Z",
        ))?;
    }
    for date in [
        "2026-12-17",
        "2026-12-18",
        "2026-12-19",
        "2026-12-20",
        "2026-12-21",
        "2026-12-22",
        "2026-12-23",
    ] {
        store.upsert_sector_snapshot(&snapshot_row(
            "tdx:990001",
            date,
            "em",
            Some(200.0),
            Some(1.0),
            "unknown",
            "2026-12-24T00:00:00.000Z",
        ))?;
    }
    let series = store.list_sector_series("tdx:990001", "2026-12-23", 7, None)?;
    assert_eq!(series.series_source.as_deref(), Some("em"));
    assert_eq!(series.series.len(), 7);
    assert!(series.series.iter().all(|point| point.source == "em"));
    assert!(series
        .series
        .iter()
        .all(|point| point.index_value == Some(200.0)));
    assert_eq!(series.series.last().unwrap().trade_date, "2026-12-17");
    assert!(!series
        .series
        .iter()
        .any(|point| point.trade_date.as_str() < "2026-12-17"));

    // A source missing a shared-window date keeps an explicit NULL slot rather
    // than stretching the window to older rows of that source.
    store.upsert_sector_catalog(&catalog_row(
        "tdx:990002",
        "tdx",
        "990002",
        "缺口",
        "industry",
    ))?;
    for (date, source, index) in [
        ("2026-12-20", "f10", 10.0),
        ("2026-12-23", "f10", 13.0),
        ("2026-12-22", "em", 20.0),
    ] {
        store.upsert_sector_snapshot(&snapshot_row(
            "tdx:990002",
            date,
            source,
            Some(index),
            None,
            "unknown",
            "2026-12-24T00:00:00.000Z",
        ))?;
    }
    let gap = store.list_sector_series("tdx:990002", "2026-12-23", 7, None)?;
    assert_eq!(gap.series_source.as_deref(), Some("f10"));
    let dates: Vec<&str> = gap
        .series
        .iter()
        .map(|point| point.trade_date.as_str())
        .collect();
    assert_eq!(dates, vec!["2026-12-23", "2026-12-22", "2026-12-20"]);
    assert_eq!(gap.series[0].index_value, Some(13.0));
    assert_eq!(gap.series[1].index_value, None);
    assert_eq!(gap.series[1].change_pct, None);
    assert_eq!(gap.series[1].source, "f10");
    assert_eq!(gap.series[2].index_value, Some(10.0));

    // Flow series uses the same shared window for source selection.
    store.upsert_sector_flow(&flow_row(
        "tdx:990001",
        "2026-12-15",
        "f10",
        "",
        Some(1.0),
        None,
        "2026-12-16T00:00:00.000Z",
    ))?;
    for (date, net) in [("2026-12-22", 2.0), ("2026-12-23", 3.0)] {
        store.upsert_sector_flow(&flow_row(
            "tdx:990001",
            date,
            "em",
            "",
            Some(net),
            None,
            "2026-12-24T00:00:00.000Z",
        ))?;
    }
    let flows = store.list_sector_flow_series(
        "tdx:990001",
        SectorFlowScope::Sector,
        "2026-12-23",
        2,
        None,
    )?;
    assert_eq!(flows.flow_source.as_deref(), Some("em"));
    assert_eq!(flows.series.len(), 2);
    assert!(flows.series.iter().all(|point| point.source == "em"));
    Ok(())
}

#[test]
fn sector_lists_filter_and_page_in_sql_beyond_two_thousand_rows() -> Result<()> {
    let store = store();
    store.upsert_sector_catalog(&catalog_row(
        "tdx:990003",
        "tdx",
        "990003",
        "大板块",
        "industry",
    ))?;
    let fetched = "2026-12-24T00:00:00.000Z";
    let em_members: Vec<SectorMemberRow> = (0..5)
        .map(|index| {
            member_row(
                "tdx:990003",
                &format!("zz{:04}", index),
                "EM",
                "em",
                fetched,
            )
        })
        .collect();
    store.replace_sector_members("tdx:990003", "em", &em_members)?;
    let f10_members: Vec<SectorMemberRow> = (0..2105)
        .map(|index| {
            member_row(
                "tdx:990003",
                &format!("{:06}", 600000 + index),
                "F10",
                "f10",
                fetched,
            )
        })
        .collect();
    store.replace_sector_members("tdx:990003", "f10", &f10_members)?;
    let (em_rows, em_total) =
        store.list_sector_members_paged("tdx:990003", None, Some("em"), 10, 0)?;
    assert_eq!(em_total, 5);
    assert_eq!(em_rows.len(), 5);
    let (tail, total) =
        store.list_sector_members_paged("tdx:990003", None, Some("f10"), 10, 2100)?;
    assert_eq!(total, 2105);
    assert_eq!(tail.len(), 5);
    assert_eq!(tail[0].stock_code, "602100");

    let flow_rows: Vec<SectorFlowRow> = (0..300)
        .flat_map(|stock| {
            (1..=7).map(move |day| {
                flow_row(
                    "tdx:990003",
                    &format!("2026-12-{:02}", 16 + day),
                    "money_flow.daily",
                    &format!("{:06}", 600000 + stock),
                    Some(1.0),
                    None,
                    fetched,
                )
            })
        })
        .collect();
    for row in &flow_rows {
        store.upsert_sector_flow(row)?;
    }
    let flows = store.list_sector_flows_filtered(
        "tdx:990003",
        SectorFlowScope::Member,
        Some("money_flow.daily"),
        Some("2026-12-16"),
        Some("2026-12-23"),
        10,
        2095,
    )?;
    assert_eq!(flows.len(), 5);
    assert!(flows.iter().all(|row| row.source == "money_flow.daily"));

    let snapshots: Vec<SectorSnapshotRow> = (0..2105)
        .map(|index| {
            snapshot_row(
                "tdx:990003",
                &format!("{:04}-12-31", 2000 + index),
                "f10",
                Some(index as f64),
                None,
                "unknown",
                fetched,
            )
        })
        .collect();
    for row in &snapshots {
        store.upsert_sector_snapshot(row)?;
    }
    let tail = store.list_sector_snapshots_windowed(
        "tdx:990003",
        Some("f10"),
        None,
        Some("9999-12-31"),
        None,
        10,
        2100,
    )?;
    assert_eq!(tail.len(), 5);
    assert!(tail.iter().all(|row| row.source == "f10"));
    let bounded = store.list_sector_snapshots_windowed(
        "tdx:990003",
        None,
        None,
        Some("2010-12-31"),
        Some(7),
        100,
        0,
    )?;
    assert_eq!(bounded.len(), 7);
    assert!(bounded
        .iter()
        .all(|row| row.trade_date.as_str() <= "2010-12-31"));
    Ok(())
}
