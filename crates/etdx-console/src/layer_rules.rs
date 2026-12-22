//! Diagnostic draft rules for T2–T4 layer facts (R-L / R-T / R-S-01..02).
//!
//! Read-only and deterministic: this module never writes facts, never changes
//! the P0 action/gate decision and never calls an external model. Every rule
//! result carries an explicit status plus evidence and missing inputs or
//! definitions; missing or unavailable data is reported as UNKNOWN, never as
//! an implicit pass. Rule definitions and draft defaults are versioned and
//! remain calibration-pending until explicitly promoted into the gating layer.

use std::collections::{BTreeMap, BTreeSet};

use etdx_store::{NewHighLeaderDailyFact, StockLimitDailyFact, ThemeDailyFact};
use serde::Serialize;
use serde_json::{json, Value};

use crate::clock::parse_iso_utc;

pub const LAYER_RULE_VERSION: &str = "layer-rules-draft-2026-12-22.1";
pub const LAYER_PARAM_VERSION: &str = "layer-params-draft-2026-12-22.1";

const ATTACK_KEYWORDS: &[&str] = &[
    "半导体",
    "芯片",
    "算力",
    "人工智能",
    "AI",
    "机器人",
    "软件",
    "通信",
    "消费电子",
    "科技",
];
const DEFENSE_KEYWORDS: &[&str] = &[
    "医药",
    "农业",
    "消费",
    "食品",
    "白酒",
    "影视",
    "传媒",
    "银行",
    "公用事业",
];
const SUDDEN_KEYWORDS: &[&str] = &["石油", "资源", "黄金", "军工", "稀土"];

#[derive(Debug, Clone)]
pub struct LayerRuleParams {
    pub attack_keywords: &'static [&'static str],
    pub defense_keywords: &'static [&'static str],
    pub sudden_keywords: &'static [&'static str],
    /// R-L-03 minimum turnover for primary cluster / top theme (万亿).
    pub capacity_min_wan_yi: f64,
    /// R-L-04 minimum dates with turnover in each monthly bucket.
    pub retreat_month_min_days: usize,
    /// R-T-01 minimum theme limit-up count for "共同表现".
    pub common_min_limit_up_count: i64,
    /// R-T-02 lookback sessions for stage classification.
    pub stage_lookback_sessions: usize,
    /// R-T-03 disabled by default per the documented experience-only caveat.
    pub water_level_enabled: bool,
    pub water_lookback_sessions: usize,
    pub water_extreme_high_wan_yi: f64,
    pub water_mid_high_wan_yi: f64,
    pub water_mid_low_wan_yi: f64,
    pub water_retreat_shift_wan_yi: f64,
    /// R-T-04 draft thresholds.
    pub ladder_drop_min: i64,
    pub one_day_min_prior_limit_up: i64,
    pub one_day_max_followup_limit_up: i64,
    pub smash_turnover_drop_pct: f64,
    /// R-S-01 default six windows; the conflicting 3-day window is not used.
    pub leader_windows: &'static [usize],
    pub leader_short_share: f64,
    pub leader_long_share: f64,
    /// R-S-02 draft eligible thresholds.
    pub promotion_1to2_min: f64,
    pub promotion_2to3_min: f64,
}

impl Default for LayerRuleParams {
    fn default() -> Self {
        Self {
            attack_keywords: ATTACK_KEYWORDS,
            defense_keywords: DEFENSE_KEYWORDS,
            sudden_keywords: SUDDEN_KEYWORDS,
            capacity_min_wan_yi: 0.05,
            retreat_month_min_days: 2,
            common_min_limit_up_count: 2,
            stage_lookback_sessions: 10,
            water_level_enabled: false,
            water_lookback_sessions: 20,
            water_extreme_high_wan_yi: 3.5,
            water_mid_high_wan_yi: 2.5,
            water_mid_low_wan_yi: 2.0,
            water_retreat_shift_wan_yi: 0.4,
            ladder_drop_min: 1,
            one_day_min_prior_limit_up: 2,
            one_day_max_followup_limit_up: 0,
            smash_turnover_drop_pct: 30.0,
            leader_windows: &[5, 10, 15, 20, 30, 60],
            leader_short_share: 0.6,
            leader_long_share: 0.2,
            promotion_1to2_min: 0.20,
            promotion_2to3_min: 0.30,
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct MarketContext {
    /// Target-date T1 turnover (万亿), if available.
    pub turnover_wan_yi: Option<f64>,
    pub previous_turnover_wan_yi: Option<f64>,
    /// Whether the P0 phase for target date is EBB (退潮).
    pub retreat: Option<bool>,
}

#[derive(Debug, Clone, Serialize)]
pub struct LayerRuleResult {
    pub rule_id: &'static str,
    pub name: &'static str,
    pub layer: &'static str,
    pub status: &'static str,
    pub summary: String,
    pub output: Value,
    pub missing_inputs: Vec<String>,
    pub missing_definitions: Vec<String>,
    pub reasons: Vec<String>,
}

impl LayerRuleResult {
    fn new(
        rule_id: &'static str,
        name: &'static str,
        layer: &'static str,
        status: &'static str,
        summary: impl Into<String>,
        output: Value,
    ) -> Self {
        Self {
            rule_id,
            name,
            layer,
            status,
            summary: summary.into(),
            output,
            missing_inputs: Vec::new(),
            missing_definitions: Vec::new(),
            reasons: Vec::new(),
        }
    }

    fn missing_input(mut self, input: impl Into<String>) -> Self {
        let input = input.into();
        if !self.missing_inputs.contains(&input) {
            self.missing_inputs.push(input);
        }
        self
    }

    fn missing_definition(mut self, definition: impl Into<String>) -> Self {
        let definition = definition.into();
        if !self.missing_definitions.contains(&definition) {
            self.missing_definitions.push(definition);
        }
        self
    }
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
enum Cluster {
    Attack,
    Defense,
    Sudden,
    Unclassified,
}

impl Cluster {
    fn label(self) -> &'static str {
        match self {
            Self::Attack => "进攻",
            Self::Defense => "防御",
            Self::Sudden => "突发",
            Self::Unclassified => "未分类",
        }
    }
}

#[derive(Debug, Clone)]
struct BoardEvidence {
    board_code: String,
    board_name: String,
    members: Option<i64>,
    turnover_wan_yi: Option<f64>,
    cluster: Cluster,
}

#[derive(Debug, Clone)]
struct ClusterRank {
    label: &'static str,
    members: Option<i64>,
    turnover_wan_yi: Option<f64>,
    boards: Vec<BoardEvidence>,
}

fn cutoff_for(date: &str) -> i64 {
    parse_iso_utc(&format!("{date}T07:00:00Z")).unwrap_or(i64::MAX)
}

fn available_at(row: &str, cutoff: i64) -> bool {
    parse_iso_utc(row).is_some_and(|epoch| epoch <= cutoff)
}

fn classify_board(name: &str, params: &LayerRuleParams) -> Cluster {
    if params
        .attack_keywords
        .iter()
        .any(|keyword| name.contains(keyword))
    {
        Cluster::Attack
    } else if params
        .defense_keywords
        .iter()
        .any(|keyword| name.contains(keyword))
    {
        Cluster::Defense
    } else if params
        .sudden_keywords
        .iter()
        .any(|keyword| name.contains(keyword))
    {
        Cluster::Sudden
    } else {
        Cluster::Unclassified
    }
}

fn rank_clusters(
    leaders: &[NewHighLeaderDailyFact],
    target: &str,
    params: &LayerRuleParams,
) -> (Vec<ClusterRank>, Vec<BoardEvidence>) {
    let mut boards: Vec<BoardEvidence> = leaders
        .iter()
        .filter(|row| row.trade_date == target)
        .map(|row| BoardEvidence {
            board_code: row.board_code.clone(),
            board_name: row.board_name.clone(),
            members: row.new_high_member_count,
            turnover_wan_yi: row.turnover_wan_yi,
            cluster: classify_board(&row.board_name, params),
        })
        .collect();
    boards.sort_by(|left, right| {
        right
            .members
            .is_some()
            .cmp(&left.members.is_some())
            .then_with(|| right.members.cmp(&left.members))
            .then_with(|| {
                right
                    .turnover_wan_yi
                    .unwrap_or(-1.0)
                    .total_cmp(&left.turnover_wan_yi.unwrap_or(-1.0))
            })
            .then_with(|| left.board_code.cmp(&right.board_code))
    });
    let mut groups: BTreeMap<&'static str, ClusterRank> = BTreeMap::new();
    for board in &boards {
        let entry = groups
            .entry(board.cluster.label())
            .or_insert_with(|| ClusterRank {
                label: board.cluster.label(),
                members: None,
                turnover_wan_yi: None,
                boards: Vec::new(),
            });
        if let Some(members) = board.members {
            entry.members = Some(entry.members.unwrap_or(0).saturating_add(members));
        }
        if let Some(turnover) = board.turnover_wan_yi {
            entry.turnover_wan_yi = Some(entry.turnover_wan_yi.unwrap_or(0.0) + turnover);
        }
        entry.boards.push(board.clone());
    }
    let mut ranked: Vec<ClusterRank> = groups.into_values().collect();
    ranked.sort_by(|left, right| {
        right
            .members
            .is_some()
            .cmp(&left.members.is_some())
            .then_with(|| right.members.cmp(&left.members))
            .then_with(|| {
                right
                    .turnover_wan_yi
                    .unwrap_or(-1.0)
                    .total_cmp(&left.turnover_wan_yi.unwrap_or(-1.0))
            })
            .then_with(|| left.label.cmp(right.label))
    });
    (ranked, boards)
}

fn cluster_json(rank: &ClusterRank) -> Value {
    json!({
        "cluster": rank.label,
        "member_count": rank.members,
        "turnover_wan_yi": rank.turnover_wan_yi,
        "boards": rank.boards.iter().map(|board| json!({
            "board_code": board.board_code,
            "board_name": board.board_name,
            "member_count": board.members,
            "turnover_wan_yi": board.turnover_wan_yi,
        })).collect::<Vec<_>>(),
    })
}

fn theme_previous<'a>(
    themes: &'a [&ThemeDailyFact],
    theme_code: &str,
    target: &str,
) -> Option<&'a ThemeDailyFact> {
    themes
        .iter()
        .copied()
        .filter(|row| row.theme_code == theme_code && row.trade_date.as_str() < target)
        .max_by(|left, right| left.trade_date.cmp(&right.trade_date))
}

fn themes_with_target<'a>(
    themes: &'a [ThemeDailyFact],
    target: &str,
    cutoff: i64,
) -> Vec<&'a ThemeDailyFact> {
    themes
        .iter()
        .filter(|row| row.trade_date.as_str() <= target && available_at(&row.available_at, cutoff))
        .collect()
}

fn r_l_01(
    leaders: &[NewHighLeaderDailyFact],
    target: &str,
    params: &LayerRuleParams,
) -> LayerRuleResult {
    let rows: Vec<&NewHighLeaderDailyFact> = leaders
        .iter()
        .filter(|row| row.trade_date == target)
        .collect();
    if rows.is_empty() {
        return LayerRuleResult::new(
            "R-L-01",
            "集群识别",
            "主线层",
            "unknown",
            "缺少当日百日新高板块事实，无法识别主/次集群",
            json!({}),
        )
        .missing_input("new_high_leaders")
        .missing_definition("板块→集群动态归属仅按草案关键词映射");
    }
    let (ranked, boards) = rank_clusters(leaders, target, params);
    let primary = ranked.first();
    let secondary = ranked.get(1);
    let summary = match primary {
        Some(primary) => format!(
            "主集群：{}；次集群：{}（草案关键词归属）",
            primary.label,
            secondary.map_or("无", |row| row.label)
        ),
        None => "没有可归属的百日新高板块".to_owned(),
    };
    LayerRuleResult::new(
        "R-L-01",
        "集群识别",
        "主线层",
        "computed",
        summary,
        json!({
            "primary": primary.map(cluster_json),
            "secondary": secondary.map(cluster_json),
            "boards": boards.iter().map(|board| json!({
                "board_code": board.board_code,
                "board_name": board.board_name,
                "cluster": board.cluster.label(),
                "member_count": board.members,
                "turnover_wan_yi": board.turnover_wan_yi,
            })).collect::<Vec<_>>(),
        }),
    )
    .missing_definition("集群关键词表与归属规则为草案默认值，待校准")
}

fn r_l_02(
    leaders: &[NewHighLeaderDailyFact],
    market: &MarketContext,
    target: &str,
    params: &LayerRuleParams,
) -> LayerRuleResult {
    let (ranked, _) = rank_clusters(leaders, target, params);
    let Some(primary) = ranked.first() else {
        return LayerRuleResult::new(
            "R-L-02",
            "场景判定",
            "主线层",
            "unknown",
            "缺少当日百日新高板块事实，无法判定场景",
            json!({}),
        )
        .missing_input("new_high_leaders");
    };
    let (Some(current), Some(previous)) = (market.turnover_wan_yi, market.previous_turnover_wan_yi)
    else {
        return LayerRuleResult::new(
            "R-L-02",
            "场景判定",
            "主线层",
            "unknown",
            "缺少当日或前一交易日 T1 成交额，无法判断量能变化",
            json!({
                "primary_cluster": primary.label,
                "market_turnover_wan_yi": market.turnover_wan_yi,
                "previous_market_turnover_wan_yi": market.previous_turnover_wan_yi,
            }),
        )
        .missing_input("market_daily_fact.turnover_wan_yi")
        .missing_input("previous_market_daily_fact.turnover_wan_yi");
    };
    if !previous.is_finite() || previous <= 0.0 {
        return LayerRuleResult::new(
            "R-L-02",
            "场景判定",
            "主线层",
            "unknown",
            "前一交易日成交额无效，无法计算量能变化",
            json!({
                "primary_cluster": primary.label,
                "market_turnover_wan_yi": current,
                "previous_market_turnover_wan_yi": previous,
            }),
        )
        .missing_input("previous_market_daily_fact.turnover_wan_yi");
    }
    let change_pct = (current - previous) / previous * 100.0;
    let mut scenarios: Vec<&'static str> = Vec::new();
    if primary.label == Cluster::Attack.label() && change_pct >= 0.0 {
        scenarios.push("活跃进攻");
    }
    if primary.label == Cluster::Defense.label() {
        scenarios.push("相对避险");
    }
    if primary.label == Cluster::Sudden.label() {
        scenarios.push("外部冲击");
    }
    if change_pct < 0.0 {
        scenarios.push("缩量分化");
    }
    let summary = if scenarios.is_empty() {
        "草案场景条件均未命中".to_owned()
    } else {
        format!("场景：{}（允许并列）", scenarios.join(" / "))
    };
    LayerRuleResult::new(
        "R-L-02",
        "场景判定",
        "主线层",
        "computed",
        summary,
        json!({
            "primary_cluster": primary.label,
            "turnover_wan_yi": current,
            "previous_turnover_wan_yi": previous,
            "turnover_change_pct": change_pct,
            "scenarios": scenarios,
        }),
    )
    .missing_definition("场景阈值与防御/突发表现口径为草案默认值，待校准")
}

fn r_l_03(
    themes: &[&ThemeDailyFact],
    leaders: &[NewHighLeaderDailyFact],
    target: &str,
    params: &LayerRuleParams,
) -> LayerRuleResult {
    let (ranked, _) = rank_clusters(leaders, target, params);
    let Some(primary) = ranked.first() else {
        return LayerRuleResult::new(
            "R-L-03",
            "容量约束",
            "主线层",
            "unknown",
            "缺少主集群数据，无法评估容量",
            json!({}),
        )
        .missing_input("new_high_leaders");
    };
    let Some(cluster_turnover) = primary.turnover_wan_yi else {
        return LayerRuleResult::new(
            "R-L-03",
            "容量约束",
            "主线层",
            "unknown",
            "主集群成交额缺失，无法评估容量",
            json!({ "primary_cluster": primary.label }),
        )
        .missing_input("new_high_leaders.turnover_wan_yi");
    };
    let top_theme = themes
        .iter()
        .copied()
        .filter(|row| row.trade_date == target)
        .max_by(|left, right| {
            left.turnover_wan_yi
                .unwrap_or(-1.0)
                .total_cmp(&right.turnover_wan_yi.unwrap_or(-1.0))
                .then_with(|| left.theme_code.cmp(&right.theme_code))
        });
    let Some(theme) = top_theme else {
        return LayerRuleResult::new(
            "R-L-03",
            "容量约束",
            "主线层",
            "unknown",
            "缺少题材事实，无法评估题材成交额容量",
            json!({ "primary_cluster": primary.label }),
        )
        .missing_input("themes");
    };
    let Some(theme_turnover) = theme.turnover_wan_yi else {
        return LayerRuleResult::new(
            "R-L-03",
            "容量约束",
            "主线层",
            "unknown",
            format!("题材 {} 成交额缺失，无法评估容量", theme.theme_code),
            json!({
                "primary_cluster": primary.label,
                "theme_code": theme.theme_code,
            }),
        )
        .missing_input("themes.turnover_wan_yi");
    };
    let cluster_pass = cluster_turnover >= params.capacity_min_wan_yi;
    let theme_pass = theme_turnover >= params.capacity_min_wan_yi;
    let status = if cluster_pass && theme_pass {
        "clear"
    } else {
        "triggered"
    };
    let summary = if cluster_pass && theme_pass {
        format!(
            "容量通过：主集群 {:.3} 万亿、题材 {} {:.3} 万亿（阈值 {:.3}）",
            cluster_turnover, theme.theme_code, theme_turnover, params.capacity_min_wan_yi
        )
    } else {
        format!(
            "容量不足：主集群 {}、题材 {} {}（阈值 {:.3} 万亿）",
            if cluster_pass { "通过" } else { "降级" },
            theme.theme_code,
            if theme_pass { "通过" } else { "降级" },
            params.capacity_min_wan_yi
        )
    };
    LayerRuleResult::new(
        "R-L-03",
        "容量约束",
        "主线层",
        status,
        summary,
        json!({
            "threshold_wan_yi": params.capacity_min_wan_yi,
            "checks": [
                {
                    "kind": "primary_cluster",
                    "label": primary.label,
                    "turnover_wan_yi": cluster_turnover,
                    "passed": cluster_pass,
                },
                {
                    "kind": "top_theme",
                    "theme_code": theme.theme_code,
                    "theme_name": theme.theme_name,
                    "turnover_wan_yi": theme_turnover,
                    "passed": theme_pass,
                }
            ],
        }),
    )
    .missing_definition("容量下限为草案默认值 0.05 万亿（500 亿），待校准")
}

fn previous_month(month: &str) -> Option<String> {
    let (year, month) = month.split_once('-')?;
    let year: i32 = year.parse().ok()?;
    let month: u32 = month.parse().ok()?;
    if !(1..=12).contains(&month) {
        return None;
    }
    if month == 1 {
        Some(format!("{:04}-12", year - 1))
    } else {
        Some(format!("{year:04}-{:02}", month - 1))
    }
}

fn monthly_avg_turnover(
    leaders: &[NewHighLeaderDailyFact],
    month: &str,
    cutoff: i64,
) -> Option<(f64, usize)> {
    let mut by_date: BTreeMap<&str, f64> = BTreeMap::new();
    for row in leaders {
        if !row.trade_date.starts_with(month) || !available_at(&row.available_at, cutoff) {
            continue;
        }
        if let Some(turnover) = row.turnover_wan_yi {
            *by_date.entry(row.trade_date.as_str()).or_insert(0.0) += turnover;
        }
    }
    if by_date.is_empty() {
        return None;
    }
    let total: f64 = by_date.values().sum();
    Some((total / by_date.len() as f64, by_date.len()))
}

fn top_board_for_date(
    leaders: &[NewHighLeaderDailyFact],
    date: &str,
    cutoff: i64,
) -> Option<String> {
    leaders
        .iter()
        .filter(|row| row.trade_date == date && available_at(&row.available_at, cutoff))
        .max_by(|left, right| {
            let left_members = left.new_high_member_count;
            let right_members = right.new_high_member_count;
            right_members
                .is_some()
                .cmp(&left_members.is_some())
                .then_with(|| right_members.cmp(&left_members))
                .then_with(|| {
                    right
                        .turnover_wan_yi
                        .unwrap_or(-1.0)
                        .total_cmp(&left.turnover_wan_yi.unwrap_or(-1.0))
                })
                .then_with(|| right.board_code.cmp(&left.board_code))
        })
        .map(|row| row.board_code.clone())
}

fn r_l_04(
    leaders: &[NewHighLeaderDailyFact],
    target: &str,
    cutoff: i64,
    params: &LayerRuleParams,
) -> LayerRuleResult {
    let dates: Vec<&str> = leaders
        .iter()
        .filter(|row| row.trade_date.as_str() <= target && available_at(&row.available_at, cutoff))
        .map(|row| row.trade_date.as_str())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    if !dates.contains(&target) {
        return LayerRuleResult::new(
            "R-L-04",
            "主线退潮门",
            "主线层",
            "unknown",
            "缺少当日百日新高板块事实",
            json!({}),
        )
        .missing_input("new_high_leaders");
    }
    let Some(previous_date) = dates.iter().copied().filter(|date| *date < target).max() else {
        return LayerRuleResult::new(
            "R-L-04",
            "主线退潮门",
            "主线层",
            "unknown",
            "缺少上一有数据的百日新高日期，无法判断榜首易主",
            json!({}),
        )
        .missing_input("previous_new_high_leaders_date");
    };
    let Some(current_top) = top_board_for_date(leaders, target, cutoff) else {
        return LayerRuleResult::new(
            "R-L-04",
            "主线退潮门",
            "主线层",
            "unknown",
            "当日百日新高榜首无法确定",
            json!({}),
        )
        .missing_input("new_high_leaders");
    };
    let Some(previous_top) = top_board_for_date(leaders, previous_date, cutoff) else {
        return LayerRuleResult::new(
            "R-L-04",
            "主线退潮门",
            "主线层",
            "unknown",
            "上一有数据日百日新高榜首无法确定",
            json!({ "previous_date": previous_date }),
        )
        .missing_input("previous_new_high_leaders");
    };
    let top_changed = current_top != previous_top;
    let Some(month) = target.get(0..7) else {
        return LayerRuleResult::new(
            "R-L-04",
            "主线退潮门",
            "主线层",
            "unknown",
            "交易日缺少自然月",
            json!({}),
        );
    };
    let Some(prev_month) = previous_month(month) else {
        return LayerRuleResult::new(
            "R-L-04",
            "主线退潮门",
            "主线层",
            "unknown",
            "无法推导上一自然月",
            json!({}),
        );
    };
    if !top_changed {
        return LayerRuleResult::new(
            "R-L-04",
            "主线退潮门",
            "主线层",
            "clear",
            format!("榜首未易主（{current_top}），未触发主线退潮"),
            json!({
                "current_top_board": current_top,
                "previous_top_board": previous_top,
                "previous_date": previous_date,
                "top_changed": false,
            }),
        );
    }
    let current_month = monthly_avg_turnover(leaders, month, cutoff);
    let previous_month_avg = monthly_avg_turnover(leaders, &prev_month, cutoff);
    let (Some((current_avg, current_days)), Some((previous_avg, previous_days))) =
        (current_month, previous_month_avg)
    else {
        return LayerRuleResult::new(
            "R-L-04",
            "主线退潮门",
            "主线层",
            "unknown",
            format!("榜首已易主（{previous_top} → {current_top}），但缺少完整月度成交额"),
            json!({
                "current_top_board": current_top,
                "previous_top_board": previous_top,
                "previous_date": previous_date,
                "top_changed": true,
                "month": month,
                "previous_month": prev_month,
            }),
        )
        .missing_input("new_high_leaders.monthly_turnover");
    };
    if current_days < params.retreat_month_min_days || previous_days < params.retreat_month_min_days
    {
        return LayerRuleResult::new(
            "R-L-04",
            "主线退潮门",
            "主线层",
            "unknown",
            format!(
                "榜首已易主，但月度成交额样本不足（本月 {} 日 / 上月 {} 日，至少各 {} 日）",
                current_days, previous_days, params.retreat_month_min_days
            ),
            json!({
                "current_top_board": current_top,
                "previous_top_board": previous_top,
                "previous_date": previous_date,
                "top_changed": true,
                "month": month,
                "previous_month": prev_month,
                "current_month_days": current_days,
                "previous_month_days": previous_days,
            }),
        )
        .missing_input("new_high_leaders.monthly_turnover");
    }
    let monthly_decline = current_avg < previous_avg;
    let status = if monthly_decline {
        "triggered"
    } else {
        "clear"
    };
    let summary = if monthly_decline {
        format!(
            "主线退潮：榜首易主且月日均成交回落（{:.3} → {:.3} 万亿）",
            previous_avg, current_avg
        )
    } else {
        format!(
            "榜首易主但月日均成交未回落（{:.3} → {:.3} 万亿）",
            previous_avg, current_avg
        )
    };
    LayerRuleResult::new(
        "R-L-04",
        "主线退潮门",
        "主线层",
        status,
        summary,
        json!({
            "current_top_board": current_top,
            "previous_top_board": previous_top,
            "previous_date": previous_date,
            "top_changed": true,
            "month": month,
            "previous_month": prev_month,
            "current_month_avg_turnover_wan_yi": current_avg,
            "previous_month_avg_turnover_wan_yi": previous_avg,
            "monthly_decline": monthly_decline,
        }),
    )
    .missing_definition("月日均与“成交逐月回落”的统计口径为草案默认值，待校准")
}

fn r_t_01(themes: &[&ThemeDailyFact], target: &str, params: &LayerRuleParams) -> LayerRuleResult {
    let target_rows: Vec<&ThemeDailyFact> = themes
        .iter()
        .copied()
        .filter(|row| row.trade_date == target)
        .collect();
    if target_rows.is_empty() {
        return LayerRuleResult::new(
            "R-T-01",
            "共同表现",
            "题材层",
            "unknown",
            "缺少当日题材事实，无法筛选候选题材",
            json!({}),
        )
        .missing_input("themes");
    }
    let mut candidates = Vec::new();
    let mut not_candidates = Vec::new();
    let mut unknown = Vec::new();
    for row in target_rows {
        let Some(limit_up_count) = row.limit_up_count else {
            unknown.push(json!({
                "theme_code": row.theme_code,
                "reason": "missing limit_up_count",
            }));
            continue;
        };
        if limit_up_count < params.common_min_limit_up_count {
            not_candidates.push(json!({
                "theme_code": row.theme_code,
                "theme_name": row.theme_name,
                "limit_up_count": limit_up_count,
                "reason": "limit_up_count below common threshold",
            }));
            continue;
        }
        let Some(current_turnover) = row.turnover_wan_yi else {
            unknown.push(json!({
                "theme_code": row.theme_code,
                "reason": "missing turnover_wan_yi",
            }));
            continue;
        };
        let Some(previous) = theme_previous(themes, &row.theme_code, target) else {
            unknown.push(json!({
                "theme_code": row.theme_code,
                "reason": "missing previous theme row",
            }));
            continue;
        };
        let Some(previous_turnover) = previous.turnover_wan_yi else {
            unknown.push(json!({
                "theme_code": row.theme_code,
                "reason": "missing previous turnover_wan_yi",
            }));
            continue;
        };
        let amplified = current_turnover > previous_turnover;
        let change_pct = if previous_turnover > 0.0 {
            Some((current_turnover - previous_turnover) / previous_turnover * 100.0)
        } else {
            None
        };
        let item = json!({
            "theme_code": row.theme_code,
            "theme_name": row.theme_name,
            "member_count": row.member_count,
            "limit_up_count": limit_up_count,
            "turnover_wan_yi": current_turnover,
            "previous_turnover_wan_yi": previous_turnover,
            "turnover_change_pct": change_pct,
            "amplified": amplified,
        });
        if amplified {
            candidates.push(item);
        } else {
            not_candidates.push(item);
        }
    }
    let status = "computed";
    LayerRuleResult::new(
        "R-T-01",
        "共同表现",
        "题材层",
        status,
        format!(
            "候选题材 {} 个，未入选 {} 个，待补输入 {} 个（草案阈值涨停数≥{} 且成交额放大）",
            candidates.len(),
            not_candidates.len(),
            unknown.len(),
            params.common_min_limit_up_count
        ),
        json!({
            "candidates": candidates,
            "not_candidates": not_candidates,
            "unknown": unknown,
            "threshold": {
                "common_min_limit_up_count": params.common_min_limit_up_count,
            },
        }),
    )
    .missing_definition("“共同表现/成交放大”仅用涨停数与环比放大作草案，待校准")
}

fn r_t_02(themes: &[&ThemeDailyFact], target: &str, params: &LayerRuleParams) -> LayerRuleResult {
    let target_rows: Vec<&ThemeDailyFact> = themes
        .iter()
        .copied()
        .filter(|row| row.trade_date == target)
        .collect();
    if target_rows.is_empty() {
        return LayerRuleResult::new(
            "R-T-02",
            "阶段判定",
            "题材层",
            "unknown",
            "缺少当日题材事实，无法判定题材阶段",
            json!({}),
        )
        .missing_input("themes");
    }
    let mut stages = Vec::new();
    let mut unknown = Vec::new();
    for row in target_rows {
        let mut history: Vec<&ThemeDailyFact> = themes
            .iter()
            .copied()
            .filter(|item| item.theme_code == row.theme_code)
            .collect();
        history.sort_by(|left, right| left.trade_date.cmp(&right.trade_date));
        if history.len() < 2 {
            unknown.push(json!({
                "theme_code": row.theme_code,
                "reason": "insufficient history",
            }));
            continue;
        }
        let window_start = history.len().saturating_sub(params.stage_lookback_sessions);
        let window = &history[window_start..];
        if window.iter().any(|item| {
            item.limit_up_count.is_none()
                || item.turnover_wan_yi.is_none()
                || item.highest_ladder_level.is_none()
        }) {
            unknown.push(json!({
                "theme_code": row.theme_code,
                "reason": "history has missing stage fields",
            }));
            continue;
        }
        let Some(previous) = history.get(history.len() - 2).copied() else {
            unknown.push(json!({
                "theme_code": row.theme_code,
                "reason": "missing previous row",
            }));
            continue;
        };
        let Some(current_limit) = row.limit_up_count else {
            unknown.push(json!({
                "theme_code": row.theme_code,
                "reason": "missing limit_up_count",
            }));
            continue;
        };
        let Some(current_turnover) = row.turnover_wan_yi else {
            unknown.push(json!({
                "theme_code": row.theme_code,
                "reason": "missing turnover_wan_yi",
            }));
            continue;
        };
        let Some(current_level) = row.highest_ladder_level else {
            unknown.push(json!({
                "theme_code": row.theme_code,
                "reason": "missing highest_ladder_level",
            }));
            continue;
        };
        let (Some(prev_limit), Some(prev_turnover), Some(prev_level)) = (
            previous.limit_up_count,
            previous.turnover_wan_yi,
            previous.highest_ladder_level,
        ) else {
            unknown.push(json!({
                "theme_code": row.theme_code,
                "reason": "previous row has missing stage fields",
            }));
            continue;
        };
        let max_limit = window
            .iter()
            .filter_map(|item| item.limit_up_count)
            .max()
            .unwrap_or(current_limit);
        let max_turnover = window
            .iter()
            .filter_map(|item| item.turnover_wan_yi)
            .fold(f64::NEG_INFINITY, f64::max);
        let max_level = window
            .iter()
            .filter_map(|item| item.highest_ladder_level)
            .max()
            .unwrap_or(current_level);
        let (stage, reason) = if current_limit >= max_limit
            && current_turnover >= max_turnover
            && current_level >= max_level
        {
            ("高潮", "涨停数、成交额与最高板均处窗口峰值")
        } else if current_level >= prev_level && current_limit < prev_limit {
            ("分化", "最高板未降且涨停数较昨日下降")
        } else if current_limit > prev_limit && current_turnover > prev_turnover {
            ("发酵", "涨停数与成交额均较昨日上升")
        } else {
            ("UNKNOWN", "不满足草案阶段判定条件")
        };
        stages.push(json!({
            "theme_code": row.theme_code,
            "theme_name": row.theme_name,
            "stage": stage,
            "reason": reason,
            "lookback_rows": window.len(),
            "current": {
                "limit_up_count": current_limit,
                "turnover_wan_yi": current_turnover,
                "highest_ladder_level": current_level,
            },
            "previous": {
                "limit_up_count": prev_limit,
                "turnover_wan_yi": prev_turnover,
                "highest_ladder_level": prev_level,
            },
            "lookback": {
                "max_limit_up_count": max_limit,
                "max_turnover_wan_yi": max_turnover,
                "max_highest_ladder_level": max_level,
            },
        }));
    }
    LayerRuleResult::new(
        "R-T-02",
        "阶段判定",
        "题材层",
        "computed",
        format!(
            "阶段草案：已判定 {} 个题材，待补历史 {} 个；接替阶段因缺成员身份证据保持 UNKNOWN",
            stages.len(),
            unknown.len()
        ),
        json!({
            "themes": stages,
            "unknown": unknown,
            "lookback_sessions": params.stage_lookback_sessions,
        }),
    )
    .missing_definition("题材四阶段判定式为草案启发式，尤其接替阶段缺成员身份证据")
}

fn r_t_03(
    themes: &[&ThemeDailyFact],
    market: &MarketContext,
    target: &str,
    params: &LayerRuleParams,
) -> LayerRuleResult {
    let target_rows: Vec<&ThemeDailyFact> = themes
        .iter()
        .copied()
        .filter(|row| row.trade_date == target)
        .collect();
    let mut averages = Vec::new();
    let mut buckets = Vec::new();
    let mut unknown = Vec::new();
    for row in target_rows {
        let mut history: Vec<&ThemeDailyFact> = themes
            .iter()
            .copied()
            .filter(|item| item.theme_code == row.theme_code)
            .collect();
        history.sort_by(|left, right| left.trade_date.cmp(&right.trade_date));
        if history.len() < params.water_lookback_sessions {
            unknown.push(json!({
                "theme_code": row.theme_code,
                "reason": "insufficient lookback sessions",
                "available_rows": history.len(),
            }));
            continue;
        }
        let window = &history[history.len() - params.water_lookback_sessions..];
        if window.iter().any(|item| item.turnover_wan_yi.is_none()) {
            unknown.push(json!({
                "theme_code": row.theme_code,
                "reason": "missing turnover_wan_yi in lookback",
            }));
            continue;
        }
        let total: f64 = window.iter().filter_map(|item| item.turnover_wan_yi).sum();
        let avg = total / window.len() as f64;
        averages.push(json!({
            "theme_code": row.theme_code,
            "theme_name": row.theme_name,
            "avg_turnover_wan_yi": avg,
            "sessions": window.len(),
        }));
        if params.water_level_enabled {
            let Some(retreat) = market.retreat else {
                unknown.push(json!({
                    "theme_code": row.theme_code,
                    "reason": "missing market phase for retreat shift",
                }));
                continue;
            };
            let shift = if retreat {
                params.water_retreat_shift_wan_yi
            } else {
                0.0
            };
            let bucket = if avg >= params.water_extreme_high_wan_yi - shift {
                "极高"
            } else if avg >= params.water_mid_high_wan_yi - shift {
                "中高"
            } else if avg >= params.water_mid_low_wan_yi - shift {
                "中低"
            } else {
                "极低"
            };
            buckets.push(json!({
                "theme_code": row.theme_code,
                "theme_name": row.theme_name,
                "avg_turnover_wan_yi": avg,
                "bucket": bucket,
                "retreat_shift_wan_yi": shift,
            }));
        }
    }
    if !params.water_level_enabled {
        return LayerRuleResult::new(
            "R-T-03",
            "水位分档",
            "题材层",
            "disabled",
            "规则默认关闭（原文标注经验值非统计结论）；仅展示可用窗口均值观察",
            json!({
                "enabled": false,
                "averages": averages,
                "unknown": unknown,
                "thresholds_wan_yi": {
                    "extreme_high": params.water_extreme_high_wan_yi,
                    "mid_high": params.water_mid_high_wan_yi,
                    "mid_low": params.water_mid_low_wan_yi,
                    "retreat_shift": params.water_retreat_shift_wan_yi,
                },
            }),
        )
        .missing_definition("水位分档默认关闭，阈值与退潮下移为经验值待校准");
    }
    let status = if buckets.is_empty() && !unknown.is_empty() {
        "unknown"
    } else {
        "computed"
    };
    LayerRuleResult::new(
        "R-T-03",
        "水位分档",
        "题材层",
        status,
        format!(
            "水位分档：已分档 {} 个题材，待补 {} 个",
            buckets.len(),
            unknown.len()
        ),
        json!({
            "enabled": true,
            "buckets": buckets,
            "averages": averages,
            "unknown": unknown,
            "thresholds_wan_yi": {
                "extreme_high": params.water_extreme_high_wan_yi,
                "mid_high": params.water_mid_high_wan_yi,
                "mid_low": params.water_mid_low_wan_yi,
                "retreat_shift": params.water_retreat_shift_wan_yi,
            },
        }),
    )
    .missing_definition("水位分档阈值与退潮下移为经验值待校准")
}

fn t3_ladder_counts(
    stock_limits: &[StockLimitDailyFact],
    date: &str,
    theme_code: &str,
    cutoff: i64,
) -> BTreeMap<i64, usize> {
    let mut counts = BTreeMap::new();
    for row in stock_limits {
        if row.trade_date != date
            || !available_at(&row.available_at, cutoff)
            || row.theme_code.as_deref() != Some(theme_code)
            || row.limit_status != "sealed"
        {
            continue;
        }
        if let Some(level) = row.ladder_level {
            *counts.entry(level).or_insert(0) += 1;
        }
    }
    counts
}

fn r_t_04(
    themes: &[&ThemeDailyFact],
    stock_limits: &[StockLimitDailyFact],
    target: &str,
    cutoff: i64,
    params: &LayerRuleParams,
) -> LayerRuleResult {
    let target_rows: Vec<&ThemeDailyFact> = themes
        .iter()
        .copied()
        .filter(|row| row.trade_date == target)
        .collect();
    if target_rows.is_empty() {
        return LayerRuleResult::new(
            "R-T-04",
            "节奏风险门",
            "题材层",
            "unknown",
            "缺少当日题材事实，无法判断题材断层",
            json!({}),
        )
        .missing_input("themes");
    }
    let previous_date = themes
        .iter()
        .map(|row| row.trade_date.as_str())
        .filter(|date| *date < target)
        .max();
    let mut theme_results = Vec::new();
    let mut triggered_count = 0usize;
    let mut unknown_count = 0usize;
    for row in target_rows {
        let Some(prev_date) = previous_date else {
            theme_results.push(json!({
                "theme_code": row.theme_code,
                "theme_name": row.theme_name,
                "status": "unknown",
                "reason": "missing previous theme date",
            }));
            unknown_count += 1;
            continue;
        };
        let Some(previous) = theme_previous(themes, &row.theme_code, target) else {
            theme_results.push(json!({
                "theme_code": row.theme_code,
                "theme_name": row.theme_name,
                "status": "unknown",
                "reason": "missing previous theme row",
            }));
            unknown_count += 1;
            continue;
        };
        let ladder_collapse = row
            .highest_ladder_level
            .zip(previous.highest_ladder_level)
            .map(|(current, prev)| prev - current >= params.ladder_drop_min);
        let one_day = row
            .limit_up_count
            .zip(previous.limit_up_count)
            .map(|(current, prev)| {
                prev >= params.one_day_min_prior_limit_up
                    && current <= params.one_day_max_followup_limit_up
            });
        let next_day_smash = row
            .turnover_wan_yi
            .zip(previous.turnover_wan_yi)
            .zip(previous.limit_up_count)
            .map(|((current_turnover, prev_turnover), prev_limit)| {
                prev_limit >= params.one_day_min_prior_limit_up
                    && prev_turnover > 0.0
                    && current_turnover
                        <= prev_turnover * (1.0 - params.smash_turnover_drop_pct / 100.0)
            });
        let hits = ladder_collapse.unwrap_or(false)
            || one_day.unwrap_or(false)
            || next_day_smash.unwrap_or(false);
        let complete = ladder_collapse.is_some() && one_day.is_some() && next_day_smash.is_some();
        let status = if hits {
            "triggered"
        } else if complete {
            "clear"
        } else {
            "unknown"
        };
        if hits {
            triggered_count += 1;
        } else if status == "unknown" {
            unknown_count += 1;
        }
        let ladder_previous_date = previous.trade_date.as_str();
        let current_ladder = t3_ladder_counts(stock_limits, target, &row.theme_code, cutoff);
        let previous_ladder =
            t3_ladder_counts(stock_limits, ladder_previous_date, &row.theme_code, cutoff);
        theme_results.push(json!({
            "theme_code": row.theme_code,
            "theme_name": row.theme_name,
            "status": status,
            "previous_date": prev_date,
            "ladder_collapse": ladder_collapse,
            "one_day": one_day,
            "next_day_smash": next_day_smash,
            "t3_ladder_current": current_ladder,
            "t3_ladder_previous": previous_ladder,
        }));
    }
    let status = if triggered_count > 0 {
        "triggered"
    } else if unknown_count > 0 {
        "unknown"
    } else {
        "clear"
    };
    let summary = if triggered_count > 0 {
        format!("题材断层命中 {} 个题材（草案阈值）", triggered_count)
    } else if unknown_count > 0 {
        format!("节奏风险待补输入：{} 个题材无法完成判定", unknown_count)
    } else {
        "未命中题材断层草案条件".to_owned()
    };
    LayerRuleResult::new(
        "R-T-04",
        "节奏风险门",
        "题材层",
        status,
        summary,
        json!({
            "themes": theme_results,
            "triggered_count": triggered_count,
            "unknown_count": unknown_count,
            "thresholds": {
                "ladder_drop_min": params.ladder_drop_min,
                "one_day_min_prior_limit_up": params.one_day_min_prior_limit_up,
                "one_day_max_followup_limit_up": params.one_day_max_followup_limit_up,
                "smash_turnover_drop_pct": params.smash_turnover_drop_pct,
            },
        }),
    )
    .missing_definition("梯队塌陷/一日游/隔日闷杀条件及阈值为草案代理，待校准")
}

fn r_s_01(
    stock_limits: &[StockLimitDailyFact],
    target: &str,
    cutoff: i64,
    params: &LayerRuleParams,
) -> LayerRuleResult {
    let target_rows: Vec<&StockLimitDailyFact> = stock_limits
        .iter()
        .filter(|row| row.trade_date == target && available_at(&row.available_at, cutoff))
        .collect();
    if target_rows.is_empty() {
        return LayerRuleResult::new(
            "R-S-01",
            "地位核验",
            "个股层",
            "unknown",
            "缺少当日个股涨停事实，无法核验龙头地位",
            json!({}),
        )
        .missing_input("stock_limits");
    }
    let dates: Vec<&str> = stock_limits
        .iter()
        .filter(|row| row.trade_date.as_str() <= target && available_at(&row.available_at, cutoff))
        .map(|row| row.trade_date.as_str())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    let windows: Vec<usize> = params.leader_windows.to_vec();
    let shortest = windows.iter().copied().min().unwrap_or(0);
    let longest = windows.iter().copied().max().unwrap_or(0);
    let mut codes: BTreeSet<&str> = BTreeSet::new();
    for row in &target_rows {
        codes.insert(row.code.as_str());
    }
    let mut results = Vec::new();
    for code in codes {
        let mut window_counts = BTreeMap::new();
        for &window in &windows {
            let start = dates.len().saturating_sub(window);
            let window_dates: BTreeSet<&str> = dates[start..].iter().copied().collect();
            let count = stock_limits
                .iter()
                .filter(|row| {
                    row.code == code
                        && row.limit_status == "sealed"
                        && available_at(&row.available_at, cutoff)
                        && window_dates.contains(row.trade_date.as_str())
                })
                .count();
            window_counts.insert(window.to_string(), count);
        }
        let shortest_count = window_counts
            .get(&shortest.to_string())
            .copied()
            .unwrap_or(0) as f64;
        let longest_count = window_counts
            .get(&longest.to_string())
            .copied()
            .unwrap_or(0) as f64;
        let ratio = if longest_count > 0.0 {
            Some(shortest_count / longest_count)
        } else {
            None
        };
        let role = match ratio {
            None => "无信号",
            Some(value) if value >= params.leader_short_share => "短窗口多",
            Some(value) if value <= params.leader_long_share => "长窗口多",
            Some(_) => "六档均匀",
        };
        results.push(json!({
            "code": code,
            "windows": window_counts,
            "short_window_share": ratio,
            "role": role,
        }));
    }
    LayerRuleResult::new(
        "R-S-01",
        "地位核验",
        "个股层",
        "computed",
        format!(
            "已计算 {} 只个股六窗口涨停分布（窗口 {} 日，可用历史日 {}）",
            results.len(),
            params
                .leader_windows
                .iter()
                .map(|window| window.to_string())
                .collect::<Vec<_>>()
                .join("/"),
            dates.len()
        ),
        json!({
            "windows": windows,
            "available_history_dates": dates.len(),
            "codes": results,
            "thresholds": {
                "short_share": params.leader_short_share,
                "long_share": params.leader_long_share,
            },
        }),
    )
    .missing_definition(
        "六窗口默认取 5/10/15/20/30/60 日（忽略冲突的 3 日项），角色标签映射为草案待校准",
    )
}

fn sealed_ladder_count(
    stock_limits: &[StockLimitDailyFact],
    date: &str,
    theme_code: &str,
    ladder: i64,
    cutoff: i64,
) -> usize {
    stock_limits
        .iter()
        .filter(|row| {
            row.trade_date == date
                && available_at(&row.available_at, cutoff)
                && row.theme_code.as_deref() == Some(theme_code)
                && row.limit_status == "sealed"
                && row.ladder_level == Some(ladder)
        })
        .count()
}

fn r_s_02(
    stock_limits: &[StockLimitDailyFact],
    target: &str,
    cutoff: i64,
    params: &LayerRuleParams,
) -> LayerRuleResult {
    let target_rows: Vec<&StockLimitDailyFact> = stock_limits
        .iter()
        .filter(|row| row.trade_date == target && available_at(&row.available_at, cutoff))
        .collect();
    if target_rows.is_empty() {
        return LayerRuleResult::new(
            "R-S-02",
            "梯队核验",
            "个股层",
            "unknown",
            "缺少当日个股涨停事实，无法核验梯队",
            json!({}),
        )
        .missing_input("stock_limits");
    }
    let dates: Vec<&str> = stock_limits
        .iter()
        .filter(|row| row.trade_date.as_str() <= target && available_at(&row.available_at, cutoff))
        .map(|row| row.trade_date.as_str())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    let previous_date = dates.iter().copied().filter(|date| *date < target).max();
    let mapped_themes: BTreeSet<&str> = target_rows
        .iter()
        .filter_map(|row| row.theme_code.as_deref())
        .collect();
    let unmapped_count = target_rows
        .iter()
        .filter(|row| row.theme_code.as_deref().is_none())
        .count();
    if mapped_themes.is_empty() {
        return LayerRuleResult::new(
            "R-S-02",
            "梯队核验",
            "个股层",
            "unknown",
            "当日个股事实均未提供 theme_code，无法做分题材梯队核验",
            json!({
                "unmapped_count": unmapped_count,
            }),
        )
        .missing_input("stock_limits.theme_code");
    }
    let Some(prev_date) = previous_date else {
        return LayerRuleResult::new(
            "R-S-02",
            "梯队核验",
            "个股层",
            "unknown",
            "缺少前一交易日个股涨停事实，无法计算晋级率",
            json!({ "unmapped_count": unmapped_count }),
        )
        .missing_input("previous_stock_limit_date");
    };
    let mut themes = Vec::new();
    for theme in mapped_themes {
        let denom_1to2 = sealed_ladder_count(stock_limits, prev_date, theme, 1, cutoff);
        let numer_1to2 = sealed_ladder_count(stock_limits, target, theme, 2, cutoff);
        let denom_2to3 = sealed_ladder_count(stock_limits, prev_date, theme, 2, cutoff);
        let numer_2to3 = sealed_ladder_count(stock_limits, target, theme, 3, cutoff);
        let rate_1to2 = (denom_1to2 > 0).then(|| numer_1to2 as f64 / denom_1to2 as f64);
        let rate_2to3 = (denom_2to3 > 0).then(|| numer_2to3 as f64 / denom_2to3 as f64);
        let mut eligible = Vec::new();
        if rate_1to2.is_some_and(|rate| rate >= params.promotion_1to2_min) {
            eligible.push("1进2");
        }
        if rate_2to3.is_some_and(|rate| rate >= params.promotion_2to3_min) {
            eligible.push("2进3");
        }
        let mut ladder_counts: BTreeMap<i64, usize> = BTreeMap::new();
        for row in &target_rows {
            if row.theme_code.as_deref() == Some(theme) && row.limit_status == "sealed" {
                if let Some(level) = row.ladder_level {
                    *ladder_counts.entry(level).or_insert(0) += 1;
                }
            }
        }
        themes.push(json!({
            "theme_code": theme,
            "previous_date": prev_date,
            "ladder_counts": ladder_counts,
            "promotion_1to2": {
                "numerator": numer_1to2,
                "denominator": denom_1to2,
                "rate": rate_1to2,
            },
            "promotion_2to3": {
                "numerator": numer_2to3,
                "denominator": denom_2to3,
                "rate": rate_2to3,
            },
            "eligible_levels": eligible,
        }));
    }
    LayerRuleResult::new(
        "R-S-02",
        "梯队核验",
        "个股层",
        "computed",
        format!(
            "已核验 {} 个带题材映射的题材；未映射个股 {} 只",
            themes.len(),
            unmapped_count
        ),
        json!({
            "themes": themes,
            "unmapped_count": unmapped_count,
            "thresholds": {
                "promotion_1to2_min": params.promotion_1to2_min,
                "promotion_2to3_min": params.promotion_2to3_min,
            },
        }),
    )
    .missing_definition("可参与档位阈值、ST/新股过滤标记未定稿，本诊断未过滤 ST/新股")
}

fn not_enabled(rule_id: &'static str, name: &'static str, reason: &'static str) -> LayerRuleResult {
    LayerRuleResult::new(rule_id, name, "个股层", "not_enabled", reason, json!({}))
        .missing_input("plan/quote/pool inputs outside T2–T4 facts")
}

/// Evaluate all diagnostic layer rules for one target trade date.
///
/// The caller may pass full stores; rows dated after `trade_date` or with
/// `available_at` after the target decision cutoff are ignored here as well.
pub fn evaluate_layer_rules(
    trade_date: &str,
    themes: &[ThemeDailyFact],
    stock_limits: &[StockLimitDailyFact],
    new_high_leaders: &[NewHighLeaderDailyFact],
    market: &MarketContext,
    params: &LayerRuleParams,
) -> Vec<LayerRuleResult> {
    let cutoff = cutoff_for(trade_date);
    let themes_filtered = themes_with_target(themes, trade_date, cutoff);
    let filtered_stock_limits: Vec<StockLimitDailyFact> = stock_limits
        .iter()
        .filter(|row| {
            row.trade_date.as_str() <= trade_date && available_at(&row.available_at, cutoff)
        })
        .cloned()
        .collect();
    let filtered_leaders: Vec<NewHighLeaderDailyFact> = new_high_leaders
        .iter()
        .filter(|row| {
            row.trade_date.as_str() <= trade_date && available_at(&row.available_at, cutoff)
        })
        .cloned()
        .collect();

    vec![
        r_l_01(&filtered_leaders, trade_date, params),
        r_l_02(&filtered_leaders, market, trade_date, params),
        r_l_03(&themes_filtered, &filtered_leaders, trade_date, params),
        r_l_04(&filtered_leaders, trade_date, cutoff, params),
        r_t_01(&themes_filtered, trade_date, params),
        r_t_02(&themes_filtered, trade_date, params),
        r_t_03(&themes_filtered, market, trade_date, params),
        r_t_04(
            &themes_filtered,
            &filtered_stock_limits,
            trade_date,
            cutoff,
            params,
        ),
        r_s_01(&filtered_stock_limits, trade_date, cutoff, params),
        r_s_02(&filtered_stock_limits, trade_date, cutoff, params),
        not_enabled(
            "R-S-03",
            "价格与失效条件",
            "计划/价格与失效条件输入未接入 T2–T4 事实层，规则暂未启用",
        ),
        not_enabled(
            "R-S-04",
            "白名单门",
            "三类选股池为外部配置输入，规则暂未启用",
        ),
        not_enabled(
            "R-S-05",
            "黑名单门",
            "监管风险标记无结构化来源，规则暂未启用",
        ),
        not_enabled(
            "R-S-06",
            "止损门",
            "持仓与三类止损判据输入未接入 T2–T4 事实层，规则暂未启用",
        ),
        not_enabled(
            "R-S-07",
            "成交条件门",
            "计划买入额与可成交性输入未接入 T2–T4 事实层，规则暂未启用",
        ),
    ]
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use super::*;

    fn theme(date: &str, code: &str, limit_up: i64, turnover: f64) -> ThemeDailyFact {
        ThemeDailyFact {
            trade_date: date.to_owned(),
            theme_code: code.to_owned(),
            theme_name: format!("题材{code}"),
            member_count: Some(10),
            limit_up_count: Some(limit_up),
            lianban_count: Some(2),
            highest_ladder_level: Some(3),
            total_seal_amount: Some(1_000_000.0),
            turnover_wan_yi: Some(turnover),
            limit_up_reason: None,
            data_version: "fixture".to_owned(),
            source_run_ids: None,
            available_at: format!("{date}T07:00:00Z"),
            captured_at: format!("{date}T07:00:00Z"),
        }
    }

    fn leader(
        date: &str,
        code: &str,
        name: &str,
        members: i64,
        turnover: f64,
    ) -> NewHighLeaderDailyFact {
        NewHighLeaderDailyFact {
            trade_date: date.to_owned(),
            board_code: code.to_owned(),
            board_name: name.to_owned(),
            new_high_member_count: Some(members),
            turnover_wan_yi: Some(turnover),
            leader_code: Some("sh600001".to_owned()),
            leader_name: Some("示例股".to_owned()),
            data_version: "fixture".to_owned(),
            source_run_ids: None,
            available_at: format!("{date}T07:00:00Z"),
            captured_at: format!("{date}T07:00:00Z"),
        }
    }

    fn stock(
        date: &str,
        code: &str,
        theme: Option<&str>,
        status: &str,
        ladder: i64,
    ) -> StockLimitDailyFact {
        StockLimitDailyFact {
            trade_date: date.to_owned(),
            code: code.to_owned(),
            theme_code: theme.map(str::to_owned),
            limit_status: status.to_owned(),
            limit_streak: Some(ladder),
            ladder_level: Some(ladder),
            limit_up_count: Some(1),
            seal_amount: Some(1_000_000.0),
            seal_to_float: Some(1.0),
            year_limit_up_days: Some(3),
            alignment: Some("same_day".to_owned()),
            data_version: "fixture".to_owned(),
            source_run_ids: None,
            available_at: format!("{date}T07:00:00Z"),
            captured_at: format!("{date}T07:00:00Z"),
        }
    }

    fn params() -> LayerRuleParams {
        LayerRuleParams::default()
    }

    #[test]
    fn empty_facts_are_unknown_and_never_clear() {
        let results = evaluate_layer_rules(
            "2026-04-02",
            &[],
            &[],
            &[],
            &MarketContext::default(),
            &params(),
        );
        assert_eq!(results.len(), 15);
        for result in results.iter().filter(|row| {
            !row.rule_id.starts_with("R-S-0") || row.rule_id == "R-S-01" || row.rule_id == "R-S-02"
        }) {
            if result.rule_id == "R-T-03" {
                assert_eq!(result.status, "disabled");
            } else {
                assert_eq!(result.status, "unknown", "{}", result.rule_id);
            }
        }
        for id in ["R-S-03", "R-S-04", "R-S-05", "R-S-06", "R-S-07"] {
            let result = results.iter().find(|row| row.rule_id == id).unwrap();
            assert_eq!(result.status, "not_enabled");
        }
    }

    #[test]
    fn mainline_cluster_and_capacity_rules() {
        let leaders = vec![
            leader("2026-04-02", "BK1", "半导体", 9, 0.3),
            leader("2026-04-02", "BK2", "医药", 4, 0.1),
        ];
        let themes = vec![theme("2026-04-02", "T1", 4, 0.4)];
        let params = params();
        let l01 = r_l_01(&leaders, "2026-04-02", &params);
        assert_eq!(l01.status, "computed");
        assert_eq!(l01.output["primary"]["cluster"], "进攻");
        assert_eq!(l01.output["secondary"]["cluster"], "防御");
        let l03 = r_l_03(
            &themes.iter().collect::<Vec<_>>(),
            &leaders,
            "2026-04-02",
            &params,
        );
        assert_eq!(l03.status, "clear");
        let l02 = r_l_02(
            &leaders,
            &MarketContext {
                turnover_wan_yi: Some(1.8),
                previous_turnover_wan_yi: Some(1.9),
                retreat: Some(false),
            },
            "2026-04-02",
            &params,
        );
        assert_eq!(l02.status, "computed");
        assert_eq!(l02.output["scenarios"], json!(["缩量分化"]));
    }

    #[test]
    fn mainline_retreat_uses_history_and_monthly_average() {
        let leaders = vec![
            leader("2026-03-30", "BK1", "半导体", 5, 1.0),
            leader("2026-03-31", "BK1", "半导体", 5, 1.0),
            leader("2026-04-01", "BK1", "半导体", 8, 0.5),
            leader("2026-04-02", "BK2", "医药", 8, 0.5),
        ];
        let params = params();
        let result = r_l_04(&leaders, "2026-04-02", cutoff_for("2026-04-02"), &params);
        assert_eq!(result.status, "triggered");
        assert_eq!(result.output["top_changed"], true);
    }

    #[test]
    fn theme_common_and_stage_rules_use_history() {
        let themes = vec![
            theme("2026-04-01", "T1", 2, 0.2),
            theme("2026-04-02", "T1", 4, 0.4),
        ];
        let params = params();
        let filtered = themes.iter().collect::<Vec<_>>();
        let r1 = r_t_01(&filtered, "2026-04-02", &params);
        assert_eq!(r1.status, "computed");
        assert_eq!(r1.output["candidates"].as_array().unwrap().len(), 1);
        let r2 = r_t_02(&filtered, "2026-04-02", &params);
        assert_eq!(r2.status, "computed");
        assert_eq!(r2.output["themes"][0]["stage"], "高潮");
    }

    #[test]
    fn water_level_is_disabled_by_default_and_can_classify_when_enabled() {
        let mut themes = Vec::new();
        for day in 1..=20 {
            themes.push(theme(&format!("2026-04-{day:02}"), "T1", 2, 3.6));
        }
        let filtered = themes.iter().collect::<Vec<_>>();
        let disabled = r_t_03(
            &filtered,
            &MarketContext::default(),
            "2026-04-20",
            &params(),
        );
        assert_eq!(disabled.status, "disabled");
        let enabled_params = LayerRuleParams {
            water_level_enabled: true,
            ..Default::default()
        };
        let enabled = r_t_03(
            &filtered,
            &MarketContext {
                retreat: Some(false),
                ..Default::default()
            },
            "2026-04-20",
            &enabled_params,
        );
        assert_eq!(enabled.status, "computed");
        assert_eq!(enabled.output["buckets"][0]["bucket"], "极高");
    }

    #[test]
    fn theme_rhythm_gate_triggers_and_reports_unknown_inputs() {
        let themes = vec![
            theme("2026-04-01", "T1", 2, 0.2),
            theme("2026-04-02", "T1", 0, 0.1),
        ];
        let filtered = themes.iter().collect::<Vec<_>>();
        let result = r_t_04(
            &filtered,
            &[],
            "2026-04-02",
            cutoff_for("2026-04-02"),
            &params(),
        );
        assert_eq!(result.status, "triggered");
        assert_eq!(result.output["themes"][0]["one_day"], true);
    }

    #[test]
    fn stock_windows_and_theme_promotions() {
        let stocks = vec![
            stock("2026-04-01", "sh600001", Some("T1"), "sealed", 1),
            stock("2026-04-02", "sh600001", Some("T1"), "sealed", 2),
            stock("2026-04-01", "sh600002", Some("T1"), "sealed", 1),
            stock("2026-04-02", "sh600002", Some("T1"), "sealed", 1),
        ];
        let params = params();
        let s01 = r_s_01(&stocks, "2026-04-02", cutoff_for("2026-04-02"), &params);
        assert_eq!(s01.status, "computed");
        let s02 = r_s_02(&stocks, "2026-04-02", cutoff_for("2026-04-02"), &params);
        assert_eq!(s02.status, "computed");
        assert_eq!(s02.output["themes"][0]["promotion_1to2"]["rate"], 0.5);
    }

    #[test]
    fn future_rows_and_unavailable_rows_are_ignored() {
        let mut late = theme("2026-04-02", "T1", 4, 0.4);
        late.available_at = "2026-04-02T08:00:00Z".to_owned();
        let future = theme("2026-04-03", "T1", 9, 0.9);
        let themes = vec![late, future];
        let filtered = themes_with_target(&themes, "2026-04-02", cutoff_for("2026-04-02"));
        assert!(filtered.is_empty());
    }
}
