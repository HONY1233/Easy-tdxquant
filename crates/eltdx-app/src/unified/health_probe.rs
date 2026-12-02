//! Single-instance probe parsing.
//!
//! The desktop app decides whether another process already owns its data
//! directory by reading that process's `/api/health` body. Keeping the parsing
//! here (instead of inside the Windows-only GUI module) lets the logic run
//! under the Linux test suite; the GUI only supplies the HTTP response bytes.

use std::path::Path;

/// True when `response` is an eltdx console that reports `db` as its database.
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) fn owns_database(response: &str, db: &Path) -> bool {
    let Some(body) = response.split_once("\r\n\r\n").map(|(_, body)| body) else {
        return false;
    };
    let Ok(value) = serde_json::from_str::<serde_json::Value>(body) else {
        return false;
    };
    value["service"].as_str() == Some("eltdx-console")
        && value["db"]["path"]
            .as_str()
            .is_some_and(|running| Path::new(running) == db)
}

#[cfg(test)]
mod tests {
    use super::owns_database;
    use std::path::Path;

    fn response(body: &str) -> String {
        format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\n\r\n{body}")
    }

    #[test]
    fn recognises_our_console_for_the_same_database() {
        let body = r#"{"ok":true,"service":"eltdx-console","db":{"path":"/data/console.db"}}"#;
        assert!(owns_database(
            &response(body),
            Path::new("/data/console.db")
        ));
    }

    #[test]
    fn ignores_other_databases_services_and_malformed_bodies() {
        let other = r#"{"service":"eltdx-console","db":{"path":"/data/other.db"}}"#;
        assert!(!owns_database(
            &response(other),
            Path::new("/data/console.db")
        ));

        let foreign = r#"{"service":"nginx","db":{"path":"/data/console.db"}}"#;
        assert!(!owns_database(
            &response(foreign),
            Path::new("/data/console.db")
        ));

        assert!(!owns_database(
            &response("not json"),
            Path::new("/data/console.db")
        ));
        assert!(!owns_database(
            "HTTP/1.1 500 Oops",
            Path::new("/data/console.db")
        ));
        assert!(!owns_database(
            &response(r#"{"service":"eltdx-console"}"#),
            Path::new("/data/console.db")
        ));
    }
}
