//! Forward-only SQLite schema for the local console.

pub const SCHEMA_VERSION: i64 = 40;

pub const MIGRATION_1: &str = r#"
CREATE TABLE IF NOT EXISTS schema_migrations (
    version INTEGER PRIMARY KEY,
    applied_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS settings (
    key TEXT PRIMARY KEY,
    value TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS admin_users (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    username TEXT NOT NULL UNIQUE,
    password_hash TEXT NOT NULL,
    role TEXT NOT NULL DEFAULT 'admin',
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS admin_sessions (
    token_hash TEXT PRIMARY KEY,
    user_id INTEGER NOT NULL REFERENCES admin_users(id) ON DELETE CASCADE,
    expires_at TEXT NOT NULL,
    last_seen TEXT NOT NULL,
    created_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS collection_tasks (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    name TEXT NOT NULL,
    port INTEGER NOT NULL,
    dataset TEXT NOT NULL,
    method TEXT NOT NULL,
    params_json TEXT NOT NULL,
    mode TEXT NOT NULL CHECK (mode IN ('full', 'incremental', 'backfill', 'refresh')),
    watermark_type TEXT,
    overlap_days INTEGER NOT NULL DEFAULT 0 CHECK (overlap_days >= 0),
    shard_size INTEGER NOT NULL DEFAULT 100 CHECK (shard_size > 0),
    max_pages INTEGER,
    max_records INTEGER,
    schedule_kind TEXT NOT NULL DEFAULT 'manual',
    schedule_expr TEXT,
    enabled INTEGER NOT NULL DEFAULT 1 CHECK (enabled IN (0, 1)),
    timeout_ms INTEGER NOT NULL DEFAULT 8000 CHECK (timeout_ms > 0),
    retry INTEGER NOT NULL DEFAULT 2 CHECK (retry >= 0),
    concurrency INTEGER NOT NULL DEFAULT 1 CHECK (concurrency > 0),
    retention_days INTEGER,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS collection_runs (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    task_id INTEGER NOT NULL REFERENCES collection_tasks(id) ON DELETE CASCADE,
    "trigger" TEXT NOT NULL,
    mode TEXT NOT NULL CHECK (mode IN ('full', 'incremental', 'backfill', 'refresh')),
    range_start TEXT,
    range_end TEXT,
    watermark_before TEXT,
    watermark_after TEXT,
    pages INTEGER NOT NULL DEFAULT 0,
    resumed_from INTEGER REFERENCES collection_runs(id),
    started_at TEXT NOT NULL,
    finished_at TEXT,
    status TEXT NOT NULL,
    rows INTEGER NOT NULL DEFAULT 0,
    bytes INTEGER NOT NULL DEFAULT 0,
    error TEXT,
    duration_ms INTEGER
);

CREATE TABLE IF NOT EXISTS dataset_state (
    dataset TEXT NOT NULL,
    scope_key TEXT NOT NULL,
    watermark TEXT,
    last_full_at TEXT,
    last_incremental_at TEXT,
    last_run_id INTEGER,
    status TEXT NOT NULL DEFAULT 'idle',
    rows INTEGER NOT NULL DEFAULT 0,
    updated_at TEXT NOT NULL,
    PRIMARY KEY (dataset, scope_key)
);

CREATE TABLE IF NOT EXISTS collection_checkpoints (
    run_id INTEGER NOT NULL REFERENCES collection_runs(id) ON DELETE CASCADE,
    shard_key TEXT NOT NULL,
    cursor_json TEXT NOT NULL,
    status TEXT NOT NULL DEFAULT 'pending',
    rows INTEGER NOT NULL DEFAULT 0,
    updated_at TEXT NOT NULL,
    PRIMARY KEY (run_id, shard_key)
);

CREATE TABLE IF NOT EXISTS collected_payloads (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    run_id INTEGER,
    port INTEGER NOT NULL,
    dataset TEXT NOT NULL,
    code TEXT NOT NULL,
    trade_date TEXT NOT NULL DEFAULT '',
    params_hash TEXT NOT NULL,
    payload_json TEXT NOT NULL,
    fetched_at TEXT NOT NULL,
    UNIQUE (dataset, code, trade_date, params_hash)
);

CREATE TABLE IF NOT EXISTS quote_snapshots (
    code TEXT NOT NULL,
    ts TEXT NOT NULL,
    price REAL,
    pre_close REAL,
    open REAL,
    high REAL,
    low REAL,
    volume REAL,
    amount REAL,
    depth_json TEXT,
    run_id INTEGER,
    PRIMARY KEY (code, ts)
);

CREATE TABLE IF NOT EXISTS kline_bars (
    code TEXT NOT NULL,
    source TEXT NOT NULL,
    period TEXT NOT NULL,
    adjust TEXT NOT NULL,
    trade_date TEXT NOT NULL,
    open REAL,
    high REAL,
    low REAL,
    close REAL,
    volume REAL,
    amount REAL,
    run_id INTEGER,
    PRIMARY KEY (code, source, period, adjust, trade_date)
);

CREATE TABLE IF NOT EXISTS company_info_sections (
    code TEXT NOT NULL,
    market TEXT NOT NULL,
    filename TEXT NOT NULL,
    "offset" INTEGER NOT NULL,
    length INTEGER NOT NULL,
    section_name TEXT,
    text TEXT NOT NULL,
    fetched_at TEXT NOT NULL,
    run_id INTEGER,
    PRIMARY KEY (code, market, filename, "offset")
);

CREATE TABLE IF NOT EXISTS bond_metrics (
    code TEXT NOT NULL,
    trade_date TEXT NOT NULL,
    bond_price REAL,
    conversion_price REAL,
    conversion_value REAL,
    premium_rate REAL,
    run_id INTEGER,
    PRIMARY KEY (code, trade_date)
);

CREATE TABLE IF NOT EXISTS fund_components (
    fund_code TEXT NOT NULL,
    report_date TEXT NOT NULL,
    symbol TEXT NOT NULL,
    name TEXT,
    quantity REAL,
    weight REAL,
    market_value REAL,
    run_id INTEGER,
    PRIMARY KEY (fund_code, report_date, symbol)
);

CREATE TABLE IF NOT EXISTS minute_bars (
    code TEXT NOT NULL,
    trade_date TEXT NOT NULL,
    minute TEXT NOT NULL,
    price REAL,
    volume REAL,
    amount REAL,
    avg_price REAL,
    run_id INTEGER,
    PRIMARY KEY (code, trade_date, minute)
);

CREATE TABLE IF NOT EXISTS trade_ticks (
    code TEXT NOT NULL,
    trade_date TEXT NOT NULL,
    seq INTEGER NOT NULL,
    time TEXT,
    price REAL,
    volume REAL,
    side TEXT,
    run_id INTEGER,
    PRIMARY KEY (code, trade_date, seq)
);

CREATE TABLE IF NOT EXISTS f10_documents (
    code TEXT NOT NULL,
    entry TEXT NOT NULL,
    section TEXT NOT NULL,
    payload_json TEXT NOT NULL,
    fetched_at TEXT NOT NULL,
    run_id INTEGER,
    PRIMARY KEY (code, entry, section)
);

CREATE TABLE IF NOT EXISTS change_log (
    seq INTEGER PRIMARY KEY AUTOINCREMENT,
    dataset TEXT NOT NULL,
    scope_key TEXT NOT NULL,
    op TEXT NOT NULL,
    row_key TEXT NOT NULL,
    payload_json TEXT NOT NULL,
    created_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS mcp_tools (
    tool_name TEXT PRIMARY KEY,
    enabled INTEGER NOT NULL DEFAULT 1 CHECK (enabled IN (0, 1)),
    updated_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS mcp_call_log (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    tool TEXT NOT NULL,
    params_digest TEXT NOT NULL,
    started_at TEXT NOT NULL,
    duration_ms INTEGER NOT NULL DEFAULT 0,
    ok INTEGER NOT NULL CHECK (ok IN (0, 1)),
    error_code TEXT
);

CREATE TABLE IF NOT EXISTS audit_log (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    ts TEXT NOT NULL,
    actor TEXT NOT NULL,
    action TEXT NOT NULL,
    target TEXT NOT NULL,
    detail_json TEXT NOT NULL DEFAULT '{}',
    ip TEXT
);

CREATE INDEX IF NOT EXISTS idx_runs_task_started ON collection_runs(task_id, started_at DESC);
CREATE INDEX IF NOT EXISTS idx_checkpoints_run_status ON collection_checkpoints(run_id, status);
CREATE INDEX IF NOT EXISTS idx_payloads_dataset_fetched ON collected_payloads(dataset, fetched_at);
CREATE INDEX IF NOT EXISTS idx_payloads_code ON collected_payloads(code);
CREATE INDEX IF NOT EXISTS idx_klines_code_date ON kline_bars(code, trade_date DESC);
CREATE INDEX IF NOT EXISTS idx_quotes_ts ON quote_snapshots(ts DESC);
CREATE INDEX IF NOT EXISTS idx_minutes_code_date ON minute_bars(code, trade_date DESC);
CREATE INDEX IF NOT EXISTS idx_ticks_code_date ON trade_ticks(code, trade_date DESC);
CREATE INDEX IF NOT EXISTS idx_changes_created ON change_log(created_at);
CREATE INDEX IF NOT EXISTS idx_audit_ts ON audit_log(ts DESC);

INSERT OR IGNORE INTO settings(key, value, updated_at) VALUES
    ('console.port', '8787', strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    ('data.retention.raw_days', '7', strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    ('data.retention.snapshot_days', '30', strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    ('data.retention.change_days', '7', strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    ('security.remote_bind', 'false', strftime('%Y-%m-%dT%H:%M:%fZ', 'now'));
"#;

pub const MIGRATION_2: &str = r#"
CREATE TABLE IF NOT EXISTS news_channels (
    source TEXT NOT NULL,
    channel_id INTEGER NOT NULL,
    name TEXT NOT NULL,
    group_name TEXT,
    enabled INTEGER NOT NULL DEFAULT 1 CHECK (enabled IN (0, 1)),
    updated_at TEXT NOT NULL,
    PRIMARY KEY (source, channel_id)
);

CREATE TABLE IF NOT EXISTS news_articles (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    dataset TEXT NOT NULL,
    source TEXT NOT NULL,
    scope_type TEXT NOT NULL,
    scope_key TEXT NOT NULL,
    code TEXT,
    channel_id INTEGER,
    kind TEXT NOT NULL,
    rec_id TEXT NOT NULL,
    article_key TEXT NOT NULL,
    title TEXT NOT NULL,
    published_at TEXT,
    summary TEXT,
    info_src TEXT,
    url TEXT,
    attach_file TEXT,
    is_research INTEGER NOT NULL DEFAULT 0 CHECK (is_research IN (0, 1)),
    content_hash TEXT,
    first_seen_at TEXT NOT NULL,
    last_seen_at TEXT NOT NULL,
    run_id INTEGER,
    UNIQUE (source, scope_key, article_key)
);

CREATE TABLE IF NOT EXISTS news_bodies (
    article_id INTEGER NOT NULL REFERENCES news_articles(id) ON DELETE CASCADE,
    detail_type TEXT NOT NULL,
    content TEXT NOT NULL,
    content_hash TEXT,
    fetched_at TEXT NOT NULL,
    run_id INTEGER,
    PRIMARY KEY (article_id, detail_type)
);

CREATE INDEX IF NOT EXISTS idx_news_articles_published
    ON news_articles(dataset, published_at DESC, id DESC);
CREATE INDEX IF NOT EXISTS idx_news_articles_scope
    ON news_articles(scope_key, published_at DESC);
CREATE INDEX IF NOT EXISTS idx_news_articles_code
    ON news_articles(code, published_at DESC);
CREATE INDEX IF NOT EXISTS idx_news_articles_channel
    ON news_articles(channel_id, published_at DESC);
CREATE INDEX IF NOT EXISTS idx_news_articles_last_seen
    ON news_articles(last_seen_at);
CREATE INDEX IF NOT EXISTS idx_news_bodies_fetched
    ON news_bodies(fetched_at);

INSERT OR IGNORE INTO settings(key, value, updated_at) VALUES
    ('data.retention.news_days', '365', strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    ('data.retention.news_body_days', '90', strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    ('news.max_pages', '20', strftime('%Y-%m-%dT%H:%M:%fZ', 'now'));
"#;

pub const MIGRATION_3: &str = r#"
CREATE TABLE IF NOT EXISTS financial_snapshots (
    code TEXT NOT NULL,
    updated_date TEXT NOT NULL,
    ipo_date TEXT,
    eps REAL,
    bvps REAL,
    total_assets REAL,
    net_assets REAL,
    revenue REAL,
    net_profit REAL,
    operating_profit REAL,
    total_shares REAL,
    float_shares REAL,
    shareholders INTEGER,
    province_code INTEGER,
    industry_code INTEGER,
    run_id INTEGER,
    PRIMARY KEY (code, updated_date)
);

CREATE TABLE IF NOT EXISTS capital_changes (
    code TEXT NOT NULL,
    change_date TEXT NOT NULL,
    category INTEGER NOT NULL,
    category_name TEXT,
    c1 REAL,
    c2 REAL,
    c3 REAL,
    c4 REAL,
    run_id INTEGER,
    PRIMARY KEY (code, change_date, category)
);

CREATE INDEX IF NOT EXISTS idx_financial_snapshots_code
    ON financial_snapshots(code, updated_date DESC);
CREATE INDEX IF NOT EXISTS idx_capital_changes_code
    ON capital_changes(code, change_date DESC);
"#;

pub const MIGRATION_4: &str = r#"
CREATE TABLE IF NOT EXISTS financial_reports (
    code TEXT NOT NULL,
    market_id INTEGER NOT NULL,
    report_date TEXT NOT NULL DEFAULT '',
    field_count INTEGER NOT NULL,
    fields_json TEXT NOT NULL,
    source_file TEXT NOT NULL,
    fetched_at TEXT NOT NULL,
    run_id INTEGER,
    PRIMARY KEY (code, market_id, report_date, source_file)
);

CREATE TABLE IF NOT EXISTS financial_archives (
    filename TEXT PRIMARY KEY,
    records INTEGER NOT NULL DEFAULT 0,
    reports INTEGER NOT NULL DEFAULT 0,
    field_count INTEGER,
    status TEXT NOT NULL,
    error TEXT,
    fetched_at TEXT NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_financial_reports_code
    ON financial_reports(code, report_date DESC);
CREATE INDEX IF NOT EXISTS idx_financial_reports_file
    ON financial_reports(source_file);
"#;

/// v5: retention-friendly index.
///
/// `prune_payloads_before` filters on `fetched_at` alone, but the only payload
/// index was `(dataset, fetched_at)`, so the leftmost-prefix rule made that
/// delete a full scan. Nothing is dropped here; this migration is index-only.
/// (The news retention columns are already indexed in v2.)
pub const MIGRATION_5: &str = r#"
CREATE INDEX IF NOT EXISTS idx_payloads_fetched ON collected_payloads(fetched_at);
"#;
/// v6 step 1: the shard snapshot column.
///
/// `ALTER TABLE ... ADD COLUMN` is not idempotent, so `Store::migrate` checks
/// `pragma_table_info` first and runs this only when the column is missing.
pub const MIGRATION_6_ADD_SHARDS: &str = r#"
ALTER TABLE collection_runs ADD COLUMN total_shards INTEGER;
"#;

/// v6 step 2: run snapshot, status guard, and removal of the pre-3.4.8 login
/// tables.
///
/// `total_shards` is a snapshot, not a derived value: the shard count used to be
/// recomputed from the task definition at read time, so editing a task rewrote
/// the denominator of every historical run. Old rows keep `NULL` and the reader
/// falls back to the derivation for them.
///
/// The status guard is a trigger rather than a `CHECK` because SQLite cannot add
/// a constraint to an existing table. Rebuilding `collection_runs` would mean
/// dropping the self-referencing `resumed_from` foreign key and the incoming
/// `collection_checkpoints` key, which is a far larger risk than one ABORT.
///
/// `admin_sessions` is dropped before `admin_users` because it may carry the
/// foreign key. Both were unreachable from code since 3.4.8; this migration runs
/// only after `Store` has written a pre-migration backup next to the database.
pub const MIGRATION_6: &str = r#"
CREATE TRIGGER IF NOT EXISTS trg_runs_status_insert
BEFORE INSERT ON collection_runs
WHEN NEW.status NOT IN ('running', 'success', 'failed', 'cancelled', 'paused')
BEGIN
    SELECT RAISE(ABORT, 'collection_runs.status must be running/success/failed/cancelled/paused');
END;

CREATE TRIGGER IF NOT EXISTS trg_runs_status_update
BEFORE UPDATE OF status ON collection_runs
WHEN NEW.status NOT IN ('running', 'success', 'failed', 'cancelled', 'paused')
BEGIN
    SELECT RAISE(ABORT, 'collection_runs.status must be running/success/failed/cancelled/paused');
END;

DROP TABLE IF EXISTS admin_sessions;
DROP TABLE IF EXISTS admin_users;
"#;

/// v7 step 1: the attempt-tracking columns.
///
/// `ADD COLUMN` is not idempotent, so each column is guarded by
/// `pragma_table_info` in [`crate`]'s `migrate`. They are split from the rest of
/// v7 for the same reason v6 split `total_shards`.
///
/// `last_attempt_at` is the column that makes monitoring possible at all.
/// Before it, "never tried" and "tried and failed" were indistinguishable: both
/// simply had no `dataset_state` row, so a dataset that had been failing for a
/// month still showed the green `status='success'` of its last good run.
pub const MIGRATION_7_ADD_COLUMNS: [(&str, &str); 3] = [
    (
        "last_attempt_at",
        "ALTER TABLE dataset_state ADD COLUMN last_attempt_at TEXT",
    ),
    (
        "last_error",
        "ALTER TABLE dataset_state ADD COLUMN last_error TEXT",
    ),
    (
        "consecutive_failures",
        "ALTER TABLE dataset_state ADD COLUMN consecutive_failures INTEGER NOT NULL DEFAULT 0",
    ),
];

/// v7 step 2: state-machine guard, freshness expectations, and the backfill
/// that gives existing rows an attempt time.
///
/// `status` becomes a four-value machine (`idle/running/success/failed`). It was
/// a free-form TEXT column whose only writer hardcoded `'success'`; the trigger
/// is the same trade-off v6 made for `collection_runs` — SQLite cannot add a
/// CHECK to an existing table, and rebuilding `dataset_state` to get one is not
/// worth it.
///
/// The backfill is not cosmetic. Every legacy row is a *successful* run (that is
/// the only thing the old code could write), so copying `updated_at` into
/// `last_attempt_at` states exactly what is known and nothing more. Without it
/// every pre-v7 dataset would look like it had never been attempted and would be
/// reported `dead` on the first read.
pub const MIGRATION_7: &str = r#"
UPDATE dataset_state
SET last_attempt_at = COALESCE(last_full_at, last_incremental_at, updated_at)
WHERE last_attempt_at IS NULL;

UPDATE dataset_state SET status = 'success' WHERE status NOT IN ('idle', 'running', 'success', 'failed');

CREATE TRIGGER IF NOT EXISTS trg_dataset_state_status_insert
BEFORE INSERT ON dataset_state
WHEN NEW.status NOT IN ('idle', 'running', 'success', 'failed')
BEGIN
    SELECT RAISE(ABORT, 'dataset_state.status must be idle/running/success/failed');
END;

CREATE TRIGGER IF NOT EXISTS trg_dataset_state_status_update
BEFORE UPDATE OF status ON dataset_state
WHEN NEW.status NOT IN ('idle', 'running', 'success', 'failed')
BEGIN
    SELECT RAISE(ABORT, 'dataset_state.status must be idle/running/success/failed');
END;

CREATE TABLE IF NOT EXISTS dataset_expectations (
    dataset_prefix  TEXT PRIMARY KEY,
    max_lag_hours   INTEGER NOT NULL CHECK (max_lag_hours > 0),
    stale_lag_hours INTEGER NOT NULL CHECK (stale_lag_hours >= max_lag_hours)
);

INSERT OR IGNORE INTO dataset_expectations(dataset_prefix, max_lag_hours, stale_lag_hours) VALUES
    ('kline.daily',  24,  72),
    ('kline.',       24,  72),
    ('minute.today', 24,  72),
    ('minute.',      24,  72),
    ('trade.',       24,  72),
    ('news.',         6,  48),
    ('quote.',        1,   6),
    ('default',      24,  72);
"#;

/// v8: storage-side housekeeping that needs no table rebuild.
///
/// Two measured facts drive this migration:
///
/// * `trade_ticks` has PK `(code, trade_date, seq)` and `minute_bars` has PK
///   `(code, trade_date, minute)`. Their secondary indexes
///   `idx_ticks_code_date` / `idx_minutes_code_date` repeat the PK prefix, so
///   they add write cost and 23% of the file size while answering nothing the
///   PK index cannot (SQLite scans a PK index backwards for `DESC`).
///   `kline_bars` keeps its index: its PK's second column is `source`, so
///   `idx_klines_code_date` does provide an order the PK cannot.
/// * The three market-detail tables had **no** retention policy at all — every
///   row ever collected stayed forever. The settings below make them
///   addressable; nothing is deleted by migrating.
///
/// `ticks_days` defaults to `-1` (keep) rather than the 5 days the capacity
/// analysis recommends. A migration that starts deleting gigabytes of history
/// on first boot is a surprise, not an optimisation: the window is opt-in via
/// `PUT /api/maintenance/policy` once the operator has read the prune report.
pub const MIGRATION_8: &str = r#"
DROP INDEX IF EXISTS idx_ticks_code_date;
DROP INDEX IF EXISTS idx_minutes_code_date;

CREATE TABLE IF NOT EXISTS watch_codes (
    code TEXT PRIMARY KEY,
    note TEXT,
    created_at TEXT NOT NULL
);

INSERT OR IGNORE INTO settings(key, value, updated_at) VALUES
    ('data.retention.ticks_days',       '-1',  strftime('%Y-%m-%dT%H:%M:%fZ','now')),
    ('data.retention.ticks_days_watch', '60',  strftime('%Y-%m-%dT%H:%M:%fZ','now')),
    ('data.retention.minutes_days',     '365', strftime('%Y-%m-%dT%H:%M:%fZ','now')),
    ('data.retention.klines_days',      '-1',  strftime('%Y-%m-%dT%H:%M:%fZ','now'));
"#;

/// v9 step 1: the classification columns on `news_articles`.
///
/// Six `ADD COLUMN`s, each guarded in `migrate` like v7's. They are nullable or
/// defaulted on purpose: every existing article predates the classifier, and a
/// `NOT NULL` category would force a fabricated value at migration time.
pub const MIGRATION_9_ADD_COLUMNS: [(&str, &str); 6] = [
    (
        "category",
        "ALTER TABLE news_articles ADD COLUMN category TEXT",
    ),
    (
        "importance",
        "ALTER TABLE news_articles ADD COLUMN importance INTEGER NOT NULL DEFAULT 0",
    ),
    (
        "sentiment",
        "ALTER TABLE news_articles ADD COLUMN sentiment INTEGER",
    ),
    (
        "classified_at",
        "ALTER TABLE news_articles ADD COLUMN classified_at TEXT",
    ),
    (
        "classify_source",
        "ALTER TABLE news_articles ADD COLUMN classify_source TEXT",
    ),
    (
        "classify_conf",
        "ALTER TABLE news_articles ADD COLUMN classify_conf REAL",
    ),
];

/// v9 step 2: the classification dictionary, the multi-label table, the rule
/// table, and enough seed data for the classifier to work on first boot.
///
/// Every classification result is traceable: `classify_source` names the
/// producer (`rule:v1`), `classify_conf` the score, `classified_at` the time.
/// Without those three, a re-run cannot tell its own output from a hand edit.
///
/// One `other` leaf is added beyond the design document's 67 subclasses:
/// `ann.other`. The document's fallback section names it but its code table
/// omits it, which would have left the announcement fallback pointing at a row
/// nobody inserts. `news.other` was already in the document's 28.
///
/// Totals seeded: 17 groups + 68 leaves = 85 rows.
pub const MIGRATION_9: &str = r#"
CREATE TABLE IF NOT EXISTS news_categories (
    code       TEXT PRIMARY KEY,
    parent     TEXT,
    name       TEXT NOT NULL,
    level      INTEGER NOT NULL CHECK (level IN (1, 2)),
    applies_to TEXT NOT NULL,
    sort_order INTEGER NOT NULL DEFAULT 0,
    enabled    INTEGER NOT NULL DEFAULT 1 CHECK (enabled IN (0, 1))
);

INSERT OR IGNORE INTO news_categories(code, parent, name, level, applies_to, sort_order) VALUES
    ('ann.performance', NULL, '业绩财务', 1, 'ann', 100),
    ('ann.equity',      NULL, '股权权益', 1, 'ann', 200),
    ('ann.capital',     NULL, '资本运作', 1, 'ann', 300),
    ('ann.governance',  NULL, '公司治理', 1, 'ann', 400),
    ('ann.risk',        NULL, '风险合规', 1, 'ann', 500),
    ('ann.trading',     NULL, '交易披露', 1, 'ann', 600),
    ('ann.dividend',    NULL, '分红回报', 1, 'ann', 700),
    ('ann.ir',          NULL, '投资者关系', 1, 'ann', 800),
    ('ann.misc',        NULL, '其他公告', 1, 'ann', 900),
    ('news.macro',      NULL, '宏观', 1, 'news', 100),
    ('news.policy',     NULL, '政策监管', 1, 'news', 200),
    ('news.industry',   NULL, '行业', 1, 'news', 300),
    ('news.company',    NULL, '公司', 1, 'news', 400),
    ('news.market',     NULL, '市场', 1, 'news', 500),
    ('news.overseas',   NULL, '海外', 1, 'news', 600),
    ('news.research',   NULL, '研报', 1, 'news', 700),
    ('news.misc',       NULL, '其他', 1, 'news', 800);

INSERT OR IGNORE INTO news_categories(code, parent, name, level, applies_to, sort_order) VALUES
    ('ann.performance.forecast', 'ann.performance', '业绩预告', 2, 'ann', 101),
    ('ann.performance.express',  'ann.performance', '业绩快报', 2, 'ann', 102),
    ('ann.performance.report',   'ann.performance', '定期报告', 2, 'ann', 103),
    ('ann.performance.revision', 'ann.performance', '财务数据更正', 2, 'ann', 104),
    ('ann.equity.increase',      'ann.equity', '增持', 2, 'ann', 201),
    ('ann.equity.reduce',        'ann.equity', '减持', 2, 'ann', 202),
    ('ann.equity.buyback',       'ann.equity', '回购', 2, 'ann', 203),
    ('ann.equity.incentive',     'ann.equity', '股权激励', 2, 'ann', 204),
    ('ann.equity.employee',      'ann.equity', '员工持股', 2, 'ann', 205),
    ('ann.equity.placement',     'ann.equity', '定增配股', 2, 'ann', 206),
    ('ann.equity.unlock',        'ann.equity', '限售解禁', 2, 'ann', 207),
    ('ann.capital.restructure',  'ann.capital', '重大资产重组', 2, 'ann', 301),
    ('ann.capital.acquisition',  'ann.capital', '收购兼并', 2, 'ann', 302),
    ('ann.capital.investment',   'ann.capital', '对外投资', 2, 'ann', 303),
    ('ann.capital.spinoff',      'ann.capital', '分拆上市', 2, 'ann', 304),
    ('ann.capital.convertible',  'ann.capital', '可转债', 2, 'ann', 305),
    ('ann.capital.contract',     'ann.capital', '重大合同订单', 2, 'ann', 306),
    ('ann.governance.board',     'ann.governance', '董事会/监事会决议', 2, 'ann', 401),
    ('ann.governance.shareholder','ann.governance','股东大会', 2, 'ann', 402),
    ('ann.governance.personnel', 'ann.governance', '人事变动', 2, 'ann', 403),
    ('ann.governance.charter',   'ann.governance', '章程制度修订', 2, 'ann', 404),
    ('ann.governance.auditor',   'ann.governance', '审计机构变更', 2, 'ann', 405),
    ('ann.risk.litigation',      'ann.risk', '诉讼仲裁', 2, 'ann', 501),
    ('ann.risk.penalty',         'ann.risk', '违规处罚', 2, 'ann', 502),
    ('ann.risk.delisting',       'ann.risk', '退市风险', 2, 'ann', 503),
    ('ann.risk.pledge',          'ann.risk', '股权质押', 2, 'ann', 504),
    ('ann.risk.guarantee',       'ann.risk', '对外担保', 2, 'ann', 505),
    ('ann.risk.occupation',      'ann.risk', '资金占用', 2, 'ann', 506),
    ('ann.risk.investigation',   'ann.risk', '立案调查', 2, 'ann', 507),
    ('ann.trading.suspension',   'ann.trading', '停复牌', 2, 'ann', 601),
    ('ann.trading.abnormal',     'ann.trading', '异常波动', 2, 'ann', 602),
    ('ann.trading.clarification','ann.trading', '澄清公告', 2, 'ann', 603),
    ('ann.trading.inquiry',      'ann.trading', '问询函回复', 2, 'ann', 604),
    ('ann.trading.correction',   'ann.trading', '更正公告', 2, 'ann', 605),
    ('ann.dividend.plan',        'ann.dividend', '利润分配预案', 2, 'ann', 701),
    ('ann.dividend.impl',        'ann.dividend', '分红实施', 2, 'ann', 702),
    ('ann.dividend.bonus',       'ann.dividend', '送转股', 2, 'ann', 703),
    ('ann.ir.survey',            'ann.ir', '调研活动', 2, 'ann', 801),
    ('ann.ir.roadshow',          'ann.ir', '路演', 2, 'ann', 802),
    ('ann.other',                'ann.misc', '未归类公告', 2, 'ann', 999),
    ('news.macro.data',          'news.macro', '经济数据', 2, 'news', 101),
    ('news.macro.monetary',      'news.macro', '货币政策', 2, 'news', 102),
    ('news.macro.fiscal',        'news.macro', '财政政策', 2, 'news', 103),
    ('news.macro.fx',            'news.macro', '汇率', 2, 'news', 104),
    ('news.policy.regulator',    'news.policy', '监管动向', 2, 'news', 201),
    ('news.policy.industry',     'news.policy', '行业政策', 2, 'news', 202),
    ('news.policy.law',          'news.policy', '法规修订', 2, 'news', 203),
    ('news.industry.dynamics',   'news.industry', '产业动态', 2, 'news', 301),
    ('news.industry.price',      'news.industry', '价格供需', 2, 'news', 302),
    ('news.industry.capacity',   'news.industry', '产能扩张', 2, 'news', 303),
    ('news.industry.tech',       'news.industry', '技术突破', 2, 'news', 304),
    ('news.company.operation',   'news.company', '经营动态', 2, 'news', 401),
    ('news.company.order',       'news.company', '订单合同', 2, 'news', 402),
    ('news.company.expansion',   'news.company', '产能扩张', 2, 'news', 403),
    ('news.company.cooperation', 'news.company', '战略合作', 2, 'news', 404),
    ('news.company.personnel',   'news.company', '人事变动', 2, 'news', 405),
    ('news.market.flow',         'news.market', '资金面', 2, 'news', 501),
    ('news.market.northbound',   'news.market', '北向资金', 2, 'news', 502),
    ('news.market.anomaly',      'news.market', '异动', 2, 'news', 503),
    ('news.market.index',        'news.market', '指数', 2, 'news', 504),
    ('news.overseas.us',         'news.overseas', '美股', 2, 'news', 601),
    ('news.overseas.fed',        'news.overseas', '美联储', 2, 'news', 602),
    ('news.overseas.geopolitics','news.overseas', '地缘政治', 2, 'news', 603),
    ('news.overseas.commodity',  'news.overseas', '大宗商品', 2, 'news', 604),
    ('news.research.rating',     'news.research', '评级调整', 2, 'news', 701),
    ('news.research.target',     'news.research', '目标价', 2, 'news', 702),
    ('news.research.deep',       'news.research', '深度报告', 2, 'news', 703),
    ('news.other',               'news.misc', '未归类', 2, 'news', 899);

CREATE TABLE IF NOT EXISTS news_article_tags (
    article_id INTEGER NOT NULL REFERENCES news_articles(id) ON DELETE CASCADE,
    tag        TEXT NOT NULL,
    weight     REAL NOT NULL DEFAULT 1.0,
    source     TEXT NOT NULL,
    PRIMARY KEY (article_id, tag)
);

CREATE TABLE IF NOT EXISTS news_classify_rules (
    id           INTEGER PRIMARY KEY AUTOINCREMENT,
    category     TEXT NOT NULL,
    applies_to   TEXT NOT NULL,
    pattern      TEXT NOT NULL,
    weight       REAL NOT NULL DEFAULT 1.0,
    priority     INTEGER NOT NULL DEFAULT 0,
    rule_version TEXT NOT NULL,
    enabled      INTEGER NOT NULL DEFAULT 1 CHECK (enabled IN (0, 1))
);

INSERT INTO news_classify_rules(category, applies_to, pattern, weight, priority, rule_version)
SELECT * FROM (
    SELECT 'ann.risk.delisting',        'ann',  '退市风险警示|终止上市|暂停上市',          1.5, 100, 'v1'
    UNION ALL SELECT 'ann.risk.investigation',  'ann',  '立案调查|被立案|涉嫌信息披露违法', 1.5, 100, 'v1'
    UNION ALL SELECT 'ann.capital.restructure', 'ann',  '重大资产重组|发行股份购买资产|吸收合并', 1.4, 95, 'v1'
    UNION ALL SELECT 'ann.risk.occupation',     'ann',  '非经营性资金占用|违规担保',        1.4, 92, 'v1'
    UNION ALL SELECT 'ann.risk.penalty',        'ann',  '行政处罚|警示函|监管措施|通报批评', 1.3, 88, 'v1'
    UNION ALL SELECT 'ann.equity.reduce',       'ann',  '减持|集中竞价减持|大宗交易减持',    1.3, 80, 'v1'
    UNION ALL SELECT 'ann.equity.increase',     'ann',  '增持|增持计划|控股股东增持',        1.3, 80, 'v1'
    UNION ALL SELECT 'ann.equity.buyback',      'ann',  '回购股份|回购方案|股份回购',        1.3, 80, 'v1'
    UNION ALL SELECT 'ann.performance.forecast','ann',  '业绩预告|预计.*(增长|亏损|盈利)',   1.3, 78, 'v1'
    UNION ALL SELECT 'ann.performance.express', 'ann',  '业绩快报',                          1.2, 75, 'v1'
    UNION ALL SELECT 'ann.risk.litigation',     'ann',  '诉讼|仲裁',                         1.2, 72, 'v1'
    UNION ALL SELECT 'ann.equity.incentive',    'ann',  '限制性股票|股票期权|股权激励',      1.2, 70, 'v1'
    UNION ALL SELECT 'ann.equity.placement',    'ann',  '向特定对象发行|非公开发行|配股',    1.2, 70, 'v1'
    UNION ALL SELECT 'ann.trading.suspension',  'ann',  '停牌|复牌',                         1.2, 70, 'v1'
    UNION ALL SELECT 'ann.risk.pledge',         'ann',  '质押|解押',                         1.1, 66, 'v1'
    UNION ALL SELECT 'ann.risk.guarantee',      'ann',  '对外担保|担保额度',                 1.1, 65, 'v1'
    UNION ALL SELECT 'ann.trading.inquiry',     'ann',  '问询函|关注函',                     1.1, 65, 'v1'
    UNION ALL SELECT 'ann.dividend.plan',       'ann',  '利润分配预案|现金分红|分红方案',    1.1, 60, 'v1'
    UNION ALL SELECT 'ann.capital.contract',    'ann',  '重大合同|中标|框架协议',            1.1, 60, 'v1'
    UNION ALL SELECT 'ann.equity.employee',     'ann',  '员工持股计划',                      1.0, 55, 'v1'
    UNION ALL SELECT 'ann.equity.unlock',       'ann',  '限售股上市流通|解除限售',           1.0, 55, 'v1'
    UNION ALL SELECT 'ann.capital.acquisition', 'ann',  '收购|股权转让|要约收购',            1.0, 52, 'v1'
    UNION ALL SELECT 'ann.performance.report',  'ann',  '年度报告|半年度报告|季度报告',      1.0, 50, 'v1'
    UNION ALL SELECT 'ann.dividend.impl',       'ann',  '权益分派实施',                      0.9, 45, 'v1'
    UNION ALL SELECT 'ann.dividend.bonus',      'ann',  '资本公积转增|送股',                 0.9, 45, 'v1'
    UNION ALL SELECT 'ann.governance.personnel','ann',  '辞职|聘任|董事长|总经理|财务总监',  0.8, 40, 'v1'
    UNION ALL SELECT 'ann.trading.abnormal',    'ann',  '股票交易异常波动',                  0.8, 38, 'v1'
    UNION ALL SELECT 'ann.trading.clarification','ann', '澄清公告|澄清',                     0.8, 36, 'v1'
    UNION ALL SELECT 'ann.ir.survey',           'ann',  '投资者关系活动|调研活动',           0.7, 30, 'v1'
    UNION ALL SELECT 'ann.governance.board',    'ann',  '董事会决议|监事会决议',             0.6, 20, 'v1'
    UNION ALL SELECT 'news.research.rating',    'news', '上调评级|下调评级|维持.*评级',      1.3, 80, 'v1'
    UNION ALL SELECT 'news.macro.monetary',     'news', '降准|降息|MLF|LPR|公开市场操作',    1.3, 80, 'v1'
    UNION ALL SELECT 'news.macro.data',         'news', 'CPI|PPI|PMI|社融|GDP|进出口',      1.2, 70, 'v1'
    UNION ALL SELECT 'news.policy.regulator',   'news', '证监会|交易所|约谈|立案',           1.2, 75, 'v1'
    UNION ALL SELECT 'news.market.northbound',  'news', '北向资金|沪股通|深股通',            1.1, 60, 'v1'
    UNION ALL SELECT 'news.overseas.fed',       'news', '美联储|加息|缩表|鲍威尔',           1.1, 60, 'v1'
    UNION ALL SELECT 'news.research.target',    'news', '目标价',                            1.0, 50, 'v1'
    UNION ALL SELECT 'news.industry.price',     'news', '涨价|降价|缺货|库存',               1.0, 48, 'v1'
    UNION ALL SELECT 'news.company.order',      'news', '中标|订单|供货',                    1.0, 46, 'v1'
    UNION ALL SELECT 'news.overseas.commodity', 'news', '原油|黄金|铜价',                    0.9, 42, 'v1'
) WHERE NOT EXISTS (SELECT 1 FROM news_classify_rules LIMIT 1);

CREATE INDEX IF NOT EXISTS idx_news_article_tags_tag
    ON news_article_tags(tag, article_id);
CREATE INDEX IF NOT EXISTS idx_classify_rules_scope
    ON news_classify_rules(applies_to, enabled, priority DESC);
CREATE INDEX IF NOT EXISTS idx_news_articles_category
    ON news_articles(dataset, category, published_at DESC, id DESC);
CREATE INDEX IF NOT EXISTS idx_news_articles_importance
    ON news_articles(importance DESC, published_at DESC, id DESC);

CREATE VIEW IF NOT EXISTS v_news_uncategorized AS
SELECT dataset, substr(title, 1, 40) AS title_head, count(*) AS n
FROM news_articles
WHERE category IN ('ann.other', 'news.other') OR category IS NULL
GROUP BY dataset, title_head
ORDER BY n DESC;
"#;

/// v10: `kline_bars` becomes bitemporal (SCD2).
///
/// Only this table gets versioning. It is the backtest mainstay, it is small
/// (≈5 200 rows/day), and daily bars are the data most often revised — by
/// adjustment factors and by issuer corrections. `minute_bars` (627 k/day) and
/// `trade_ticks` (7.4 M/day) carry `run_id` only: a second timestamp there costs
/// tens of megabytes a day for a revision path nobody uses.
///
/// The trick that keeps this cheap is the **name**: the legacy table is renamed
/// away and a view takes over the name `kline_bars`, selecting only the current
/// version. Every existing `SELECT` — `list_klines`, the data browser, the SQL
/// explorer — keeps working untouched. Only writes had to learn the new shape.
///
/// `known_from` for pre-migration rows is the migration timestamp, not the
/// trade date. That is the honest value: all we know is that the row was the
/// current one at the moment of the upgrade, and inventing a history we never
/// recorded would defeat the whole point of the column.
pub const MIGRATION_10: &str = r#"
ALTER TABLE kline_bars RENAME TO kline_bars_legacy;

DROP INDEX IF EXISTS idx_klines_code_date;

CREATE TABLE kline_bars_v2 (
    code        TEXT NOT NULL,
    source      TEXT NOT NULL,
    period      TEXT NOT NULL,
    adjust      TEXT NOT NULL,
    trade_date  TEXT NOT NULL,
    known_from  TEXT NOT NULL,
    known_to    TEXT,
    open        REAL,
    high        REAL,
    low         REAL,
    close       REAL,
    volume      REAL,
    amount      REAL,
    run_id      INTEGER,
    PRIMARY KEY (code, source, period, adjust, trade_date, known_from)
) WITHOUT ROWID;

INSERT INTO kline_bars_v2(
    code, source, period, adjust, trade_date, known_from, known_to,
    open, high, low, close, volume, amount, run_id)
SELECT code, source, period, adjust, trade_date,
       strftime('%Y-%m-%dT%H:%M:%fZ','now'), NULL,
       open, high, low, close, volume, amount, run_id
FROM kline_bars_legacy;

-- The PK does not help `code + trade_date` lookups: `source`, `period` and
-- `adjust` sit between them. This index replaces the one dropped above.
CREATE INDEX idx_kline_v2_code_date ON kline_bars_v2(code, trade_date);

CREATE VIEW kline_bars AS
SELECT code, source, period, adjust, trade_date, open, high, low, close, volume, amount, run_id
FROM kline_bars_v2 WHERE known_to IS NULL;
"#;

/// v11 step 1: the two columns payload compression needs.
///
/// Scheme: `payload_json` keeps its name and its TEXT affinity, but compressed
/// rows store a zlib blob in it. SQLite's type affinity is a preference, not a
/// constraint, so a TEXT column happily holds a BLOB — the alternative was
/// rebuilding a table that can hold millions of rows, on a file the operator
/// may only have one copy of.
///
/// `payload_enc` is the discriminator (0 = plain text, 1 = zlib) and is what
/// makes the migration resumable and reversible: rows already converted stay
/// converted, rows not yet touched keep working, and rolling back is a rewrite
/// of the flagged rows rather than a restore from backup.
///
/// `payload_raw_bytes` keeps the *uncompressed* size. Without it `length()` on
/// a compressed row reports a number five to thirty times smaller than what the
/// payload actually is, and every size shown in the UI would silently become a
/// lie after the first compression pass.
pub const MIGRATION_11_ADD_COLUMNS: [(&str, &str); 2] = [
    (
        "payload_enc",
        "ALTER TABLE collected_payloads ADD COLUMN payload_enc INTEGER NOT NULL DEFAULT 0",
    ),
    (
        "payload_raw_bytes",
        "ALTER TABLE collected_payloads ADD COLUMN payload_raw_bytes INTEGER",
    ),
];

pub const MIGRATION_11: &str = r#"
INSERT OR IGNORE INTO settings(key, value, updated_at) VALUES
    ('data.payload.compression', 'zlib', strftime('%Y-%m-%dT%H:%M:%fZ','now')),
    ('data.payload.min_bytes', '512', strftime('%Y-%m-%dT%H:%M:%fZ','now'));
"#;

/// Seeds the post-collection classifier switches.
///
/// The code defaults to "on" when a key is absent, so these rows are not what
/// makes the behaviour work — they make it *discoverable*. Without them the
/// only way to learn the hook exists is to read the source, which is exactly
/// the kind of hidden behaviour an operator cannot reason about at 3am.
pub const MIGRATION_12: &str = r#"
INSERT OR IGNORE INTO settings(key, value, updated_at) VALUES
    ('news.classify.after_collect', '1',    strftime('%Y-%m-%dT%H:%M:%fZ','now')),
    ('news.classify.batch',         '2000', strftime('%Y-%m-%dT%H:%M:%fZ','now'));
"#;

/// v13: allow `paused` on `dataset_state`.
///
/// A cooperative pause is not a failed attempt, and calling it `failed` would
/// bump `consecutive_failures` and turn the freshness panel red for an operator
/// decision. The trigger from v7 only knew idle/running/success/failed.
pub const MIGRATION_13: &str = r#"
DROP TRIGGER IF EXISTS trg_dataset_state_status_insert;
DROP TRIGGER IF EXISTS trg_dataset_state_status_update;

CREATE TRIGGER IF NOT EXISTS trg_dataset_state_status_insert
BEFORE INSERT ON dataset_state
WHEN NEW.status NOT IN ('idle', 'running', 'success', 'failed', 'paused')
BEGIN
    SELECT RAISE(ABORT, 'dataset_state.status must be idle/running/success/failed/paused');
END;

CREATE TRIGGER IF NOT EXISTS trg_dataset_state_status_update
BEFORE UPDATE OF status ON dataset_state
WHEN NEW.status NOT IN ('idle', 'running', 'success', 'failed', 'paused')
BEGIN
    SELECT RAISE(ABORT, 'dataset_state.status must be idle/running/success/failed/paused');
END;
"#;

/// v14: drop the unused `news_body_days` setting seeded by v2.
///
/// News articles and bodies share `news_days`; the separate key was never
/// read, so leaving it in `settings` made operators think bodies had their
/// own window. Migrations are append-only, so delete it here instead of
/// rewriting MIGRATION_2's seed.
pub const MIGRATION_14: &str = r#"
DELETE FROM settings WHERE key = 'data.retention.news_body_days';
"#;

/// v15: read-only daily market facts consumed by the deterministic rule engine.
///
/// Facts only: derived states (direction/position/quadrant/band/veto) are not
/// stored here. Every row carries its own availability timestamp so replay can
/// enforce `available_at <= decision_time` without joining collection runs.
pub const MIGRATION_15: &str = r#"
CREATE TABLE IF NOT EXISTS market_daily_fact (
    trade_date           TEXT PRIMARY KEY,
    up_count             INTEGER,
    down_count           INTEGER,
    limit_up_count       INTEGER,
    limit_down_count     INTEGER,
    broken_count         INTEGER,
    broken_rate          REAL CHECK (broken_rate IS NULL OR (broken_rate >= 0 AND broken_rate <= 100)),
    promotion_1to2       REAL CHECK (promotion_1to2 IS NULL OR (promotion_1to2 >= 0 AND promotion_1to2 <= 1)),
    promotion_2to3       REAL CHECK (promotion_2to3 IS NULL OR (promotion_2to3 >= 0 AND promotion_2to3 <= 1)),
    prev_limit_premium   REAL,
    prev_lianban_premium REAL,
    max_ladder_height    INTEGER,
    big_loss_count       INTEGER,
    heat_synthetic       REAL CHECK (heat_synthetic IS NULL OR (heat_synthetic >= 0 AND heat_synthetic <= 100)),
    turnover_wan_yi      REAL,
    index_pct            REAL,
    data_version         TEXT NOT NULL,
    source_run_ids       TEXT,
    available_at         TEXT NOT NULL,
    captured_at          TEXT NOT NULL
);
"#;

/// v16: append-only research/explanation layer (P1 Phase A).
///
/// Reports, claims and tool traces are insert-only; they never hold rule
/// state, facts or execution orders. `research_runs.idempotency_key` makes a
/// retried create return the existing run instead of a duplicate report.
pub const MIGRATION_16: &str = r#"
CREATE TABLE IF NOT EXISTS research_runs (
    id                INTEGER PRIMARY KEY AUTOINCREMENT,
    trade_date        TEXT NOT NULL,
    decision_digest   TEXT NOT NULL,
    facts_digest      TEXT NOT NULL,
    rule_version      TEXT NOT NULL,
    param_version     TEXT NOT NULL,
    provider          TEXT NOT NULL,
    status            TEXT NOT NULL CHECK (status IN ('running', 'succeeded', 'failed', 'cancelled')),
    idempotency_key   TEXT UNIQUE,
    error             TEXT,
    created_at        TEXT NOT NULL,
    finished_at       TEXT
);
CREATE INDEX IF NOT EXISTS idx_research_runs_date ON research_runs(trade_date, id DESC);

CREATE TABLE IF NOT EXISTS research_steps (
    id          INTEGER PRIMARY KEY AUTOINCREMENT,
    run_id      INTEGER NOT NULL REFERENCES research_runs(id) ON DELETE CASCADE,
    seq         INTEGER NOT NULL,
    kind        TEXT NOT NULL,
    status      TEXT NOT NULL,
    summary     TEXT NOT NULL,
    created_at  TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_research_steps_run ON research_steps(run_id, seq);

CREATE TABLE IF NOT EXISTS research_reports (
    id               INTEGER PRIMARY KEY AUTOINCREMENT,
    run_id           INTEGER NOT NULL REFERENCES research_runs(id) ON DELETE CASCADE,
    trade_date       TEXT NOT NULL,
    decision_digest  TEXT NOT NULL,
    title            TEXT NOT NULL,
    summary          TEXT NOT NULL,
    body             TEXT NOT NULL,
    disclaimer       TEXT NOT NULL,
    created_at       TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_research_reports_run ON research_reports(run_id);

CREATE TABLE IF NOT EXISTS research_claims (
    id              INTEGER PRIMARY KEY AUTOINCREMENT,
    run_id          INTEGER NOT NULL REFERENCES research_runs(id) ON DELETE CASCADE,
    report_id       INTEGER NOT NULL REFERENCES research_reports(id) ON DELETE CASCADE,
    seq             INTEGER NOT NULL,
    claim_type      TEXT NOT NULL CHECK (claim_type IN ('observation', 'rule_explanation', 'counter_review', 'checklist')),
    text            TEXT NOT NULL,
    citations_json  TEXT NOT NULL,
    verdict         TEXT NOT NULL CHECK (verdict IN ('supported', 'unsupported', 'unchecked')),
    created_at      TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_research_claims_run ON research_claims(run_id, seq);

CREATE TABLE IF NOT EXISTS research_tool_calls (
    id             INTEGER PRIMARY KEY AUTOINCREMENT,
    run_id         INTEGER NOT NULL REFERENCES research_runs(id) ON DELETE CASCADE,
    seq            INTEGER NOT NULL,
    tool           TEXT NOT NULL,
    args_json      TEXT NOT NULL,
    result_digest  TEXT,
    status         TEXT NOT NULL,
    error          TEXT,
    created_at     TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_research_tool_calls_run ON research_tool_calls(run_id, seq);
"#;

/// v17: append-only D40 paper-replay registrations and results (P2 Phase A).
pub const MIGRATION_17: &str = r#"
CREATE TABLE IF NOT EXISTS decision_replays (
    id               INTEGER PRIMARY KEY AUTOINCREMENT,
    from_date        TEXT NOT NULL,
    to_date          TEXT NOT NULL,
    pre_registration TEXT NOT NULL,
    rule_version     TEXT NOT NULL,
    param_version    TEXT NOT NULL,
    result_json      TEXT NOT NULL,
    created_at       TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_decision_replays_range
    ON decision_replays(from_date, to_date, id DESC);
"#;

/// v18: append-only local deterministic pre-open/post-close briefs (P2 Phase B).
pub const MIGRATION_18: &str = r#"
CREATE TABLE IF NOT EXISTS decision_briefs (
    id                  INTEGER PRIMARY KEY AUTOINCREMENT,
    kind                TEXT NOT NULL CHECK (kind IN ('post_close', 'pre_open')),
    brief_date          TEXT NOT NULL,
    decision_trade_date TEXT NOT NULL,
    rule_version        TEXT NOT NULL,
    param_version       TEXT NOT NULL,
    title               TEXT NOT NULL,
    body                TEXT NOT NULL,
    disclaimer          TEXT NOT NULL,
    source              TEXT NOT NULL,
    created_at          TEXT NOT NULL,
    UNIQUE(kind, brief_date, decision_trade_date, rule_version, param_version)
);
CREATE INDEX IF NOT EXISTS idx_decision_briefs_date
    ON decision_briefs(brief_date DESC, id DESC);
"#;

/// v19: local manual paper portfolio positions (P3 Phase C).
pub const MIGRATION_19: &str = r#"
CREATE TABLE IF NOT EXISTS decision_paper_positions (
    id         INTEGER PRIMARY KEY AUTOINCREMENT,
    trade_date TEXT NOT NULL,
    code       TEXT NOT NULL,
    name       TEXT NOT NULL DEFAULT '',
    theme      TEXT NOT NULL DEFAULT '',
    weight_pct REAL NOT NULL CHECK (weight_pct > 0 AND weight_pct <= 100),
    note       TEXT NOT NULL DEFAULT '',
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    UNIQUE(trade_date, code)
);
CREATE INDEX IF NOT EXISTS idx_decision_paper_positions_date
    ON decision_paper_positions(trade_date, weight_pct DESC, code ASC);
"#;

/// v20: FTS5 trigram index over stored news titles, summaries and bodies.
///
/// Trigram tokenization supports substring matching for CJK and ASCII queries
/// of three or more characters; callers fall back to `LIKE` for shorter terms.
/// Triggers keep the index in sync for the existing store write paths, and the
/// initial backfill indexes rows collected before this migration.
pub const MIGRATION_20: &str = r#"
CREATE VIRTUAL TABLE IF NOT EXISTS news_fts USING fts5(
    title,
    summary,
    content,
    tokenize = 'trigram'
);

DELETE FROM news_fts;
INSERT INTO news_fts(rowid, title, summary, content)
SELECT a.id,
       a.title,
       COALESCE(a.summary, ''),
       COALESCE(
           (SELECT b.content FROM news_bodies b
            WHERE b.article_id = a.id
            ORDER BY b.fetched_at DESC, b.detail_type ASC
            LIMIT 1),
           ''
       )
FROM news_articles a;

CREATE TRIGGER IF NOT EXISTS news_articles_fts_ai
AFTER INSERT ON news_articles BEGIN
    INSERT INTO news_fts(rowid, title, summary, content)
    VALUES (NEW.id, NEW.title, COALESCE(NEW.summary, ''), '');
END;

CREATE TRIGGER IF NOT EXISTS news_articles_fts_au
AFTER UPDATE OF title, summary ON news_articles BEGIN
    UPDATE news_fts
       SET title = NEW.title, summary = COALESCE(NEW.summary, '')
     WHERE rowid = NEW.id;
END;

CREATE TRIGGER IF NOT EXISTS news_articles_fts_ad
AFTER DELETE ON news_articles BEGIN
    DELETE FROM news_fts WHERE rowid = OLD.id;
END;

CREATE TRIGGER IF NOT EXISTS news_bodies_fts_ai
AFTER INSERT ON news_bodies BEGIN
    UPDATE news_fts SET content = NEW.content WHERE rowid = NEW.article_id;
END;

CREATE TRIGGER IF NOT EXISTS news_bodies_fts_au
AFTER UPDATE OF content ON news_bodies BEGIN
    UPDATE news_fts SET content = NEW.content WHERE rowid = NEW.article_id;
END;

CREATE TRIGGER IF NOT EXISTS news_bodies_fts_ad
AFTER DELETE ON news_bodies BEGIN
    UPDATE news_fts
       SET content = COALESCE(
           (SELECT content FROM news_bodies
            WHERE article_id = OLD.article_id
            ORDER BY fetched_at DESC, detail_type ASC
            LIMIT 1),
           ''
       )
     WHERE rowid = OLD.article_id;
END;
"#;

/// v21: T2–T4 layer facts (theme / stock limit / new-high leader), frozen as
/// the formal v1 column set with optional stock `theme_code` added in v22.
///
/// Only explicit facts are stored; derived states and cluster roles never live
/// in these tables. All numeric facts are nullable: missing inputs stay NULL
/// and are never guessed. Changing the v1 columns requires a schema/version
/// migration.
pub const MIGRATION_21: &str = r#"
CREATE TABLE IF NOT EXISTS theme_daily_fact (
    trade_date           TEXT NOT NULL,
    theme_code           TEXT NOT NULL,
    theme_name           TEXT NOT NULL,
    member_count         INTEGER CHECK (member_count IS NULL OR member_count >= 0),
    limit_up_count       INTEGER CHECK (limit_up_count IS NULL OR limit_up_count >= 0),
    lianban_count        INTEGER CHECK (lianban_count IS NULL OR lianban_count >= 0),
    highest_ladder_level INTEGER CHECK (highest_ladder_level IS NULL OR highest_ladder_level >= 0),
    total_seal_amount    REAL CHECK (total_seal_amount IS NULL OR total_seal_amount >= 0),
    turnover_wan_yi      REAL CHECK (turnover_wan_yi IS NULL OR turnover_wan_yi >= 0),
    limit_up_reason      TEXT,
    data_version         TEXT NOT NULL,
    source_run_ids       TEXT,
    available_at         TEXT NOT NULL,
    captured_at          TEXT NOT NULL,
    PRIMARY KEY (trade_date, theme_code)
);
CREATE INDEX IF NOT EXISTS idx_theme_daily_fact_date
    ON theme_daily_fact(trade_date);

CREATE TABLE IF NOT EXISTS stock_limit_daily (
    trade_date          TEXT NOT NULL,
    code                TEXT NOT NULL,
    limit_status        TEXT NOT NULL CHECK (limit_status IN ('sealed', 'touched', 'none', 'unknown')),
    limit_streak        INTEGER CHECK (limit_streak IS NULL OR limit_streak >= 0),
    ladder_level        INTEGER CHECK (ladder_level IS NULL OR ladder_level >= 0),
    limit_up_count      INTEGER CHECK (limit_up_count IS NULL OR limit_up_count >= 0),
    seal_amount         REAL CHECK (seal_amount IS NULL OR seal_amount >= 0),
    seal_to_float       REAL CHECK (seal_to_float IS NULL OR seal_to_float >= 0),
    year_limit_up_days  INTEGER CHECK (year_limit_up_days IS NULL OR year_limit_up_days >= 0),
    alignment           TEXT CHECK (alignment IS NULL OR alignment IN ('same_day', 'previous_trading_day', 'stats_row_missing', 'stats_date_unaligned')),
    data_version        TEXT NOT NULL,
    source_run_ids      TEXT,
    available_at        TEXT NOT NULL,
    captured_at         TEXT NOT NULL,
    PRIMARY KEY (trade_date, code)
);
CREATE INDEX IF NOT EXISTS idx_stock_limit_daily_date
    ON stock_limit_daily(trade_date);

CREATE TABLE IF NOT EXISTS new_high_leader_daily (
    trade_date            TEXT NOT NULL,
    board_code            TEXT NOT NULL,
    board_name            TEXT NOT NULL,
    new_high_member_count INTEGER CHECK (new_high_member_count IS NULL OR new_high_member_count >= 0),
    turnover_wan_yi       REAL CHECK (turnover_wan_yi IS NULL OR turnover_wan_yi >= 0),
    leader_code           TEXT,
    leader_name           TEXT,
    data_version          TEXT NOT NULL,
    source_run_ids        TEXT,
    available_at          TEXT NOT NULL,
    captured_at           TEXT NOT NULL,
    PRIMARY KEY (trade_date, board_code)
);
CREATE INDEX IF NOT EXISTS idx_new_high_leader_daily_date
    ON new_high_leader_daily(trade_date);
"#;

/// v22: optional theme linkage for T3 stock-limit facts so theme-level ladder
/// rules can be evaluated from stored facts without guessing membership.
pub const MIGRATION_22: &str = r#"
ALTER TABLE stock_limit_daily ADD COLUMN theme_code TEXT;
"#;

/// v23: on-demand local cache for Cailianshe telegraph images. Only fetched
/// image bytes and their metadata live here; the source URL stays on the row
/// so eviction and diagnostics never need to re-parse the payload.
pub const MIGRATION_23: &str = r#"
CREATE TABLE IF NOT EXISTS news_media_cache (
    url_hash     TEXT PRIMARY KEY,
    url          TEXT NOT NULL,
    content_type TEXT NOT NULL,
    byte_size    INTEGER NOT NULL CHECK (byte_size > 0),
    data         BLOB NOT NULL,
    fetched_at   TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_news_media_cache_fetched_at
    ON news_media_cache(fetched_at);
"#;

/// v24: metadata-only log of optional external model calls. Prompts, API keys
/// and response text are never stored; only task, model, prompt version,
/// outcome, token counts, latency and error code are kept for daily budgets.
pub const MIGRATION_24: &str = r#"
CREATE TABLE IF NOT EXISTS llm_call_log (
    id                INTEGER PRIMARY KEY AUTOINCREMENT,
    task              TEXT NOT NULL,
    provider          TEXT NOT NULL,
    model             TEXT NOT NULL,
    prompt_version    TEXT NOT NULL,
    status            TEXT NOT NULL CHECK (status IN ('ok', 'error')),
    error_code        TEXT,
    prompt_tokens     INTEGER NOT NULL DEFAULT 0 CHECK (prompt_tokens >= 0),
    completion_tokens INTEGER NOT NULL DEFAULT 0 CHECK (completion_tokens >= 0),
    total_tokens      INTEGER NOT NULL DEFAULT 0 CHECK (total_tokens >= 0),
    duration_ms       INTEGER NOT NULL DEFAULT 0 CHECK (duration_ms >= 0),
    created_at        TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_llm_call_log_created
    ON llm_call_log(created_at DESC, id DESC);
"#;

/// v25: allow local and external briefs to coexist by adding provider and
/// validated citations to `decision_briefs` and widening the dedupe key.
pub const MIGRATION_25: &str = r#"
CREATE TABLE decision_briefs_new (
    id                  INTEGER PRIMARY KEY AUTOINCREMENT,
    kind                TEXT NOT NULL CHECK (kind IN ('post_close', 'pre_open')),
    brief_date          TEXT NOT NULL,
    decision_trade_date TEXT NOT NULL,
    rule_version        TEXT NOT NULL,
    param_version       TEXT NOT NULL,
    title               TEXT NOT NULL,
    body                TEXT NOT NULL,
    disclaimer          TEXT NOT NULL,
    source              TEXT NOT NULL,
    provider            TEXT NOT NULL DEFAULT 'local_deterministic',
    citations_json      TEXT NOT NULL DEFAULT '[]',
    created_at          TEXT NOT NULL,
    UNIQUE(kind, brief_date, decision_trade_date, rule_version, param_version, provider)
);
INSERT INTO decision_briefs_new
    (id, kind, brief_date, decision_trade_date, rule_version, param_version,
     title, body, disclaimer, source, provider, citations_json, created_at)
SELECT id, kind, brief_date, decision_trade_date, rule_version, param_version,
       title, body, disclaimer, source, 'local_deterministic', '[]', created_at
FROM decision_briefs;
DROP TABLE decision_briefs;
ALTER TABLE decision_briefs_new RENAME TO decision_briefs;
CREATE INDEX IF NOT EXISTS idx_decision_briefs_date
    ON decision_briefs(brief_date DESC, id DESC);
"#;

/// v26: persist normalized stock tags returned with public telegraph items.
/// Empty or older rows read as an empty list; the JSON payload is capped by
/// the collector and contains only code/name/change_percent.
pub const MIGRATION_26: &str = r#"
ALTER TABLE news_articles ADD COLUMN stocks_json TEXT;
"#;

/// v27: normalized stock-level projections rebuilt from stored raw F10
/// documents and corporate finance snapshots. Raw payloads remain the source
/// of truth; these tables only add queryable, provenance-carrying projections.
pub const MIGRATION_27: &str = r#"
CREATE TABLE IF NOT EXISTS stock_profiles (
    code          TEXT PRIMARY KEY,
    name          TEXT,
    market        TEXT,
    industry_code INTEGER,
    industry_name TEXT,
    province_code INTEGER,
    ipo_date      TEXT,
    total_shares  REAL,
    float_shares  REAL,
    shareholders  INTEGER,
    stock_type    TEXT,
    themes_json   TEXT,
    source        TEXT NOT NULL,
    fetched_at    TEXT NOT NULL,
    run_id        INTEGER
);

CREATE TABLE IF NOT EXISTS stock_financial_periods (
    code         TEXT NOT NULL,
    report_date  TEXT NOT NULL,
    period_type  TEXT NOT NULL,
    announced_at TEXT,
    available_at TEXT,
    source       TEXT NOT NULL,
    fetched_at   TEXT NOT NULL,
    run_id       INTEGER,
    PRIMARY KEY (code, report_date, period_type, source)
);
CREATE INDEX IF NOT EXISTS idx_stock_financial_periods_code
    ON stock_financial_periods(code, report_date DESC);

CREATE TABLE IF NOT EXISTS stock_financial_metrics (
    code               TEXT NOT NULL,
    report_date        TEXT NOT NULL,
    period_type        TEXT NOT NULL,
    metric_key         TEXT NOT NULL,
    value_num          REAL,
    value_text         TEXT,
    unit               TEXT,
    source             TEXT NOT NULL,
    source_field       TEXT,
    normalizer_version TEXT NOT NULL,
    fetched_at         TEXT NOT NULL,
    run_id             INTEGER,
    PRIMARY KEY (code, report_date, period_type, metric_key, source)
);
CREATE INDEX IF NOT EXISTS idx_stock_financial_metrics_code
    ON stock_financial_metrics(code, report_date DESC, metric_key);

CREATE TABLE IF NOT EXISTS stock_valuation_snapshots (
    code             TEXT NOT NULL,
    as_of_date       TEXT NOT NULL,
    pe_ttm           REAL,
    pe_percentile    REAL,
    pb_mrq           REAL,
    pb_percentile    REAL,
    pcf_ttm          REAL,
    ps_ttm           REAL,
    peg              REAL,
    float_market_cap REAL,
    total_market_cap REAL,
    source           TEXT NOT NULL,
    fetched_at       TEXT NOT NULL,
    run_id           INTEGER,
    PRIMARY KEY (code, as_of_date, source)
);
CREATE INDEX IF NOT EXISTS idx_stock_valuation_code
    ON stock_valuation_snapshots(code, as_of_date DESC);
"#;

/// v28: normalized F10 financial statement cells (balance sheet, income
/// statement, cash flow) keyed by report period and validated field labels.
/// Labels identify source semantics; units remain unknown and are not invented.
pub const MIGRATION_28: &str = r#"
CREATE TABLE IF NOT EXISTS stock_financial_statements (
    code                TEXT NOT NULL,
    report_date         TEXT NOT NULL,
    report_type         TEXT NOT NULL,
    industry_template   INTEGER NOT NULL,
    field_key           TEXT NOT NULL,
    field_label         TEXT,
    field_note          TEXT,
    value_num           REAL,
    value_text          TEXT,
    unit                TEXT,
    source              TEXT NOT NULL,
    normalizer_version  TEXT NOT NULL,
    fetched_at          TEXT NOT NULL,
    run_id              INTEGER,
    PRIMARY KEY (code, report_date, report_type, industry_template, field_key, source)
);
CREATE INDEX IF NOT EXISTS idx_stock_financial_statements_code
    ON stock_financial_statements(code, report_type, report_date DESC);
"#;

/// v29: normalized share-capital snapshots, shareholder-count history and
/// dividend plans projected from documented F10 response fields.
pub const MIGRATION_29: &str = r#"
CREATE TABLE IF NOT EXISTS stock_share_capital (
    code                      TEXT NOT NULL,
    as_of_date                TEXT NOT NULL,
    total_shares              REAL,
    circulating_shares        REAL,
    restricted_shares         REAL,
    a_shares                  REAL,
    unrestricted_circulating  REAL,
    circulating_total         REAL,
    source                    TEXT NOT NULL,
    fetched_at                TEXT NOT NULL,
    run_id                    INTEGER,
    PRIMARY KEY (code, as_of_date, source)
);
CREATE INDEX IF NOT EXISTS idx_stock_share_capital_code
    ON stock_share_capital(code, as_of_date DESC);

CREATE TABLE IF NOT EXISTS stock_shareholder_counts (
    code                      TEXT NOT NULL,
    report_date               TEXT NOT NULL,
    shareholder_count         REAL,
    avg_shares                REAL,
    shareholders_change_pct   REAL,
    avg_shares_change_pct     REAL,
    avg_market_value_wan      REAL,
    shareholders_change       REAL,
    source                    TEXT NOT NULL,
    fetched_at                TEXT NOT NULL,
    run_id                    INTEGER,
    PRIMARY KEY (code, report_date, source)
);
CREATE INDEX IF NOT EXISTS idx_stock_shareholder_counts_code
    ON stock_shareholder_counts(code, report_date DESC);

CREATE TABLE IF NOT EXISTS stock_dividends (
    code                  TEXT NOT NULL,
    report_date           TEXT NOT NULL,
    board_date            TEXT NOT NULL DEFAULT '',
    plan_text             TEXT,
    eps                   REAL,
    roe_weighted          REAL,
    record_date           TEXT,
    ex_dividend_date      TEXT,
    progress              TEXT,
    progress_code         TEXT,
    payout_ratio          REAL,
    distribution_target   TEXT,
    source                TEXT NOT NULL,
    fetched_at            TEXT NOT NULL,
    run_id                INTEGER,
    PRIMARY KEY (code, report_date, board_date, source)
);
CREATE INDEX IF NOT EXISTS idx_stock_dividends_code
    ON stock_dividends(code, report_date DESC, board_date DESC);
"#;

/// v30: normalized main-business composition rows from F10 business analysis.
pub const MIGRATION_30: &str = r#"
CREATE TABLE IF NOT EXISTS stock_business_compositions (
    code                TEXT NOT NULL,
    report_date         TEXT NOT NULL,
    category            TEXT NOT NULL DEFAULT '',
    sequence            TEXT NOT NULL DEFAULT '',
    item_name           TEXT NOT NULL,
    revenue             REAL,
    revenue_share_pct   REAL,
    cost                REAL,
    cost_share_pct      REAL,
    gross_profit        REAL,
    profit_share_pct    REAL,
    gross_margin_pct    REAL,
    source              TEXT NOT NULL,
    fetched_at          TEXT NOT NULL,
    run_id              INTEGER,
    PRIMARY KEY (code, report_date, category, sequence, item_name, source)
);
CREATE INDEX IF NOT EXISTS idx_stock_business_compositions_code
    ON stock_business_compositions(code, report_date DESC, category, sequence);
"#;

/// v31: normalized capital-structure history rows (share changes, buybacks,
/// restricted-listing summaries and unlock details) from documented F10 fields.
pub const MIGRATION_31: &str = r#"
CREATE TABLE IF NOT EXISTS stock_capital_changes (
    code                  TEXT NOT NULL,
    change_date           TEXT NOT NULL,
    total_shares_after    REAL,
    total_shares_before   REAL,
    change_shares         REAL,
    change_pct            REAL,
    reason_code           TEXT NOT NULL DEFAULT '',
    source                TEXT NOT NULL,
    fetched_at            TEXT NOT NULL,
    run_id                INTEGER,
    PRIMARY KEY (code, change_date, reason_code, source)
);
CREATE INDEX IF NOT EXISTS idx_stock_capital_changes_code
    ON stock_capital_changes(code, change_date DESC, reason_code);

CREATE TABLE IF NOT EXISTS stock_buybacks (
    code                        TEXT NOT NULL,
    latest_announcement_date    TEXT NOT NULL,
    first_announcement_date     TEXT NOT NULL DEFAULT '',
    progress                    TEXT,
    repurchased_shares          REAL,
    repurchased_share_pct       REAL,
    avg_price                   REAL,
    planned_amount_cap          REAL,
    start_date                  TEXT,
    end_date                    TEXT,
    purpose                     TEXT,
    latest_close_price          REAL,
    source                      TEXT NOT NULL,
    fetched_at                  TEXT NOT NULL,
    run_id                      INTEGER,
    PRIMARY KEY (code, latest_announcement_date, first_announcement_date, source)
);
CREATE INDEX IF NOT EXISTS idx_stock_buybacks_code
    ON stock_buybacks(code, latest_announcement_date DESC, first_announcement_date DESC);

CREATE TABLE IF NOT EXISTS stock_restricted_listings (
    code                    TEXT NOT NULL,
    unlock_date             TEXT NOT NULL,
    announcement_date       TEXT,
    start_date              TEXT,
    unlock_shares           REAL,
    unlock_shares_wan       REAL,
    unlock_market_value_wan REAL,
    query_date              TEXT,
    status                  TEXT,
    share_source            TEXT NOT NULL DEFAULT '',
    price                   REAL,
    source                  TEXT NOT NULL,
    fetched_at              TEXT NOT NULL,
    run_id                  INTEGER,
    PRIMARY KEY (code, unlock_date, share_source, source)
);
CREATE INDEX IF NOT EXISTS idx_stock_restricted_listings_code
    ON stock_restricted_listings(code, unlock_date DESC, share_source);

CREATE TABLE IF NOT EXISTS stock_restricted_details (
    code                TEXT NOT NULL,
    unlock_date         TEXT NOT NULL,
    shareholder_name    TEXT NOT NULL,
    unlock_quantity     REAL,
    announcement_date   TEXT,
    reason              TEXT,
    query_date          TEXT,
    source              TEXT NOT NULL,
    fetched_at          TEXT NOT NULL,
    run_id              INTEGER,
    PRIMARY KEY (code, unlock_date, shareholder_name, source)
);
CREATE INDEX IF NOT EXISTS idx_stock_restricted_details_code
    ON stock_restricted_details(code, unlock_date DESC, shareholder_name);
"#;

/// v32: normalized shareholder-research rows (controller, top shareholders,
/// major-shareholder changes and change plans) from documented F10 fields.
pub const MIGRATION_32: &str = r#"
CREATE TABLE IF NOT EXISTS stock_controllers (
    code                      TEXT NOT NULL,
    report_date               TEXT NOT NULL,
    controlling_shareholder   TEXT,
    actual_controller         TEXT,
    ultimate_controller       TEXT,
    controlling_share_pct     REAL,
    controlling_total_pct     REAL,
    controlling_shares        REAL,
    control_chain             TEXT,
    control_chain_detail      TEXT,
    controller_summary        TEXT,
    company_full_name         TEXT,
    source                    TEXT NOT NULL,
    fetched_at                TEXT NOT NULL,
    run_id                    INTEGER,
    PRIMARY KEY (code, report_date, source)
);
CREATE INDEX IF NOT EXISTS idx_stock_controllers_code
    ON stock_controllers(code, report_date DESC);

CREATE TABLE IF NOT EXISTS stock_top_shareholders (
    code                TEXT NOT NULL,
    report_date         TEXT NOT NULL,
    shareholder_name    TEXT NOT NULL,
    rank                TEXT NOT NULL DEFAULT '',
    shares              REAL,
    holding_pct         REAL,
    share_nature        TEXT,
    shareholder_type    TEXT,
    source              TEXT NOT NULL,
    fetched_at          TEXT NOT NULL,
    run_id              INTEGER,
    PRIMARY KEY (code, report_date, shareholder_name, rank, source)
);
CREATE INDEX IF NOT EXISTS idx_stock_top_shareholders_code
    ON stock_top_shareholders(code, report_date DESC, rank, shareholder_name);

CREATE TABLE IF NOT EXISTS stock_shareholder_changes (
    code                TEXT NOT NULL,
    start_date          TEXT NOT NULL,
    end_date            TEXT NOT NULL DEFAULT '',
    shareholder_name    TEXT NOT NULL,
    avg_price           REAL,
    change_shares       REAL,
    shares_after        REAL,
    change_method       TEXT NOT NULL DEFAULT '',
    identity            TEXT,
    source              TEXT NOT NULL,
    fetched_at          TEXT NOT NULL,
    run_id              INTEGER,
    PRIMARY KEY (code, start_date, end_date, shareholder_name, change_method, source)
);
CREATE INDEX IF NOT EXISTS idx_stock_shareholder_changes_code
    ON stock_shareholder_changes(code, start_date DESC, end_date DESC, shareholder_name);

CREATE TABLE IF NOT EXISTS stock_shareholder_change_plans (
    code                        TEXT NOT NULL,
    latest_announcement_date    TEXT NOT NULL,
    shareholder_name            TEXT NOT NULL,
    detail_record_id            TEXT NOT NULL DEFAULT '',
    direction                   TEXT,
    shareholder_identity        TEXT,
    planned_max_shares          REAL,
    planned_max_pct             REAL,
    planned_max_amount          REAL,
    start_date                  TEXT,
    end_date                    TEXT,
    progress                    TEXT,
    source                      TEXT NOT NULL,
    fetched_at                  TEXT NOT NULL,
    run_id                      INTEGER,
    PRIMARY KEY (code, latest_announcement_date, shareholder_name, detail_record_id, source)
);
CREATE INDEX IF NOT EXISTS idx_stock_shareholder_change_plans_code
    ON stock_shareholder_change_plans(code, latest_announcement_date DESC, shareholder_name);
"#;

/// v33: normalized institutional-holding summaries and institution-type
/// breakdowns from documented F10 shareholder-research fields.
pub const MIGRATION_33: &str = r#"
CREATE TABLE IF NOT EXISTS stock_institutions (
    code                TEXT NOT NULL,
    report_date         TEXT NOT NULL,
    institution_count   REAL,
    total_shares        REAL,
    change_shares       REAL,
    market_value        REAL,
    holding_pct         REAL,
    market_value_pct    REAL,
    avg_shares          REAL,
    source              TEXT NOT NULL,
    fetched_at          TEXT NOT NULL,
    run_id              INTEGER,
    PRIMARY KEY (code, report_date, source)
);
CREATE INDEX IF NOT EXISTS idx_stock_institutions_code
    ON stock_institutions(code, report_date DESC);

CREATE TABLE IF NOT EXISTS stock_institution_types (
    code                TEXT NOT NULL,
    report_date         TEXT NOT NULL,
    institution_type    TEXT NOT NULL,
    shares              REAL,
    holding_pct         REAL,
    change_value        REAL,
    change_text         TEXT,
    source              TEXT NOT NULL,
    fetched_at          TEXT NOT NULL,
    run_id              INTEGER,
    PRIMARY KEY (code, report_date, institution_type, source)
);
CREATE INDEX IF NOT EXISTS idx_stock_institution_types_code
    ON stock_institution_types(code, report_date DESC, institution_type);
"#;

/// v34: CNINFO (巨潮资讯) company catalog, normalized announcements and
/// on-demand PDF cache. CNINFO rows are an official disclosure source separate
/// from the generic `news_articles` table.
pub const MIGRATION_34: &str = r#"
CREATE TABLE IF NOT EXISTS cninfo_companies (
    code        TEXT PRIMARY KEY,
    name        TEXT NOT NULL,
    pinyin      TEXT NOT NULL DEFAULT '',
    category    TEXT NOT NULL DEFAULT '',
    org_id      TEXT NOT NULL,
    exchange    TEXT NOT NULL,
    delisted    INTEGER NOT NULL DEFAULT 0 CHECK (delisted IN (0, 1)),
    updated_at  TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_cninfo_companies_name
    ON cninfo_companies(name);
CREATE INDEX IF NOT EXISTS idx_cninfo_companies_org
    ON cninfo_companies(org_id);

CREATE TABLE IF NOT EXISTS cninfo_announcements (
    announcement_id     TEXT PRIMARY KEY,
    code                TEXT NOT NULL,
    sec_name            TEXT NOT NULL DEFAULT '',
    org_id              TEXT NOT NULL DEFAULT '',
    title               TEXT NOT NULL,
    published_at        TEXT NOT NULL DEFAULT '',
    timestamp_ms        INTEGER NOT NULL DEFAULT 0,
    category            TEXT,
    column_id           TEXT,
    page_column         TEXT,
    announcement_type   TEXT,
    pdf_url             TEXT,
    detail_url          TEXT NOT NULL DEFAULT '',
    adjunct_size        INTEGER,
    adjunct_type        TEXT,
    content_hash        TEXT,
    first_seen_at       TEXT NOT NULL,
    last_seen_at        TEXT NOT NULL,
    run_id              INTEGER
);
CREATE INDEX IF NOT EXISTS idx_cninfo_announcements_code_published
    ON cninfo_announcements(code, published_at DESC, announcement_id DESC);
CREATE INDEX IF NOT EXISTS idx_cninfo_announcements_published
    ON cninfo_announcements(published_at DESC, announcement_id DESC);
CREATE INDEX IF NOT EXISTS idx_cninfo_announcements_type
    ON cninfo_announcements(announcement_type, published_at DESC);

CREATE TABLE IF NOT EXISTS cninfo_document_cache (
    announcement_id TEXT PRIMARY KEY,
    url             TEXT NOT NULL,
    content_type    TEXT NOT NULL,
    byte_size       INTEGER NOT NULL CHECK (byte_size > 0),
    data            BLOB NOT NULL,
    fetched_at      TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_cninfo_document_cache_fetched
    ON cninfo_document_cache(fetched_at);
"#;

/// v35: CNINFO 互动易 questions, company profiles and raw data-center records.
pub const MIGRATION_35: &str = r#"
CREATE TABLE IF NOT EXISTS cninfo_irm_questions (
    question_id     TEXT PRIMARY KEY,
    code            TEXT NOT NULL,
    sec_name        TEXT NOT NULL DEFAULT '',
    question        TEXT NOT NULL,
    answer          TEXT NOT NULL DEFAULT '',
    answered        INTEGER NOT NULL DEFAULT 0 CHECK (answered IN (0, 1)),
    asked_at        TEXT NOT NULL DEFAULT '',
    answered_at     TEXT NOT NULL DEFAULT '',
    asked_ms        INTEGER NOT NULL DEFAULT 0,
    answered_ms     INTEGER NOT NULL DEFAULT 0,
    source_url      TEXT NOT NULL DEFAULT '',
    first_seen_at   TEXT NOT NULL,
    last_seen_at    TEXT NOT NULL,
    run_id          INTEGER
);
CREATE INDEX IF NOT EXISTS idx_cninfo_irm_questions_code_asked
    ON cninfo_irm_questions(code, asked_at DESC, question_id DESC);
CREATE INDEX IF NOT EXISTS idx_cninfo_irm_questions_asked
    ON cninfo_irm_questions(asked_at DESC, question_id DESC);

CREATE TABLE IF NOT EXISTS cninfo_company_profiles (
    code                    TEXT PRIMARY KEY,
    name                    TEXT NOT NULL DEFAULT '',
    short_name              TEXT NOT NULL DEFAULT '',
    full_name               TEXT NOT NULL DEFAULT '',
    org_id                  TEXT NOT NULL DEFAULT '',
    stock_type              TEXT NOT NULL DEFAULT '',
    industry                TEXT NOT NULL DEFAULT '',
    market                  TEXT NOT NULL DEFAULT '',
    website                 TEXT NOT NULL DEFAULT '',
    email                   TEXT NOT NULL DEFAULT '',
    phone                   TEXT NOT NULL DEFAULT '',
    address                 TEXT NOT NULL DEFAULT '',
    office_address          TEXT NOT NULL DEFAULT '',
    business_scope          TEXT NOT NULL DEFAULT '',
    company_intro           TEXT NOT NULL DEFAULT '',
    main_business           TEXT NOT NULL DEFAULT '',
    registered_capital      TEXT NOT NULL DEFAULT '',
    founded_at              TEXT NOT NULL DEFAULT '',
    listed_at               TEXT NOT NULL DEFAULT '',
    legal_representative    TEXT NOT NULL DEFAULT '',
    chairman                TEXT NOT NULL DEFAULT '',
    controller              TEXT NOT NULL DEFAULT '',
    concepts                TEXT NOT NULL DEFAULT '',
    region                  TEXT NOT NULL DEFAULT '',
    raw_introduction        TEXT NOT NULL DEFAULT '{}',
    updated_at              TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS cninfo_datacenter_records (
    code            TEXT NOT NULL,
    dataset         TEXT NOT NULL,
    record_key      TEXT NOT NULL,
    period          TEXT NOT NULL DEFAULT '',
    payload_json    TEXT NOT NULL,
    updated_at      TEXT NOT NULL,
    PRIMARY KEY (code, dataset, record_key)
);
CREATE INDEX IF NOT EXISTS idx_cninfo_datacenter_records_code_dataset
    ON cninfo_datacenter_records(code, dataset, period DESC, record_key ASC);

CREATE TABLE IF NOT EXISTS cninfo_datacenter_sync (
    code            TEXT NOT NULL,
    dataset         TEXT NOT NULL,
    fetched_at      TEXT NOT NULL,
    record_count    INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (code, dataset)
);
"#;

/// v36: F10 profit forecasts, forecast actuals and finance diagnosis rows.
pub const MIGRATION_36: &str = r#"
CREATE TABLE IF NOT EXISTS stock_profit_forecasts (
    code                TEXT NOT NULL,
    base_year           TEXT NOT NULL,
    alignment_flag      INTEGER,
    eps_year1           REAL,
    eps_year2           REAL,
    eps_year3           REAL,
    net_profit_year1    REAL,
    net_profit_year2    REAL,
    net_profit_year3    REAL,
    revenue_year1       REAL,
    revenue_year2       REAL,
    revenue_year3       REAL,
    institution_count   INTEGER,
    source              TEXT NOT NULL,
    fetched_at          TEXT NOT NULL,
    run_id              INTEGER,
    PRIMARY KEY (code, base_year, source)
);
CREATE INDEX IF NOT EXISTS idx_stock_profit_forecasts_code
    ON stock_profit_forecasts(code, base_year DESC);

CREATE TABLE IF NOT EXISTS stock_profit_forecast_actuals (
    code                TEXT NOT NULL,
    year                TEXT NOT NULL,
    eps_actual          REAL,
    net_profit_actual   REAL,
    source              TEXT NOT NULL,
    fetched_at          TEXT NOT NULL,
    run_id              INTEGER,
    PRIMARY KEY (code, year, source)
);
CREATE INDEX IF NOT EXISTS idx_stock_profit_forecast_actuals_code
    ON stock_profit_forecast_actuals(code, year DESC);

CREATE TABLE IF NOT EXISTS stock_finance_diagnoses (
    code                TEXT NOT NULL,
    section             TEXT NOT NULL,
    report_date         TEXT NOT NULL,
    stock_name          TEXT,
    benchmark           TEXT,
    rank                INTEGER,
    rank_change         INTEGER,
    grade_code          TEXT,
    score               REAL,
    percentile          REAL,
    z_value             REAL,
    source              TEXT NOT NULL,
    fetched_at          TEXT NOT NULL,
    run_id              INTEGER,
    PRIMARY KEY (code, section, report_date, source)
);
CREATE INDEX IF NOT EXISTS idx_stock_finance_diagnoses_code
    ON stock_finance_diagnoses(code, report_date DESC, section ASC);
"#;

/// v37: normalized F10 governance, northbound holdings, allotment and index
/// change rows, plus a generic raw-row table for sections whose fields are
/// not documented. Unknown fields stay in `raw_json` / `row_json` untouched.
pub const MIGRATION_37: &str = r#"
CREATE TABLE IF NOT EXISTS stock_violations (
    code                    TEXT NOT NULL,
    row_key                 TEXT NOT NULL,
    detail_id               TEXT,
    filing_date             TEXT,
    progress                TEXT,
    penalty_decision        TEXT,
    penalty_published_date  TEXT,
    case_type               TEXT,
    extension               TEXT,
    query_key               TEXT NOT NULL DEFAULT '',
    source                  TEXT NOT NULL,
    fetched_at              TEXT NOT NULL,
    run_id                  INTEGER,
    raw_json                TEXT NOT NULL,
    PRIMARY KEY (code, row_key, query_key, source)
);
CREATE INDEX IF NOT EXISTS idx_stock_violations_code
    ON stock_violations(code, filing_date DESC);

CREATE TABLE IF NOT EXISTS stock_guarantees (
    code                    TEXT NOT NULL,
    row_key                 TEXT NOT NULL,
    report_date             TEXT,
    guarantor               TEXT,
    guaranteed_party        TEXT,
    amount                  REAL,
    currency                TEXT,
    guarantee_type          TEXT,
    completed_text          TEXT,
    related_party_text      TEXT,
    actual_date             TEXT,
    term                    TEXT,
    query_key               TEXT NOT NULL DEFAULT '',
    source                  TEXT NOT NULL,
    fetched_at              TEXT NOT NULL,
    run_id                  INTEGER,
    raw_json                TEXT NOT NULL,
    PRIMARY KEY (code, row_key, query_key, source)
);
CREATE INDEX IF NOT EXISTS idx_stock_guarantees_code
    ON stock_guarantees(code, report_date DESC);

CREATE TABLE IF NOT EXISTS stock_northbound_holdings (
    code                    TEXT NOT NULL,
    metric_date             TEXT NOT NULL,
    holding_pct             REAL,
    holding_shares          REAL,
    change_shares           REAL,
    change_pct              REAL,
    close_price             REAL,
    query_key               TEXT NOT NULL DEFAULT '',
    source                  TEXT NOT NULL,
    fetched_at              TEXT NOT NULL,
    run_id                  INTEGER,
    raw_json                TEXT NOT NULL,
    PRIMARY KEY (code, metric_date, query_key, source)
);
CREATE INDEX IF NOT EXISTS idx_stock_northbound_holdings_code
    ON stock_northbound_holdings(code, metric_date DESC);

CREATE TABLE IF NOT EXISTS stock_allotment_dates (
    code                    TEXT NOT NULL,
    allotment_date          TEXT NOT NULL,
    query_key               TEXT NOT NULL DEFAULT '',
    source                  TEXT NOT NULL,
    fetched_at              TEXT NOT NULL,
    run_id                  INTEGER,
    raw_json                TEXT NOT NULL,
    PRIMARY KEY (code, allotment_date, query_key, source)
);
CREATE INDEX IF NOT EXISTS idx_stock_allotment_dates_code
    ON stock_allotment_dates(code, allotment_date DESC);

CREATE TABLE IF NOT EXISTS stock_allotment_details (
    code                    TEXT NOT NULL,
    allotment_date          TEXT NOT NULL,
    row_key                 TEXT NOT NULL,
    institution_name        TEXT,
    shareholder_id          TEXT,
    detail_param            TEXT,
    detail_flag             TEXT,
    allotted_shares         REAL,
    subscribed_shares       REAL,
    allotted_amount         REAL,
    lockup_months           INTEGER,
    institution_type        TEXT,
    unlock_date             TEXT,
    query_key               TEXT NOT NULL DEFAULT '',
    source                  TEXT NOT NULL,
    fetched_at              TEXT NOT NULL,
    run_id                  INTEGER,
    raw_json                TEXT NOT NULL,
    PRIMARY KEY (code, allotment_date, row_key, query_key, source)
);
CREATE INDEX IF NOT EXISTS idx_stock_allotment_details_code
    ON stock_allotment_details(code, allotment_date DESC);

CREATE TABLE IF NOT EXISTS stock_index_changes (
    code                    TEXT NOT NULL,
    row_key                 TEXT NOT NULL,
    announce_date           TEXT,
    direction               TEXT,
    index_name              TEXT,
    announce_day_pct        REAL,
    adjust_date             TEXT,
    adjust_day_pct          REAL,
    query_key               TEXT NOT NULL DEFAULT '',
    source                  TEXT NOT NULL,
    fetched_at              TEXT NOT NULL,
    run_id                  INTEGER,
    raw_json                TEXT NOT NULL,
    PRIMARY KEY (code, row_key, query_key, source)
);
CREATE INDEX IF NOT EXISTS idx_stock_index_changes_code
    ON stock_index_changes(code, adjust_date DESC);

CREATE TABLE IF NOT EXISTS stock_f10_raw_rows (
    code                    TEXT NOT NULL,
    entry                   TEXT NOT NULL,
    section                 TEXT NOT NULL,
    query_key               TEXT NOT NULL,
    result_set              INTEGER NOT NULL,
    row_ordinal             INTEGER NOT NULL,
    row_key                 TEXT NOT NULL,
    columns_json            TEXT NOT NULL DEFAULT '[]',
    row_cells_json          TEXT,
    row_json                TEXT NOT NULL,
    source                  TEXT NOT NULL,
    fetched_at              TEXT NOT NULL,
    run_id                  INTEGER,
    PRIMARY KEY (code, entry, section, query_key, result_set, row_ordinal, source)
);
CREATE INDEX IF NOT EXISTS idx_stock_f10_raw_rows_code
    ON stock_f10_raw_rows(code, entry, section, query_key, result_set, row_ordinal);
"#;

/// v38: normalized F10 shareholder ranking/top-circulating/bond-holder rows
/// and individual overall ratings, plus the remaining raw-row partitions for
/// shareholders, stock score, profit forecast and finance diagnosis. Sections
/// without documented field mappings stay in `stock_f10_raw_rows`.
pub const MIGRATION_38: &str = r#"
CREATE TABLE IF NOT EXISTS stock_shareholder_rankings (
    code                    TEXT NOT NULL,
    peer_code               TEXT NOT NULL,
    peer_name               TEXT,
    market                  TEXT,
    shareholder_count       INTEGER,
    change_pct              REAL,
    row_order               INTEGER NOT NULL DEFAULT 0,
    query_key               TEXT NOT NULL DEFAULT '',
    source                  TEXT NOT NULL,
    fetched_at              TEXT NOT NULL,
    run_id                  INTEGER,
    raw_json                TEXT NOT NULL,
    PRIMARY KEY (code, peer_code, query_key, source)
);
CREATE INDEX IF NOT EXISTS idx_stock_shareholder_rankings_code
    ON stock_shareholder_rankings(code, row_order ASC);

CREATE TABLE IF NOT EXISTS stock_top_circulating_snapshots (
    code                    TEXT NOT NULL,
    report_date             TEXT NOT NULL,
    total_shares            REAL,
    circulating_shares      REAL,
    query_key               TEXT NOT NULL DEFAULT '',
    source                  TEXT NOT NULL,
    fetched_at              TEXT NOT NULL,
    run_id                  INTEGER,
    raw_json                TEXT NOT NULL,
    PRIMARY KEY (code, report_date, query_key, source)
);
CREATE INDEX IF NOT EXISTS idx_stock_top_circulating_snapshots_code
    ON stock_top_circulating_snapshots(code, report_date DESC);

CREATE TABLE IF NOT EXISTS stock_bond_holders (
    code                    TEXT NOT NULL,
    row_key                 TEXT NOT NULL,
    bond_code               TEXT,
    bond_name               TEXT,
    holding_count           REAL,
    holding_pct             REAL,
    query_key               TEXT NOT NULL DEFAULT '',
    source                  TEXT NOT NULL,
    fetched_at              TEXT NOT NULL,
    run_id                  INTEGER,
    raw_json                TEXT NOT NULL,
    PRIMARY KEY (code, row_key, query_key, source)
);
CREATE INDEX IF NOT EXISTS idx_stock_bond_holders_code
    ON stock_bond_holders(code, row_key ASC);

CREATE TABLE IF NOT EXISTS stock_overall_ratings (
    code                    TEXT NOT NULL,
    as_of_date              TEXT NOT NULL,
    total_score             REAL,
    industry_rank           INTEGER,
    industry_total          INTEGER,
    market_rank             INTEGER,
    market_total            INTEGER,
    beat_market_pct         REAL,
    capital_score           REAL,
    fundamental_score       REAL,
    news_score              REAL,
    theme_score             REAL,
    industry_name           TEXT,
    stock_name              TEXT,
    query_key               TEXT NOT NULL DEFAULT '',
    source                  TEXT NOT NULL,
    fetched_at              TEXT NOT NULL,
    run_id                  INTEGER,
    raw_json                TEXT NOT NULL,
    PRIMARY KEY (code, as_of_date, query_key, source)
);
CREATE INDEX IF NOT EXISTS idx_stock_overall_ratings_code
    ON stock_overall_ratings(code, as_of_date DESC);
"#;

/// v39: F10 company news/research/supervision/finance-review rows, the
/// `CWSearch.tzx_rcache` news/announcement/roadshow cache, and locally stored
/// `CWServ.tdxf10_gg_idreq` detail bodies. Digest (`zxts`) rows keep their raw
/// JSON in `stock_f10_raw_rows` because the method docs do not confirm field
/// mappings. Only documented fields become typed columns; missing values stay
/// SQL NULL.
pub const MIGRATION_39: &str = r#"
CREATE TABLE IF NOT EXISTS stock_research_reports (
    code            TEXT NOT NULL,
    row_key         TEXT NOT NULL,
    detail_id       TEXT,
    title           TEXT,
    rating          TEXT,
    analyst         TEXT,
    report_date     TEXT,
    server_flag     TEXT,
    attachment      TEXT,
    query_key       TEXT NOT NULL DEFAULT '',
    source          TEXT NOT NULL,
    fetched_at      TEXT NOT NULL,
    run_id          INTEGER,
    raw_json        TEXT NOT NULL,
    PRIMARY KEY (code, row_key, query_key, source)
);
CREATE INDEX IF NOT EXISTS idx_stock_research_reports_code
    ON stock_research_reports(code, report_date DESC);

CREATE TABLE IF NOT EXISTS stock_supervision_measures (
    code            TEXT NOT NULL,
    row_key         TEXT NOT NULL,
    publish_date    TEXT,
    target          TEXT,
    measure         TEXT,
    content         TEXT,
    link            TEXT,
    query_key       TEXT NOT NULL DEFAULT '',
    source          TEXT NOT NULL,
    fetched_at      TEXT NOT NULL,
    run_id          INTEGER,
    raw_json        TEXT NOT NULL,
    PRIMARY KEY (code, row_key, query_key, source)
);
CREATE INDEX IF NOT EXISTS idx_stock_supervision_measures_code
    ON stock_supervision_measures(code, publish_date DESC);

CREATE TABLE IF NOT EXISTS stock_finance_reviews (
    code            TEXT NOT NULL,
    row_key         TEXT NOT NULL,
    detail_id       TEXT,
    title           TEXT,
    institution     TEXT,
    review_date     TEXT,
    query_key       TEXT NOT NULL DEFAULT '',
    source          TEXT NOT NULL,
    fetched_at      TEXT NOT NULL,
    run_id          INTEGER,
    raw_json        TEXT NOT NULL,
    PRIMARY KEY (code, row_key, query_key, source)
);
CREATE INDEX IF NOT EXISTS idx_stock_finance_reviews_code
    ON stock_finance_reviews(code, review_date DESC);

CREATE TABLE IF NOT EXISTS stock_news_cache (
    code            TEXT NOT NULL,
    kind            TEXT NOT NULL,
    row_key         TEXT NOT NULL,
    rec_id          TEXT,
    title           TEXT,
    issue_date      TEXT,
    redistime       TEXT,
    tableid         TEXT,
    typecode        TEXT,
    typename        TEXT,
    url             TEXT,
    source_name     TEXT,
    relatecolumn    TEXT,
    roadshow_type   TEXT,
    start_date      TEXT,
    start_time      TEXT,
    end_time        TEXT,
    summary         TEXT,
    query_key       TEXT NOT NULL DEFAULT '',
    source          TEXT NOT NULL,
    fetched_at      TEXT NOT NULL,
    run_id          INTEGER,
    raw_json        TEXT NOT NULL,
    PRIMARY KEY (code, kind, row_key, query_key, source)
);
CREATE INDEX IF NOT EXISTS idx_stock_news_cache_code_kind_date
    ON stock_news_cache(code, kind, issue_date DESC);

CREATE TABLE IF NOT EXISTS stock_detail_bodies (
    detail_type     TEXT NOT NULL,
    record_id       TEXT NOT NULL,
    title           TEXT,
    content         TEXT,
    content_hash    TEXT,
    query_key       TEXT NOT NULL DEFAULT '',
    source          TEXT NOT NULL,
    fetched_at      TEXT NOT NULL,
    run_id          INTEGER,
    raw_json        TEXT NOT NULL,
    PRIMARY KEY (detail_type, record_id, query_key, source)
);
CREATE INDEX IF NOT EXISTS idx_stock_detail_bodies_record
    ON stock_detail_bodies(record_id);
"#;

/// v40: Sector Center — catalog, members, daily snapshots, daily flows,
/// sector watchlist and aliases. Additive only; stock v37-v39 tables and data
/// are untouched. Units stay `unknown` until upstream semantics are verified;
/// unprojected fields remain in `raw_json` / `extra_json`.
pub const MIGRATION_40: &str = r#"
CREATE TABLE IF NOT EXISTS sector_catalog (
    sector_id       TEXT PRIMARY KEY,
    source          TEXT NOT NULL,
    sector_code     TEXT NOT NULL,
    sector_name     TEXT NOT NULL,
    category        TEXT NOT NULL DEFAULT 'other',
    level           INTEGER,
    parent_id       TEXT,
    member_count    INTEGER,
    raw_json        TEXT,
    fetched_at      TEXT NOT NULL,
    run_id          INTEGER,
    UNIQUE (source, sector_code)
);
CREATE INDEX IF NOT EXISTS idx_sector_catalog_category
    ON sector_catalog(category, sector_name);
CREATE INDEX IF NOT EXISTS idx_sector_catalog_name
    ON sector_catalog(sector_name);

CREATE TABLE IF NOT EXISTS sector_members (
    sector_id   TEXT NOT NULL,
    stock_code  TEXT NOT NULL,
    stock_name  TEXT,
    exchange    TEXT,
    weight      REAL,
    in_date     TEXT,
    source      TEXT NOT NULL,
    raw_json    TEXT,
    fetched_at  TEXT NOT NULL,
    run_id      INTEGER,
    PRIMARY KEY (sector_id, stock_code)
);
CREATE INDEX IF NOT EXISTS idx_sector_members_stock
    ON sector_members(stock_code, sector_id);
CREATE INDEX IF NOT EXISTS idx_sector_members_fetched
    ON sector_members(sector_id, fetched_at);

CREATE TABLE IF NOT EXISTS sector_snapshots (
    sector_id             TEXT NOT NULL,
    trade_date            TEXT NOT NULL,
    source                TEXT NOT NULL,
    index_value           REAL,
    change_pct            REAL,
    change_pct_unit       TEXT NOT NULL DEFAULT 'unknown',
    turnover_amount       REAL,
    amount_unit           TEXT NOT NULL DEFAULT 'unknown',
    turnover_rate         REAL,
    amplitude             REAL,
    up_count              INTEGER,
    down_count            INTEGER,
    member_count          INTEGER,
    lead_stock_code       TEXT,
    lead_stock_name       TEXT,
    lead_stock_change_pct REAL,
    raw_json              TEXT,
    fetched_at            TEXT NOT NULL,
    run_id                INTEGER,
    PRIMARY KEY (sector_id, trade_date, source)
);
CREATE INDEX IF NOT EXISTS idx_sector_snapshots_date
    ON sector_snapshots(trade_date DESC, sector_id);

CREATE TABLE IF NOT EXISTS sector_flows (
    sector_id       TEXT NOT NULL,
    trade_date      TEXT NOT NULL,
    source          TEXT NOT NULL,
    stock_code      TEXT NOT NULL DEFAULT '',
    main_net        REAL,
    main_net_ratio  REAL,
    super_large_net REAL,
    large_net       REAL,
    medium_net      REAL,
    small_net       REAL,
    main_buy_net    REAL,
    amount_unit     TEXT NOT NULL DEFAULT 'unknown',
    ratio_unit      TEXT NOT NULL DEFAULT 'unknown',
    extra_json      TEXT,
    raw_json        TEXT,
    fetched_at      TEXT NOT NULL,
    run_id          INTEGER,
    PRIMARY KEY (sector_id, trade_date, source, stock_code)
);
CREATE INDEX IF NOT EXISTS idx_sector_flows_sector_date
    ON sector_flows(sector_id, trade_date DESC);
CREATE INDEX IF NOT EXISTS idx_sector_flows_stock_date
    ON sector_flows(stock_code, trade_date DESC);

CREATE TABLE IF NOT EXISTS sector_watchlist (
    sector_id  TEXT PRIMARY KEY,
    note       TEXT,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS sector_aliases (
    alias_key  TEXT NOT NULL,
    alias      TEXT NOT NULL,
    sector_id  TEXT NOT NULL,
    note       TEXT,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    PRIMARY KEY (alias_key, sector_id)
);
CREATE INDEX IF NOT EXISTS idx_sector_aliases_sector
    ON sector_aliases(sector_id);

INSERT OR IGNORE INTO dataset_expectations(dataset_prefix, max_lag_hours, stale_lag_hours)
    VALUES ('sector.', 24, 72);
"#;
