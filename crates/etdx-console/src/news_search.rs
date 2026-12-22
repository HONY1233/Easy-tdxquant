//! Keyword filter selection for news queries.
//!
//! The v20 schema keeps an FTS5 trigram index (`news_fts`) over titles,
//! summaries and bodies. Trigram queries need at least three characters, so
//! shorter terms keep using the existing `LIKE` path.

#[derive(Debug, Clone)]
pub(crate) struct NewsKeywordFilter {
    fts: bool,
    value: String,
}

impl NewsKeywordFilter {
    pub(crate) fn from_keyword(keyword: Option<&str>) -> Option<Self> {
        let trimmed = keyword.map(str::trim).filter(|value| !value.is_empty())?;
        if trimmed.chars().count() >= 3 {
            Some(Self {
                fts: true,
                value: fts_phrase(trimmed),
            })
        } else {
            Some(Self {
                fts: false,
                value: format!("%{}%", escape_like(trimmed)),
            })
        }
    }

    pub(crate) fn value(&self) -> &str {
        &self.value
    }

    /// SQL predicate referencing `placeholder`; callers still wrap it in
    /// `(?N IS NULL OR ...)` so an absent keyword remains a no-op.
    pub(crate) fn clause(&self, table_alias: &str, placeholder: &str) -> String {
        if self.fts {
            format!(
                "{table_alias}.id IN (SELECT rowid FROM news_fts WHERE news_fts MATCH {placeholder})"
            )
        } else {
            format!(
                "({table_alias}.title LIKE {placeholder} ESCAPE '\\' \
                 OR {table_alias}.summary LIKE {placeholder} ESCAPE '\\' \
                 OR EXISTS (SELECT 1 FROM news_bodies b \
                            WHERE b.article_id = {table_alias}.id \
                              AND b.content LIKE {placeholder} ESCAPE '\\'))"
            )
        }
    }
}

fn fts_phrase(value: &str) -> String {
    let mut out = String::with_capacity(value.len() + 2);
    out.push('"');
    for character in value.chars() {
        if character == '"' {
            out.push('"');
        }
        out.push(character);
    }
    out.push('"');
    out
}

fn escape_like(value: &str) -> String {
    let mut escaped = String::with_capacity(value.len());
    for character in value.chars() {
        if matches!(character, '%' | '_' | '\\') {
            escaped.push('\\');
        }
        escaped.push(character);
    }
    escaped
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_keywords_stay_on_like_and_long_ones_use_fts() {
        let short = match NewsKeywordFilter::from_keyword(Some("芯片")) {
            Some(filter) => filter,
            None => panic!("short keyword should produce a filter"),
        };
        assert!(!short.fts);
        assert_eq!(short.value(), "%芯片%");
        assert!(short.clause("a", "?1").contains("LIKE ?1"));

        let long = match NewsKeywordFilter::from_keyword(Some("半导体 \"芯片\"")) {
            Some(filter) => filter,
            None => panic!("long keyword should produce a filter"),
        };
        assert!(long.fts);
        assert_eq!(long.value(), "\"半导体 \"\"芯片\"\"\"");
        assert!(long.clause("a", "?1").contains("news_fts MATCH ?1"));

        assert!(NewsKeywordFilter::from_keyword(Some("   ")).is_none());
        assert!(NewsKeywordFilter::from_keyword(None).is_none());
    }
}
