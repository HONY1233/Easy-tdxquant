//! Rule-based classification for news and announcements.
//!
//! The design is data-driven on purpose: categories, patterns and weights all
//! live in `news_classify_rules` / `news_categories`, so adding a keyword is a
//! row insert rather than a code change and a rebuild.
//!
//! Two boundaries are deliberate:
//!
//! * Only the title is matched. Summaries and bodies carry quotes, boilerplate
//!   and other companies' names, and matching them produces confident nonsense.
//! * `sentiment` is `Some` only when a rule states the direction. Everything
//!   else stays `NULL`, because "probably negative" is not a signal a research
//!   workflow can use.

use std::collections::BTreeMap;

use eltdx_store::{Classification, ClassifyRule, ClassifyTarget};
use regex::Regex;

/// Stamped into `classify_source`. Bumping it is what makes a re-run auditable.
pub const RULE_VERSION: &str = "rule:v1";

/// Secondary labels below this score are noise, not signal.
const TAG_MIN_SCORE: f64 = 0.5;
/// A title with eight tags has no primary meaning.
const TAG_MAX: usize = 4;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Domain {
    Ann,
    News,
}

impl Domain {
    /// `news.announcement` and `news.roadshow` are the announcement feeds; the
    /// dataset names predate the `ann.*` category namespace.
    fn of(dataset: &str) -> Self {
        match dataset {
            "news.announcement" | "news.roadshow" => Self::Ann,
            _ => Self::News,
        }
    }

    fn fallback(self) -> &'static str {
        match self {
            Self::Ann => "ann.other",
            Self::News => "news.other",
        }
    }
}

struct CompiledRule {
    category: String,
    /// `None` means `any`.
    applies_to: Option<Domain>,
    regex: Regex,
    weight: f64,
    priority: i64,
}

pub struct Classifier {
    rules: Vec<CompiledRule>,
}

#[derive(Debug, Default)]
pub struct BuildReport {
    pub compiled: usize,
    /// Rules that failed to compile, with the reason. Reported, never silently
    /// dropped: a bad regex is an operator error that has to surface.
    pub invalid: Vec<(i64, String)>,
}

impl Classifier {
    pub fn build(rules: &[ClassifyRule]) -> (Self, BuildReport) {
        let mut compiled = Vec::with_capacity(rules.len());
        let mut report = BuildReport::default();
        for rule in rules {
            let applies_to = match rule.applies_to.to_ascii_lowercase().as_str() {
                "ann" => Some(Domain::Ann),
                "news" => Some(Domain::News),
                "any" | "" => None,
                other => {
                    report
                        .invalid
                        .push((rule.id, format!("unknown applies_to: {other}")));
                    continue;
                }
            };
            match Regex::new(&rule.pattern) {
                Ok(regex) => compiled.push(CompiledRule {
                    category: rule.category.clone(),
                    applies_to,
                    regex,
                    weight: rule.weight,
                    priority: rule.priority,
                }),
                Err(error) => report.invalid.push((rule.id, error.to_string())),
            }
        }
        report.compiled = compiled.len();
        (Self { rules: compiled }, report)
    }

    pub fn rule_count(&self) -> usize {
        self.rules.len()
    }

    /// Classifies one article. Never fails: an unmatched article becomes the
    /// domain's `other` bucket with zero confidence, which is exactly what
    /// `v_news_uncategorized` needs to find missing rules.
    pub fn classify(&self, target: &ClassifyTarget) -> Classification {
        let domain = Domain::of(&target.dataset);
        // score -> (highest scoring rule's priority, hit count)
        let mut scores: BTreeMap<&str, (f64, i64)> = BTreeMap::new();
        for rule in &self.rules {
            if rule.applies_to.is_some_and(|scope| scope != domain) {
                continue;
            }
            if !rule.regex.is_match(&target.title) {
                continue;
            }
            let entry = scores
                .entry(rule.category.as_str())
                .or_insert((0.0, rule.priority));
            entry.0 += rule.weight;
            entry.1 = entry.1.max(rule.priority);
        }

        let total: f64 = scores.values().map(|(score, _)| score).sum();
        let primary = scores
            .iter()
            .max_by(|left, right| {
                // Score first, then rule priority, then category code so the
                // result is stable across runs.
                left.1
                     .0
                    .partial_cmp(&right.1 .0)
                    .unwrap_or(std::cmp::Ordering::Equal)
                    .then(left.1 .1.cmp(&right.1 .1))
                    .then(right.0.cmp(left.0))
            })
            .map(|(category, (score, _))| ((*category).to_owned(), *score));

        let (category, confidence) = match primary {
            Some((category, score)) => {
                let confidence = if total > 0.0 { score / total } else { 0.0 };
                (category, confidence)
            }
            None => (domain.fallback().to_owned(), 0.0),
        };

        let mut tags: Vec<(String, f64)> = scores
            .iter()
            .filter(|(code, (score, _))| **code != category && *score >= TAG_MIN_SCORE)
            .map(|(code, (score, _))| ((*code).to_owned(), *score))
            .collect();
        tags.sort_by(|left, right| {
            right
                .1
                .partial_cmp(&left.1)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then(left.0.cmp(&right.0))
        });
        tags.truncate(TAG_MAX);

        Classification {
            article_id: target.id,
            importance: importance_of(&category),
            sentiment: sentiment_of(domain, &target.title),
            category,
            confidence: (confidence * 1000.0).round() / 1000.0,
            tags,
        }
    }
}

/// Result of one classification pass.
///
/// Shaped for both callers: the HTTP endpoint serialises it, and the
/// post-collection hook reads `remaining` to decide whether another pass is
/// worth it.
#[derive(Debug, Clone, serde::Serialize)]
pub struct ClassifySummary {
    pub classified: usize,
    pub fallback: usize,
    pub remaining: i64,
    pub rules: usize,
    pub invalid_rules: Vec<(i64, String)>,
}

/// Classifies one bounded batch of articles and reports what is left.
///
/// Bounded on purpose: a first pass over a year of history is hundreds of
/// thousands of rows, and one request running for minutes gets killed by the
/// client long before it answers.
///
/// Both the API and the post-collection hook call this, so a rule change and a
/// change to the pass itself can never reach one path and miss the other.
pub fn classify_pending(
    store: &eltdx_store::Store,
    limit: i64,
    all: bool,
) -> Result<ClassifySummary, eltdx_store::StoreError> {
    let rules = store.list_classify_rules()?;
    let (classifier, build) = Classifier::build(&rules);
    let targets = store.list_articles_to_classify(limit, all)?;
    let mut classified = 0_usize;
    let mut fallback = 0_usize;
    for target in &targets {
        let verdict = classifier.classify(target);
        if verdict.category.ends_with(".other") {
            fallback += 1;
        }
        store.apply_classification(&verdict, RULE_VERSION)?;
        classified += 1;
    }
    let remaining = store
        .classification_stats()?
        .into_iter()
        .find(|(bucket, _)| bucket == "<unclassified>")
        .map(|(_, count)| count)
        .unwrap_or(0);
    Ok(ClassifySummary {
        classified,
        fallback,
        remaining,
        rules: build.compiled,
        invalid_rules: build.invalid,
    })
}

/// Importance is a property of the category, not of the wording.
///
/// Deriving it from a keyword match would make two articles in the same
/// category disagree about their own importance, which defeats the sort.
fn importance_of(category: &str) -> i64 {
    match category {
        // 3: can change the investment case
        "ann.risk.delisting"
        | "ann.risk.investigation"
        | "ann.capital.restructure"
        | "ann.trading.suspension" => 3,
        // 2: needs same-day attention
        "ann.performance.forecast"
        | "ann.performance.express"
        | "ann.equity.increase"
        | "ann.equity.reduce"
        | "ann.equity.buyback"
        | "ann.equity.incentive"
        | "ann.equity.placement"
        | "ann.capital.contract"
        | "ann.capital.acquisition"
        | "ann.risk.penalty"
        | "ann.risk.litigation"
        | "ann.risk.occupation"
        | "ann.dividend.plan"
        | "news.research.rating" => 2,
        // 1: can be read later
        "ann.governance.board"
        | "ann.governance.shareholder"
        | "ann.governance.personnel"
        | "ann.ir.survey"
        | "ann.ir.roadshow"
        | "ann.trading.abnormal"
        | "ann.trading.inquiry"
        | "news.policy.regulator"
        | "news.policy.industry"
        | "news.macro.monetary" => 1,
        _ => 0,
    }
}

/// Directional words, checked in this order: a title with both "增持" and
/// "减持" is a reduction story, so the negative list runs first. The word lists
/// are bag-of-words on purpose — anything cleverer needs a model, and a model
/// that cannot explain itself is not usable here.
const NEGATIVE: [&str; 9] = [
    "减持",
    "处罚",
    "诉讼",
    "退市",
    "下调",
    "亏损",
    "立案",
    "警示函",
    "终止",
];
const POSITIVE: [&str; 7] = ["增持", "回购", "中标", "涨价", "上调", "扭亏", "突破"];

fn sentiment_of(_domain: Domain, title: &str) -> Option<i64> {
    // The design document scopes sentiment to news, but its own word list
    // ("减持/处罚/退市") is announcement vocabulary, and a reduction notice is
    // the single most directional item in the feed. Both domains are scored;
    // everything unstated stays NULL rather than being called neutral.
    if NEGATIVE.iter().any(|word| title.contains(word)) {
        return Some(-1);
    }
    if POSITIVE.iter().any(|word| title.contains(word)) {
        return Some(1);
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rule(id: i64, category: &str, applies_to: &str, pattern: &str, weight: f64) -> ClassifyRule {
        ClassifyRule {
            id,
            category: category.to_owned(),
            applies_to: applies_to.to_owned(),
            pattern: pattern.to_owned(),
            weight,
            priority: 10,
            rule_version: RULE_VERSION.to_owned(),
        }
    }

    fn target(dataset: &str, title: &str) -> ClassifyTarget {
        ClassifyTarget {
            id: 1,
            dataset: dataset.to_owned(),
            title: title.to_owned(),
            summary: None,
        }
    }

    fn classifier(rules: Vec<ClassifyRule>) -> Classifier {
        let (classifier, report) = Classifier::build(&rules);
        assert!(report.invalid.is_empty(), "invalid: {:?}", report.invalid);
        classifier
    }

    #[test]
    fn the_higher_weight_category_wins() {
        let classifier = classifier(vec![
            rule(1, "ann.governance.board", "ann", "董事会决议", 0.6),
            rule(2, "ann.equity.reduce", "ann", "减持", 1.3),
        ]);
        let verdict = classifier.classify(&target(
            "news.announcement",
            "关于控股股东减持股份及董事会决议的公告",
        ));
        assert_eq!(verdict.category, "ann.equity.reduce");
        // The board meeting is still a real label, just not the primary one.
        assert!(verdict
            .tags
            .iter()
            .any(|(tag, _)| tag == "ann.governance.board"));
        assert_eq!(verdict.importance, 2);
        assert_eq!(verdict.sentiment, Some(-1));
    }

    #[test]
    fn announcements_do_not_pick_up_news_rules() {
        let classifier = classifier(vec![rule(1, "news.macro.data", "news", "CPI", 1.2)]);
        let verdict = classifier.classify(&target("news.announcement", "关于 CPI 的说明"));
        assert_eq!(verdict.category, "ann.other");
        assert_eq!(verdict.confidence, 0.0);
    }

    #[test]
    fn an_unmatched_title_lands_in_the_domain_fallback() {
        let classifier = classifier(vec![rule(1, "news.macro.data", "news", "CPI", 1.2)]);
        let plain = classifier.classify(&target("news.market", "午后两市震荡整理"));
        assert_eq!(plain.category, "news.other");
        assert!(plain.tags.is_empty());
        let announcement = classifier.classify(&target("news.announcement", "某公司公告"));
        assert_eq!(announcement.category, "ann.other");
    }

    #[test]
    fn regulatory_risk_outranks_named_entities() {
        let classifier = classifier(vec![
            rule(1, "ann.risk.delisting", "ann", "退市风险警示", 1.5),
            rule(2, "ann.governance.personnel", "ann", "董事长", 0.8),
        ]);
        let verdict = classifier.classify(&target(
            "news.announcement",
            "董事长辞职暨股票可能被实施退市风险警示的公告",
        ));
        assert_eq!(verdict.category, "ann.risk.delisting");
        assert_eq!(verdict.importance, 3);
    }

    #[test]
    fn sentiment_is_only_set_when_a_word_states_it() {
        let classifier = classifier(vec![rule(1, "ann.ir.survey", "ann", "调研", 1.0)]);
        let neutral = classifier.classify(&target("news.announcement", "投资者关系活动记录表"));
        assert_eq!(neutral.sentiment, None);
        let bad = classifier.classify(&target("news.announcement", "关于收到警示函的公告"));
        assert_eq!(bad.sentiment, Some(-1));
        // A title carrying both directions is read as the negative one.
        let mixed = classifier.classify(&target("news.announcement", "增持计划终止公告"));
        assert_eq!(mixed.sentiment, Some(-1));
    }

    #[test]
    fn an_invalid_pattern_is_reported_not_dropped_silently() {
        let (classifier, report) =
            Classifier::build(&[rule(9, "ann.other", "ann", "(unclosed", 1.0)]);
        assert_eq!(report.compiled, 0);
        assert_eq!(report.invalid.len(), 1);
        assert_eq!(classifier.rule_count(), 0);
    }
}
