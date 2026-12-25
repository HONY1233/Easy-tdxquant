//! CNINFO (巨潮资讯) public disclosure client.
//!
//! The client talks to the public company-search, announcement-query and
//! static-PDF endpoints used by the CNINFO website. It reuses the bounded
//! F10 HTTP/TLS/DNS/proxy stack and the shared public-news rate limiter so a
//! caller cannot bypass pacing, retries or cooldown by cloning the client.
//! Endpoints are undocumented and may change; keep the official detail and
//! PDF URLs for provenance and respect the provider's terms of use.

use std::num::NonZeroU64;
use std::sync::Arc;
use std::time::{Duration, Instant};

use chrono::{FixedOffset, NaiveDate, TimeZone};
use serde_json::{json, Value};
use url::Url;

use crate::f10::{
    F10Client, F10ClientBuilder, F10Diagnostics, Header, ProxyUrl, ResolverPolicy, TlsPolicy,
};
use crate::news::{NewsDiagnostics, NewsRateControl, NewsRatePolicy, RateLimiter};
use crate::{Error, ErrorKind, OperationOptions, Result};

pub const CNINFO_BASE_URL: &str = "https://www.cninfo.com.cn/";
pub const CNINFO_STATIC_BASE_URL: &str = "https://static.cninfo.com.cn/";
pub const CNINFO_SEARCH_PATH: &str = "/new/information/topSearch/query";
pub const CNINFO_ANNOUNCEMENT_PATH: &str = "/new/hisAnnouncement/query";
pub const CNINFO_IRM_BASE_URL: &str = "https://irm.cninfo.com.cn/";
pub const CNINFO_IRM_QUESTION_PATH: &str = "/newircs/company/question";
pub const CNINFO_IRM_COMPANY_PATH: &str = "/newircs/company/company";
pub const CNINFO_IRM_DATA_PATH: &str = "/newircs/dataCenter/";
pub const CNINFO_MAX_PAGE_SIZE: u32 = 30;
pub const CNINFO_MAX_KEYWORD_CHARS: usize = 64;
pub const CNINFO_MAX_PDF_BYTES: usize = 10 * 1024 * 1024;
const CNINFO_MAX_PDF_URL_BYTES: usize = 2048;
const CNINFO_USER_AGENT: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";

/// Query for CNINFO's public company search.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CninfoCompanyQuery {
    keyword: String,
    limit: u32,
}

impl Default for CninfoCompanyQuery {
    fn default() -> Self {
        Self::new()
    }
}

impl CninfoCompanyQuery {
    pub fn new() -> Self {
        Self {
            keyword: String::new(),
            limit: 10,
        }
    }
    pub fn with_keyword(mut self, value: impl Into<String>) -> Self {
        self.keyword = value.into();
        self
    }
    pub fn with_limit(mut self, value: u32) -> Self {
        self.limit = value;
        self
    }
    pub fn keyword(&self) -> &str {
        &self.keyword
    }
    pub fn limit(&self) -> u32 {
        self.limit
    }
}

/// Normalized company entry returned by CNINFO company search.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CninfoCompany {
    pub code: String,
    pub name: String,
    pub pinyin: String,
    pub category: String,
    pub org_id: String,
    /// Exchange column used by CNINFO announcement queries: `szse`, `sse` or `bj`.
    pub exchange: String,
    pub delisted: bool,
}

/// Query for one page of CNINFO announcements.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CninfoAnnouncementQuery {
    code: String,
    org_id: String,
    column: String,
    date_from: Option<String>,
    date_to: Option<String>,
    category: Option<String>,
    keyword: Option<String>,
    page: u32,
    page_size: u32,
}

impl CninfoAnnouncementQuery {
    /// Create a query for one security. The exchange column is inferred from
    /// `org_id` (CNINFO prefixes `gssz`/`gssh`/`gfbj`) and falls back to the
    /// code prefix. Callers that already know the column can override it.
    pub fn new(code: impl Into<String>, org_id: impl Into<String>) -> Self {
        let code = code.into();
        let org_id = org_id.into();
        let column = infer_column(&code, &org_id).to_owned();
        Self {
            code,
            org_id,
            column,
            date_from: None,
            date_to: None,
            category: None,
            keyword: None,
            page: 1,
            page_size: 20,
        }
    }
    pub fn for_company(company: &CninfoCompany) -> Self {
        let mut query = Self::new(company.code.clone(), company.org_id.clone());
        if !company.exchange.is_empty() {
            query.column = company.exchange.clone();
        }
        query
    }
    pub fn with_column(mut self, value: impl Into<String>) -> Self {
        self.column = value.into();
        self
    }
    pub fn with_date_range(mut self, from: impl Into<String>, to: impl Into<String>) -> Self {
        self.date_from = Some(from.into());
        self.date_to = Some(to.into());
        self
    }
    pub fn with_date_from(mut self, from: impl Into<String>) -> Self {
        self.date_from = Some(from.into());
        self
    }
    pub fn with_date_to(mut self, to: impl Into<String>) -> Self {
        self.date_to = Some(to.into());
        self
    }
    pub fn with_category(mut self, value: impl Into<String>) -> Self {
        self.category = Some(value.into());
        self
    }
    pub fn with_keyword(mut self, value: impl Into<String>) -> Self {
        self.keyword = Some(value.into());
        self
    }
    pub fn with_page(mut self, value: u32) -> Self {
        self.page = value;
        self
    }
    pub fn with_page_size(mut self, value: u32) -> Self {
        self.page_size = value;
        self
    }
    pub fn code(&self) -> &str {
        &self.code
    }
    pub fn org_id(&self) -> &str {
        &self.org_id
    }
    pub fn column(&self) -> &str {
        &self.column
    }
    pub fn date_from(&self) -> Option<&str> {
        self.date_from.as_deref()
    }
    pub fn date_to(&self) -> Option<&str> {
        self.date_to.as_deref()
    }
    pub fn category(&self) -> Option<&str> {
        self.category.as_deref()
    }
    pub fn keyword(&self) -> Option<&str> {
        self.keyword.as_deref()
    }
    pub fn page(&self) -> u32 {
        self.page
    }
    pub fn page_size(&self) -> u32 {
        self.page_size
    }
}

/// One normalized CNINFO announcement row.
#[derive(Clone, Debug, PartialEq)]
pub struct CninfoAnnouncement {
    pub announcement_id: String,
    pub code: String,
    pub sec_name: String,
    pub org_id: String,
    pub title: String,
    /// Shanghai-local `YYYY-MM-DD HH:MM:SS`, derived from `announcementTime`.
    pub published_at: String,
    /// Upstream millisecond timestamp, or `0` when absent.
    pub timestamp_ms: i64,
    pub category: Option<String>,
    pub column_id: Option<String>,
    pub page_column: Option<String>,
    pub announcement_type: Option<String>,
    pub pdf_url: Option<String>,
    pub detail_url: String,
    /// Upstream `adjunctSize` value in KiB (kept as returned by CNINFO).
    pub adjunct_size: Option<i64>,
    pub adjunct_type: Option<String>,
}

/// One page of normalized CNINFO announcements.
#[derive(Clone, Debug, PartialEq)]
pub struct CninfoAnnouncementPage {
    pub items: Vec<CninfoAnnouncement>,
    pub total: i64,
    pub total_pages: i64,
    pub has_more: bool,
}

/// Query for one page of CNINFO 互动易 (investor interaction) questions.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CninfoIrmQuestionQuery {
    code: String,
    org_id: String,
    keyword: Option<String>,
    date_from: Option<String>,
    date_to: Option<String>,
    page: u32,
    page_size: u32,
}

impl CninfoIrmQuestionQuery {
    pub fn new(code: impl Into<String>, org_id: impl Into<String>) -> Self {
        Self {
            code: code.into(),
            org_id: org_id.into(),
            keyword: None,
            date_from: None,
            date_to: None,
            page: 1,
            page_size: 20,
        }
    }
    pub fn with_keyword(mut self, value: impl Into<String>) -> Self {
        self.keyword = Some(value.into());
        self
    }
    pub fn with_date_range(mut self, from: impl Into<String>, to: impl Into<String>) -> Self {
        self.date_from = Some(from.into());
        self.date_to = Some(to.into());
        self
    }
    pub fn with_date_from(mut self, from: impl Into<String>) -> Self {
        self.date_from = Some(from.into());
        self
    }
    pub fn with_date_to(mut self, to: impl Into<String>) -> Self {
        self.date_to = Some(to.into());
        self
    }
    pub fn with_page(mut self, value: u32) -> Self {
        self.page = value;
        self
    }
    pub fn with_page_size(mut self, value: u32) -> Self {
        self.page_size = value;
        self
    }
    pub fn code(&self) -> &str {
        &self.code
    }
    pub fn org_id(&self) -> &str {
        &self.org_id
    }
    pub fn keyword(&self) -> Option<&str> {
        self.keyword.as_deref()
    }
    pub fn date_from(&self) -> Option<&str> {
        self.date_from.as_deref()
    }
    pub fn date_to(&self) -> Option<&str> {
        self.date_to.as_deref()
    }
    pub fn page(&self) -> u32 {
        self.page
    }
    pub fn page_size(&self) -> u32 {
        self.page_size
    }
}

/// One normalized 互动易 question and company answer.
#[derive(Clone, Debug, PartialEq)]
pub struct CninfoIrmQuestion {
    pub question_id: String,
    pub code: String,
    pub sec_name: String,
    pub question: String,
    pub answer: String,
    pub answered: bool,
    /// Shanghai-local `YYYY-MM-DD HH:MM:SS`, derived from `pubDate`.
    pub asked_at: String,
    pub answered_at: String,
    pub asked_ms: i64,
    pub answered_ms: i64,
    pub source_url: String,
}

/// One page of 互动易 questions.
#[derive(Clone, Debug, PartialEq)]
pub struct CninfoIrmQuestionPage {
    pub items: Vec<CninfoIrmQuestion>,
    pub total: i64,
    pub total_pages: i64,
    pub has_more: bool,
}

/// CNINFO data-center datasets exposed through the public IRM endpoints.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CninfoDataCenterDataset {
    CompanyInfo,
    CompanyIntroduction,
    HisDividend,
    MainIndicators,
    TopTenStockholders,
    TopTenCirculatingStockholders,
    StockStructure,
    StockholderNum,
    FundHoldings,
    LiftBan,
    EquityPledge,
    FinancingSituation,
    IntegritySituation,
    StockSectorPlate,
}

impl CninfoDataCenterDataset {
    pub const ALL: &'static [Self] = &[
        Self::CompanyInfo,
        Self::CompanyIntroduction,
        Self::HisDividend,
        Self::MainIndicators,
        Self::TopTenStockholders,
        Self::TopTenCirculatingStockholders,
        Self::StockStructure,
        Self::StockholderNum,
        Self::FundHoldings,
        Self::LiftBan,
        Self::EquityPledge,
        Self::FinancingSituation,
        Self::IntegritySituation,
        Self::StockSectorPlate,
    ];

    pub fn key(self) -> &'static str {
        match self {
            Self::CompanyInfo => "company_info",
            Self::CompanyIntroduction => "introduction",
            Self::HisDividend => "dividend",
            Self::MainIndicators => "main_indicators",
            Self::TopTenStockholders => "top10_stockholders",
            Self::TopTenCirculatingStockholders => "top10_circulating_stockholders",
            Self::StockStructure => "stock_structure",
            Self::StockholderNum => "stockholder_num",
            Self::FundHoldings => "fund_holdings",
            Self::LiftBan => "lift_ban",
            Self::EquityPledge => "equity_pledge",
            Self::FinancingSituation => "financing",
            Self::IntegritySituation => "integrity",
            Self::StockSectorPlate => "sector_plate",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::CompanyInfo => "公司概况",
            Self::CompanyIntroduction => "公司介绍",
            Self::HisDividend => "历史分红",
            Self::MainIndicators => "主要指标",
            Self::TopTenStockholders => "十大股东",
            Self::TopTenCirculatingStockholders => "十大流通股东",
            Self::StockStructure => "股本结构",
            Self::StockholderNum => "股东户数",
            Self::FundHoldings => "基金持仓",
            Self::LiftBan => "限售解禁",
            Self::EquityPledge => "股权质押",
            Self::FinancingSituation => "再融资",
            Self::IntegritySituation => "诚信情况",
            Self::StockSectorPlate => "所属板块",
        }
    }

    pub fn path(self) -> &'static str {
        match self {
            Self::CompanyInfo => "getCompanyInfo",
            Self::CompanyIntroduction => "getCompanyIntroduction",
            Self::HisDividend => "getCompanyHisDividend",
            Self::MainIndicators => "getMainIndicators",
            Self::TopTenStockholders => "getTopTenStockholders",
            Self::TopTenCirculatingStockholders => "getTopTenCirculatingStockholders",
            Self::StockStructure => "getStockStructure",
            Self::StockholderNum => "getStockholderNum",
            Self::FundHoldings => "getFundHoldings",
            Self::LiftBan => "getLiftBan",
            Self::EquityPledge => "getEquityPledge",
            Self::FinancingSituation => "getFinancingSituation",
            Self::IntegritySituation => "getIntegritySituation",
            Self::StockSectorPlate => "getStockSectorPlate",
        }
    }

    pub fn from_key(key: &str) -> Option<Self> {
        let key = key.trim().to_ascii_lowercase();
        Self::ALL
            .iter()
            .copied()
            .find(|dataset| dataset.key() == key)
    }
}

/// One page of raw CNINFO data-center records (kept as JSON for provenance).
#[derive(Clone, Debug, PartialEq)]
pub struct CninfoDataCenterPage {
    pub dataset: CninfoDataCenterDataset,
    pub records: Vec<Value>,
    pub total: i64,
}

/// Normalized company profile assembled from IRM company metadata and the
/// CNINFO company introduction dataset.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CninfoCompanyProfile {
    pub code: String,
    pub name: String,
    pub short_name: String,
    pub full_name: String,
    pub org_id: String,
    pub stock_type: String,
    pub industry: String,
    pub market: String,
    pub website: String,
    pub email: String,
    pub phone: String,
    pub address: String,
    pub office_address: String,
    pub business_scope: String,
    pub company_intro: String,
    pub main_business: String,
    pub registered_capital: String,
    pub founded_at: String,
    pub listed_at: String,
    pub legal_representative: String,
    pub chairman: String,
    pub controller: String,
    pub concepts: String,
    pub region: String,
    pub raw_introduction: Value,
}

pub type CninfoDiagnostics = NewsDiagnostics;

/// Synchronous CNINFO client. Clones share the underlying F10 owner, rate
/// limiter and diagnostic state.
#[derive(Clone, Debug)]
pub struct CninfoClient {
    api: F10Client,
    static_http: F10Client,
    irm_form: F10Client,
    irm_json: F10Client,
    irm_base_url: String,
    static_base_url: String,
    rate: Arc<NewsRateControl>,
}

impl CninfoClient {
    pub fn builder() -> CninfoClientBuilder {
        CninfoClientBuilder::new()
    }

    pub fn search_companies(
        &self,
        query: &CninfoCompanyQuery,
        options: &OperationOptions,
    ) -> Result<Vec<CninfoCompany>> {
        validate_company_query(query)?;
        let url = endpoint_url(self.api.config().base_url(), CNINFO_SEARCH_PATH)?;
        let body = form_body(&[
            ("keyWord", query.keyword.trim().to_owned()),
            ("maxNum", query.limit.to_string()),
        ]);
        let limit = query.limit as usize;
        self.rate.run("CNINFO", || {
            self.api
                .post_bytes(url.clone(), body.clone(), options)
                .and_then(|bytes| parse_companies(&bytes, limit))
                .map_err(|error| error.with_context("request_path", url.path().to_owned()))
        })
    }

    pub fn query_announcements(
        &self,
        query: &CninfoAnnouncementQuery,
        options: &OperationOptions,
    ) -> Result<CninfoAnnouncementPage> {
        validate_announcement_query(query)?;
        let url = endpoint_url(self.api.config().base_url(), CNINFO_ANNOUNCEMENT_PATH)?;
        let stock = format!("{},{}", query.code.trim(), query.org_id.trim());
        let se_date = match (query.date_from.as_deref(), query.date_to.as_deref()) {
            (Some(from), Some(to)) => format!("{from}~{to}"),
            (Some(from), None) => format!("{from}~"),
            (None, Some(to)) => format!("~{to}"),
            (None, None) => String::new(),
        };
        let body = form_body(&[
            ("pageNum", query.page.to_string()),
            ("pageSize", query.page_size.to_string()),
            ("column", query.column.clone()),
            ("tabName", "fulltext".to_owned()),
            ("plate", String::new()),
            ("stock", stock),
            (
                "searchkey",
                query.keyword.clone().unwrap_or_default().trim().to_owned(),
            ),
            ("secDate", String::new()),
            ("tdate", String::new()),
            (
                "category",
                query.category.clone().unwrap_or_default().trim().to_owned(),
            ),
            ("trade", String::new()),
            ("seDate", se_date),
            ("sortName", String::new()),
            ("sortType", String::new()),
            ("isHLtitle", "true".to_owned()),
        ]);
        let static_base = self.static_base_url.clone();
        self.rate.run("CNINFO", || {
            self.api
                .post_bytes(url.clone(), body.clone(), options)
                .and_then(|bytes| {
                    parse_announcement_page(&bytes, &static_base, query.page, query.page_size)
                })
                .map_err(|error| error.with_context("request_path", url.path().to_owned()))
        })
    }

    /// Fetch the PDF for a stored/normalized announcement. The URL is validated
    /// against the configured static host and must use the same scheme/port.
    pub fn fetch_pdf(
        &self,
        announcement: &CninfoAnnouncement,
        options: &OperationOptions,
    ) -> Result<Vec<u8>> {
        let raw = announcement
            .pdf_url
            .as_deref()
            .ok_or_else(|| invalid("CNINFO announcement does not include a PDF URL"))?;
        self.fetch_pdf_url(raw, options)
    }

    pub fn fetch_pdf_url(&self, raw_url: &str, options: &OperationOptions) -> Result<Vec<u8>> {
        let url = validate_pdf_url(raw_url, &self.static_base_url)?;
        self.rate.run("CNINFO", || {
            self.static_http
                .get_bytes(url.clone(), options)
                .and_then(validate_pdf_body)
                .map_err(|error| error.with_context("request_path", url.path().to_owned()))
        })
    }

    /// Query 互动易 questions for one company. The caller supplies the
    /// CNINFO `org_id` (the IRM `secId`, e.g. `gssz0000001`).
    pub fn query_irm_questions(
        &self,
        query: &CninfoIrmQuestionQuery,
        options: &OperationOptions,
    ) -> Result<CninfoIrmQuestionPage> {
        validate_irm_question_query(query)?;
        let mut pairs = vec![
            ("stockcode", query.code.trim().to_owned()),
            ("orgId", query.org_id.trim().to_owned()),
            ("pageSize", query.page_size.to_string()),
            ("pageNum", query.page.to_string()),
            (
                "keyWord",
                query.keyword.clone().unwrap_or_default().trim().to_owned(),
            ),
        ];
        if let Some(from) = query.date_from.as_deref() {
            pairs.push(("startDay", format!("{from} 00:00:00")));
        } else {
            pairs.push(("startDay", String::new()));
        }
        if let Some(to) = query.date_to.as_deref() {
            pairs.push(("endDay", format!("{to} 23:59:59")));
        } else {
            pairs.push(("endDay", String::new()));
        }
        let url = endpoint_url_with_query(&self.irm_base_url, CNINFO_IRM_QUESTION_PATH, &pairs)?;
        self.rate.run("CNINFO-IRM", || {
            self.irm_form
                .post_bytes(url.clone(), Vec::new(), options)
                .and_then(|bytes| parse_irm_question_page(&bytes, query.page, query.page_size))
                .map_err(|error| error.with_context("request_path", url.path().to_owned()))
        })
    }

    /// Fetch the IRM company header and the CNINFO company introduction in two
    /// sequential rate-limited requests.
    pub fn fetch_company_profile(
        &self,
        code: &str,
        org_id: &str,
        options: &OperationOptions,
    ) -> Result<CninfoCompanyProfile> {
        let code = validate_security_code(code)?;
        let org_id = validate_org_id(org_id)?;
        let company_url = endpoint_url_with_query(
            &self.irm_base_url,
            CNINFO_IRM_COMPANY_PATH,
            &[("stockcode", code.clone()), ("orgId", org_id.clone())],
        )?;
        let company_bytes = self.rate.run("CNINFO-IRM", || {
            self.irm_form
                .post_bytes(company_url.clone(), Vec::new(), options)
                .map_err(|error| error.with_context("request_path", company_url.path().to_owned()))
        })?;
        let company = parse_json_response(&company_bytes, "IRM company")?;
        let intro_url = endpoint_url(
            &self.irm_base_url,
            &format!(
                "{CNINFO_IRM_DATA_PATH}{}",
                CninfoDataCenterDataset::CompanyIntroduction.path()
            ),
        )?;
        let intro_body = json!({"scode": code}).to_string().into_bytes();
        let intro_bytes = self.rate.run("CNINFO-IRM", || {
            self.irm_json
                .post_bytes(intro_url.clone(), intro_body.clone(), options)
                .map_err(|error| error.with_context("request_path", intro_url.path().to_owned()))
        })?;
        let introduction = parse_json_response(&intro_bytes, "company introduction")?;
        Ok(parse_company_profile(
            &code,
            &org_id,
            &company,
            &introduction,
        ))
    }

    /// Fetch one data-center dataset. `main_indicators` needs the upstream
    /// `sign` value from `getCompanyInfo`, so the client resolves it in a
    /// separate rate-limited request when required.
    pub fn fetch_data_center(
        &self,
        code: &str,
        dataset: CninfoDataCenterDataset,
        options: &OperationOptions,
    ) -> Result<CninfoDataCenterPage> {
        let code = validate_security_code(code)?;
        let sign = if dataset == CninfoDataCenterDataset::MainIndicators {
            Some(self.fetch_company_info_sign(&code, options)?)
        } else {
            None
        };
        let url = endpoint_url(
            &self.irm_base_url,
            &format!("{CNINFO_IRM_DATA_PATH}{}", dataset.path()),
        )?;
        let mut body = json!({"scode": code});
        if let Some(sign) = sign {
            if let Some(object) = body.as_object_mut() {
                object.insert("sign".to_owned(), json!(sign));
            }
        }
        let payload = body.to_string().into_bytes();
        let bytes = self.rate.run("CNINFO-IRM", || {
            self.irm_json
                .post_bytes(url.clone(), payload.clone(), options)
                .map_err(|error| error.with_context("request_path", url.path().to_owned()))
        })?;
        let root = parse_json_response(&bytes, dataset.label())?;
        parse_data_center_page(&root, dataset)
    }

    fn fetch_company_info_sign(&self, code: &str, options: &OperationOptions) -> Result<i64> {
        let url = endpoint_url(
            &self.irm_base_url,
            &format!(
                "{CNINFO_IRM_DATA_PATH}{}",
                CninfoDataCenterDataset::CompanyInfo.path()
            ),
        )?;
        let body = json!({"scode": code}).to_string().into_bytes();
        let bytes = self.rate.run("CNINFO-IRM", || {
            self.irm_json
                .post_bytes(url.clone(), body.clone(), options)
                .map_err(|error| error.with_context("request_path", url.path().to_owned()))
        })?;
        let root = parse_json_response(&bytes, "company info")?;
        root.get("data")
            .and_then(|data| data.get("records"))
            .and_then(Value::as_array)
            .and_then(|records| records.first())
            .and_then(|record| i64_field(record, "f002N"))
            .ok_or_else(|| protocol("CNINFO company info did not include a sign value"))
    }

    pub fn diagnostics(&self) -> Result<CninfoDiagnostics> {
        self.rate.diagnostics()
    }

    pub fn transport_diagnostics(&self) -> Result<F10Diagnostics> {
        self.api.diagnostics()
    }

    pub fn close(&self) -> Result<()> {
        let api = self.api.close();
        let pdf = self.static_http.close();
        let irm_form = self.irm_form.close();
        let irm_json = self.irm_json.close();
        api.and(pdf).and(irm_form).and(irm_json)
    }
}

/// Configuration assembly only. `build` does not resolve DNS or open sockets.
#[derive(Clone, Debug)]
pub struct CninfoClientBuilder {
    base_url: String,
    static_base_url: String,
    irm_base_url: String,
    min_interval: Duration,
    jitter_percent: u8,
    max_retries: u32,
    retry_base_delay: Duration,
    cooldown: Duration,
    pdf_timeout: Duration,
    f10: F10ClientBuilder,
}

impl Default for CninfoClientBuilder {
    fn default() -> Self {
        Self::new()
    }
}

impl CninfoClientBuilder {
    pub fn new() -> Self {
        Self {
            base_url: CNINFO_BASE_URL.to_owned(),
            static_base_url: CNINFO_STATIC_BASE_URL.to_owned(),
            irm_base_url: CNINFO_IRM_BASE_URL.to_owned(),
            min_interval: Duration::from_millis(5_000),
            jitter_percent: 20,
            max_retries: 1,
            retry_base_delay: Duration::from_secs(5),
            cooldown: Duration::from_secs(1_800),
            pdf_timeout: Duration::from_secs(30),
            f10: F10ClientBuilder::new().with_max_redirects(0),
        }
    }
    pub fn with_base_url(mut self, value: impl Into<String>) -> Self {
        self.base_url = value.into();
        self
    }
    pub fn with_static_base_url(mut self, value: impl Into<String>) -> Self {
        self.static_base_url = value.into();
        self
    }
    pub fn with_irm_base_url(mut self, value: impl Into<String>) -> Self {
        self.irm_base_url = value.into();
        self
    }
    /// Minimum spacing between requests. Defaults to 5 s; jitter only lengthens
    /// this floor and never shortens it.
    pub fn with_min_interval(mut self, value: Duration) -> Self {
        self.min_interval = value;
        self
    }
    pub fn with_jitter_percent(mut self, value: u8) -> Self {
        self.jitter_percent = value;
        self
    }
    pub fn with_max_retries(mut self, value: u32) -> Self {
        self.max_retries = value;
        self
    }
    pub fn with_retry_base_delay(mut self, value: Duration) -> Self {
        self.retry_base_delay = value;
        self
    }
    pub fn with_cooldown(mut self, value: Duration) -> Self {
        self.cooldown = value;
        self
    }
    pub fn with_timeout(mut self, value: Duration) -> Self {
        self.f10 = self.f10.with_timeout(value);
        self
    }
    pub fn with_pdf_timeout(mut self, value: Duration) -> Self {
        self.pdf_timeout = value;
        self
    }
    pub fn with_tls(mut self, value: TlsPolicy) -> Self {
        self.f10 = self.f10.with_tls(value);
        self
    }
    pub fn with_resolver(mut self, value: ResolverPolicy) -> Self {
        self.f10 = self.f10.with_resolver(value);
        self
    }
    pub fn with_proxy(mut self, value: Option<ProxyUrl>) -> Self {
        self.f10 = self.f10.with_proxy(value);
        self
    }
    pub fn with_prefer_ipv4(mut self, value: bool) -> Self {
        self.f10 = self.f10.with_prefer_ipv4(value);
        self
    }
    pub fn with_max_redirects(mut self, value: u8) -> Self {
        self.f10 = self.f10.with_max_redirects(value);
        self
    }
    pub fn with_max_response_bytes(mut self, value: NonZeroU64) -> Self {
        self.f10 = self.f10.with_max_response_bytes(value);
        self
    }
    pub fn with_max_encoded_bytes(mut self, value: NonZeroU64) -> Self {
        self.f10 = self.f10.with_max_encoded_bytes(value);
        self
    }
    pub fn with_max_header_bytes(mut self, value: std::num::NonZeroUsize) -> Self {
        self.f10 = self.f10.with_max_header_bytes(value);
        self
    }
    pub fn with_close_timeout(mut self, value: Duration) -> Self {
        self.f10 = self.f10.with_close_timeout(value);
        self
    }
    pub fn with_cleanup_timeout(mut self, value: Duration) -> Self {
        self.f10 = self.f10.with_cleanup_timeout(value);
        self
    }

    pub fn build(self) -> Result<CninfoClient> {
        if self.min_interval.is_zero() || Instant::now().checked_add(self.min_interval).is_none() {
            return Err(invalid(
                "CNINFO request interval must be positive and fit the monotonic clock",
            ));
        }
        if self.jitter_percent > 50 {
            return Err(invalid("CNINFO jitter_percent must be between 0 and 50"));
        }
        if self.max_retries > 5 {
            return Err(invalid("CNINFO max_retries must be between 0 and 5"));
        }
        if self.retry_base_delay.is_zero()
            || Instant::now().checked_add(self.retry_base_delay).is_none()
        {
            return Err(invalid(
                "CNINFO retry delay must be positive and fit the monotonic clock",
            ));
        }
        if self.cooldown.is_zero() || Instant::now().checked_add(self.cooldown).is_none() {
            return Err(invalid(
                "CNINFO cooldown must be positive and fit the monotonic clock",
            ));
        }
        if self.pdf_timeout.is_zero() || Instant::now().checked_add(self.pdf_timeout).is_none() {
            return Err(invalid(
                "CNINFO PDF timeout must be positive and fit the monotonic clock",
            ));
        }
        let api_url = parse_base_url(&self.base_url, "CNINFO base URL")?;
        let static_url = parse_base_url(&self.static_base_url, "CNINFO static base URL")?;
        let irm_url = parse_base_url(&self.irm_base_url, "CNINFO IRM base URL")?;
        let policy = NewsRatePolicy {
            min_interval: self.min_interval,
            jitter_percent: self.jitter_percent,
            max_retries: self.max_retries,
            retry_base_delay: self.retry_base_delay,
            cooldown: self.cooldown,
        };
        let rate = Arc::new(NewsRateControl::new(
            policy,
            RateLimiter::new(self.min_interval, self.jitter_percent),
        ));
        let api_headers = vec![
            Header::new("Accept", "application/json, text/plain, */*")?,
            Header::new(
                "Content-Type",
                "application/x-www-form-urlencoded; charset=UTF-8",
            )?,
            Header::new("User-Agent", CNINFO_USER_AGENT)?,
            Header::new("Referer", "https://www.cninfo.com.cn/")?,
            Header::new("Accept-Language", "zh-CN,zh;q=0.9")?,
            Header::new("X-Requested-With", "XMLHttpRequest")?,
        ];
        let pdf_headers = vec![
            Header::new(
                "Accept",
                "application/pdf,application/octet-stream,*/*;q=0.8",
            )?,
            Header::new("User-Agent", CNINFO_USER_AGENT)?,
            Header::new("Referer", "https://www.cninfo.com.cn/")?,
            Header::new("Accept-Language", "zh-CN,zh;q=0.9")?,
        ];
        let irm_form_headers = vec![
            Header::new("Accept", "application/json, text/plain, */*")?,
            Header::new(
                "Content-Type",
                "application/x-www-form-urlencoded; charset=UTF-8",
            )?,
            Header::new("User-Agent", CNINFO_USER_AGENT)?,
            Header::new("Referer", "https://irm.cninfo.com.cn/")?,
            Header::new("Accept-Language", "zh-CN,zh;q=0.9")?,
            Header::new("X-Requested-With", "XMLHttpRequest")?,
        ];
        let irm_json_headers = vec![
            Header::new("Accept", "application/json, text/plain, */*")?,
            Header::new("Content-Type", "application/json; charset=UTF-8")?,
            Header::new("User-Agent", CNINFO_USER_AGENT)?,
            Header::new("Referer", "https://irm.cninfo.com.cn/")?,
            Header::new("Accept-Language", "zh-CN,zh;q=0.9")?,
            Header::new("X-Requested-With", "XMLHttpRequest")?,
        ];
        let api = self
            .f10
            .clone()
            .with_base_url(api_url.to_string())
            .with_headers(api_headers)
            .build()?;
        let irm_form = self
            .f10
            .clone()
            .with_base_url(irm_url.to_string())
            .with_headers(irm_form_headers)
            .build()?;
        let irm_json = self
            .f10
            .clone()
            .with_base_url(irm_url.to_string())
            .with_headers(irm_json_headers)
            .build()?;
        let static_http = self
            .f10
            .with_base_url(static_url.to_string())
            .with_timeout(self.pdf_timeout)
            .with_max_redirects(0)
            .with_max_response_bytes(
                NonZeroU64::new((CNINFO_MAX_PDF_BYTES + 1024 * 1024) as u64)
                    .ok_or_else(|| invalid("CNINFO PDF response limit is invalid"))?,
            )
            .with_headers(pdf_headers)
            .build()?;
        Ok(CninfoClient {
            api,
            static_http,
            irm_form,
            irm_json,
            irm_base_url: irm_url.to_string(),
            static_base_url: static_url.to_string(),
            rate,
        })
    }
}

/// Normalize a CNINFO static PDF URL. Only `https://static.cninfo.com.cn`
/// URLs are accepted; relative `adjunctUrl` values are resolved against that
/// host.
pub fn normalize_cninfo_pdf_url(raw: &str) -> Result<String> {
    Ok(validate_pdf_url(raw, CNINFO_STATIC_BASE_URL)?.to_string())
}

/// Validate a CNINFO static PDF URL against a trusted static base.
fn validate_pdf_url(raw: &str, static_base: &str) -> Result<Url> {
    let raw = raw.trim();
    if raw.is_empty() || raw.len() > CNINFO_MAX_PDF_URL_BYTES {
        return Err(invalid("CNINFO PDF URL is empty or too long"));
    }
    if raw.chars().any(char::is_control) {
        return Err(invalid("CNINFO PDF URL contains a control character"));
    }
    if raw.contains("..") || raw.contains('\\') || raw.to_ascii_lowercase().contains("%2e") {
        return Err(invalid("CNINFO PDF URL must not contain traversal"));
    }
    let base = parse_base_url(static_base, "CNINFO static base URL")?;
    let candidate = if raw.starts_with("http://") || raw.starts_with("https://") {
        Url::parse(raw).map_err(|error| invalid("invalid CNINFO PDF URL").with_source(error))?
    } else {
        if raw.contains("://") || raw.starts_with("//") {
            return Err(invalid(
                "CNINFO PDF URL must be relative or absolute http(s)",
            ));
        }
        base.join(raw.trim_start_matches('/'))
            .map_err(|error| invalid("invalid CNINFO PDF URL").with_source(error))?
    };
    if !candidate.username().is_empty() || candidate.password().is_some() {
        return Err(invalid("CNINFO PDF URL must not contain credentials"));
    }
    if candidate.scheme() != base.scheme() {
        return Err(invalid("CNINFO PDF URL scheme must match the static base"));
    }
    if candidate.host_str() != base.host_str()
        || candidate.port_or_known_default() != base.port_or_known_default()
    {
        return Err(invalid(
            "CNINFO PDF URL must point at the configured static CNINFO host",
        ));
    }
    let path = candidate.path().to_ascii_lowercase();
    if !path.ends_with(".pdf") || path.contains("..") || candidate.fragment().is_some() {
        return Err(invalid(
            "CNINFO PDF URL must be a .pdf path without traversal",
        ));
    }
    Ok(candidate)
}

fn validate_company_query(query: &CninfoCompanyQuery) -> Result<()> {
    let keyword = query.keyword.trim();
    if keyword.is_empty() {
        return Err(invalid("CNINFO company keyword is required"));
    }
    if keyword.chars().count() > CNINFO_MAX_KEYWORD_CHARS {
        return Err(invalid("CNINFO company keyword is too long"));
    }
    if !(1..=20).contains(&query.limit) {
        return Err(invalid("CNINFO company limit must be between 1 and 20"));
    }
    Ok(())
}

fn validate_announcement_query(query: &CninfoAnnouncementQuery) -> Result<()> {
    let code = query.code.trim();
    if code.is_empty() || code.len() > 16 || !code.chars().all(|ch| ch.is_ascii_alphanumeric()) {
        return Err(invalid("CNINFO stock code is invalid"));
    }
    let org_id = query.org_id.trim();
    if org_id.is_empty()
        || org_id.len() > 64
        || !org_id.chars().all(|ch| ch.is_ascii_alphanumeric())
    {
        return Err(invalid("CNINFO org_id is invalid"));
    }
    let column = query.column.trim();
    if !matches!(column, "szse" | "sse" | "bj") {
        return Err(invalid("CNINFO column must be szse, sse or bj"));
    }
    if !(1..=100).contains(&query.page) {
        return Err(invalid("CNINFO page must be between 1 and 100"));
    }
    if query.page_size == 0 || query.page_size > CNINFO_MAX_PAGE_SIZE {
        return Err(invalid("CNINFO page_size must be between 1 and 30"));
    }
    let mut previous: Option<NaiveDate> = None;
    for value in [query.date_from.as_deref(), query.date_to.as_deref()]
        .into_iter()
        .flatten()
    {
        let date = NaiveDate::parse_from_str(value.trim(), "%Y-%m-%d")
            .map_err(|error| invalid("CNINFO date must be YYYY-MM-DD").with_source(error))?;
        if let Some(previous) = previous {
            if date < previous {
                return Err(invalid("CNINFO date_from must not be after date_to"));
            }
        }
        previous = Some(date);
    }
    if let Some(category) = query.category.as_deref() {
        if category.trim().chars().count() > 100 {
            return Err(invalid("CNINFO category filter is too long"));
        }
    }
    if let Some(keyword) = query.keyword.as_deref() {
        if keyword.trim().chars().count() > 100 {
            return Err(invalid("CNINFO keyword filter is too long"));
        }
    }
    Ok(())
}

fn parse_base_url(value: &str, label: &str) -> Result<Url> {
    let url = Url::parse(value)
        .map_err(|error| invalid(&format!("invalid {label}")).with_source(error))?;
    if !matches!(url.scheme(), "http" | "https") {
        return Err(invalid(&format!("{label} must use http or https")));
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err(invalid(&format!("{label} must not contain credentials")));
    }
    if url.query().is_some() || url.fragment().is_some() {
        return Err(invalid(&format!(
            "{label} must not contain query or fragment"
        )));
    }
    Ok(url)
}

fn endpoint_url(base_url: &str, path: &str) -> Result<Url> {
    let mut url = Url::parse(base_url)
        .map_err(|error| invalid("invalid CNINFO base URL").with_source(error))?;
    let mut base_path = url.path().trim_end_matches('/').to_owned();
    base_path.push_str(path);
    url.set_path(&base_path);
    url.set_query(None);
    url.set_fragment(None);
    Ok(url)
}

fn form_body(pairs: &[(&str, String)]) -> Vec<u8> {
    let mut serializer = url::form_urlencoded::Serializer::new(String::new());
    for (key, value) in pairs {
        serializer.append_pair(key, value);
    }
    serializer.finish().into_bytes()
}

fn parse_companies(bytes: &[u8], limit: usize) -> Result<Vec<CninfoCompany>> {
    let root = parse_json_response(bytes, "company search")?;
    let rows = root
        .as_array()
        .ok_or_else(|| protocol("CNINFO company search response is not an array"))?;
    let mut items = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for row in rows {
        let code = string_field(row, "code");
        let org_id = string_field(row, "orgId");
        if code.is_empty() || org_id.is_empty() || !seen.insert(code.clone()) {
            continue;
        }
        let name = string_field(row, "zwjc");
        let exchange = infer_column(&code, &org_id).to_owned();
        items.push(CninfoCompany {
            code,
            name,
            pinyin: string_field(row, "pinyin"),
            category: string_field(row, "category"),
            org_id,
            exchange,
            delisted: bool_field(row, "delisted").unwrap_or(false),
        });
        if items.len() >= limit {
            break;
        }
    }
    Ok(items)
}

fn parse_announcement_page(
    bytes: &[u8],
    static_base_url: &str,
    page: u32,
    page_size: u32,
) -> Result<CninfoAnnouncementPage> {
    let root = parse_json_response(bytes, "announcement query")?;
    let total = i64_field(&root, "totalAnnouncement")
        .or_else(|| i64_field(&root, "totalRecordNum"))
        .unwrap_or(0);
    let total_pages = i64_field(&root, "totalpages").unwrap_or(0);
    let rows = match root.get("announcements") {
        Some(Value::Array(rows)) => rows.as_slice(),
        Some(Value::Null) | None if total == 0 => &[],
        _ => {
            return Err(protocol(
                "CNINFO announcement response is missing announcements",
            ));
        }
    };
    let mut items = Vec::with_capacity(rows.len());
    let mut seen = std::collections::HashSet::new();
    for row in rows {
        if let Some(item) = parse_announcement(row, static_base_url)? {
            if seen.insert(item.announcement_id.clone()) {
                items.push(item);
            }
        }
    }
    let has_more = bool_field(&root, "hasMore").unwrap_or_else(|| {
        if total_pages > 0 {
            i64::from(page) < total_pages
        } else {
            total > i64::from(page) * i64::from(page_size)
        }
    });
    Ok(CninfoAnnouncementPage {
        items,
        total,
        total_pages,
        has_more,
    })
}

fn parse_announcement(row: &Value, static_base_url: &str) -> Result<Option<CninfoAnnouncement>> {
    let announcement_id = string_field(row, "announcementId");
    if announcement_id.is_empty() {
        return Ok(None);
    }
    let title = clean_title(&string_field(row, "announcementTitle"));
    if title.is_empty() {
        return Ok(None);
    }
    let code = string_field(row, "secCode");
    let sec_name = string_field(row, "secName");
    let org_id = string_field(row, "orgId");
    let timestamp_ms = i64_field(row, "announcementTime").unwrap_or(0);
    let published_at = format_shanghai_time_ms(timestamp_ms);
    let date_part = published_at.get(0..10).unwrap_or("");
    let detail_url = build_detail_url(&code, &org_id, &announcement_id, date_part);
    let pdf_url = {
        let raw = string_field(row, "adjunctUrl");
        if raw.is_empty() {
            None
        } else {
            validate_pdf_url(&raw, static_base_url)
                .ok()
                .map(|url| url.to_string())
        }
    };
    Ok(Some(CninfoAnnouncement {
        announcement_id,
        code,
        sec_name,
        org_id,
        title,
        published_at,
        timestamp_ms,
        category: non_empty(string_field(row, "category")),
        column_id: non_empty(string_field(row, "columnId")),
        page_column: non_empty(string_field(row, "pageColumn")),
        announcement_type: non_empty(string_field(row, "announcementType")),
        pdf_url,
        detail_url,
        adjunct_size: i64_field(row, "adjunctSize"),
        adjunct_type: non_empty(string_field(row, "adjunctType")),
    }))
}

fn build_detail_url(code: &str, org_id: &str, announcement_id: &str, date: &str) -> String {
    let mut url = match Url::parse("https://www.cninfo.com.cn/new/disclosure/detail") {
        Ok(url) => url,
        Err(_) => return String::new(),
    };
    {
        let mut pairs = url.query_pairs_mut();
        pairs.append_pair("stockCode", code);
        pairs.append_pair("announcementId", announcement_id);
        pairs.append_pair("orgId", org_id);
        pairs.append_pair("announcementTime", date);
    }
    url.to_string()
}

fn parse_json_response(bytes: &[u8], label: &str) -> Result<Value> {
    if bytes.is_empty() {
        return Err(protocol(&format!("CNINFO {label} response is empty")));
    }
    serde_json::from_slice(bytes).map_err(|error| {
        let preview = String::from_utf8_lossy(&bytes[..bytes.len().min(512)]).to_ascii_lowercase();
        let message = if preview.contains("<html") || preview.contains("<!doctype") {
            format!(
                "CNINFO {label} returned an HTML page instead of JSON (possible risk-control page)"
            )
        } else {
            format!("CNINFO {label} response is not valid JSON")
        };
        protocol(&message).with_source(error)
    })
}

fn validate_pdf_body(body: Vec<u8>) -> Result<Vec<u8>> {
    if body.is_empty() {
        return Err(protocol("CNINFO PDF response is empty"));
    }
    if body.len() > CNINFO_MAX_PDF_BYTES {
        return Err(Error::new(
            ErrorKind::LimitExceeded,
            "CNINFO PDF response exceeds size limit",
        )
        .with_context("max_bytes", CNINFO_MAX_PDF_BYTES.to_string()));
    }
    if !body.starts_with(b"%PDF-") {
        let preview = String::from_utf8_lossy(&body[..body.len().min(256)]).to_ascii_lowercase();
        let message = if preview.contains("<html") || preview.contains("<!doctype") {
            "CNINFO PDF response is an HTML page instead of a PDF (possible risk-control page)"
        } else {
            "CNINFO PDF response does not start with the PDF magic header"
        };
        return Err(protocol(message));
    }
    Ok(body)
}

fn infer_column(code: &str, org_id: &str) -> &'static str {
    let org = org_id.trim().to_ascii_lowercase();
    if org.starts_with("gssz") {
        return "szse";
    }
    if org.starts_with("gssh") {
        return "sse";
    }
    if org.starts_with("gfbj") {
        return "bj";
    }
    let code = code.trim();
    if code.starts_with('6') || code.starts_with('5') || code.starts_with('9') {
        return "sse";
    }
    if code.starts_with('0')
        || code.starts_with('1')
        || code.starts_with('2')
        || code.starts_with('3')
    {
        return "szse";
    }
    if code.starts_with('4') || code.starts_with('8') {
        return "bj";
    }
    "szse"
}

fn format_shanghai_time_ms(timestamp_ms: i64) -> String {
    if timestamp_ms <= 0 {
        return String::new();
    }
    let seconds = timestamp_ms / 1_000;
    let Some(offset) = FixedOffset::east_opt(8 * 3600) else {
        return String::new();
    };
    offset
        .timestamp_opt(seconds, 0)
        .single()
        .map(|value| value.format("%Y-%m-%d %H:%M:%S").to_string())
        .unwrap_or_default()
}

fn clean_title(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut in_tag = false;
    for ch in raw.chars() {
        match ch {
            '<' => in_tag = true,
            '>' => in_tag = false,
            _ if !in_tag => out.push(ch),
            _ => {}
        }
    }
    decode_entities(out.trim())
}

fn decode_entities(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    let mut rest = value;
    while let Some(index) = rest.find('&') {
        out.push_str(&rest[..index]);
        rest = &rest[index..];
        if let Some(end) = rest.find(';').filter(|end| *end <= 10) {
            let entity = &rest[1..end];
            let decoded = match entity {
                "amp" => Some('&'),
                "lt" => Some('<'),
                "gt" => Some('>'),
                "quot" => Some('"'),
                "apos" => Some('\''),
                "#39" => Some('\''),
                "nbsp" => Some(' '),
                _ => None,
            };
            if let Some(decoded) = decoded {
                out.push(decoded);
                rest = &rest[end + 1..];
                continue;
            }
        }
        out.push('&');
        rest = &rest[1..];
    }
    out.push_str(rest);
    out
}

fn string_field(value: &Value, key: &str) -> String {
    value
        .get(key)
        .map(|field| match field {
            Value::String(text) => text.trim().to_owned(),
            Value::Number(number) => number.to_string(),
            Value::Bool(flag) => flag.to_string(),
            _ => String::new(),
        })
        .unwrap_or_default()
}

fn i64_field(value: &Value, key: &str) -> Option<i64> {
    value.get(key).and_then(|field| {
        field
            .as_i64()
            .or_else(|| field.as_str().and_then(|text| text.trim().parse().ok()))
    })
}

fn bool_field(value: &Value, key: &str) -> Option<bool> {
    value.get(key).and_then(|field| {
        field
            .as_bool()
            .or_else(|| {
                field.as_str().map(|text| {
                    matches!(
                        text.trim().to_ascii_lowercase().as_str(),
                        "true" | "1" | "yes"
                    )
                })
            })
            .or_else(|| field.as_i64().map(|number| number != 0))
    })
}

fn non_empty(value: String) -> Option<String> {
    (!value.is_empty()).then_some(value)
}

fn endpoint_url_with_query(base_url: &str, path: &str, pairs: &[(&str, String)]) -> Result<Url> {
    let mut url = endpoint_url(base_url, path)?;
    {
        let mut query = url.query_pairs_mut();
        for (key, value) in pairs {
            query.append_pair(key, value);
        }
    }
    Ok(url)
}

fn validate_security_code(code: &str) -> Result<String> {
    let code = code.trim().to_ascii_lowercase();
    if code.is_empty() || code.len() > 16 || !code.chars().all(|ch| ch.is_ascii_alphanumeric()) {
        return Err(invalid("CNINFO stock code is invalid"));
    }
    Ok(code)
}

fn validate_org_id(org_id: &str) -> Result<String> {
    let org_id = org_id.trim().to_owned();
    if org_id.is_empty()
        || org_id.len() > 64
        || !org_id.chars().all(|ch| ch.is_ascii_alphanumeric())
    {
        return Err(invalid("CNINFO org_id is invalid"));
    }
    Ok(org_id)
}

fn validate_irm_question_query(query: &CninfoIrmQuestionQuery) -> Result<()> {
    validate_security_code(&query.code)?;
    validate_org_id(&query.org_id)?;
    if !(1..=100).contains(&query.page) {
        return Err(invalid("CNINFO IRM page must be between 1 and 100"));
    }
    if query.page_size == 0 || query.page_size > CNINFO_MAX_PAGE_SIZE {
        return Err(invalid("CNINFO IRM page_size must be between 1 and 30"));
    }
    if let Some(keyword) = query.keyword.as_deref() {
        if keyword.trim().chars().count() > 100 {
            return Err(invalid("CNINFO IRM keyword is too long"));
        }
    }
    let mut previous: Option<NaiveDate> = None;
    for value in [query.date_from.as_deref(), query.date_to.as_deref()]
        .into_iter()
        .flatten()
    {
        let date = NaiveDate::parse_from_str(value.trim(), "%Y-%m-%d")
            .map_err(|error| invalid("CNINFO date must be YYYY-MM-DD").with_source(error))?;
        if let Some(previous) = previous {
            if date < previous {
                return Err(invalid("CNINFO date_from must not be after date_to"));
            }
        }
        previous = Some(date);
    }
    Ok(())
}

fn parse_irm_question_page(
    bytes: &[u8],
    page: u32,
    page_size: u32,
) -> Result<CninfoIrmQuestionPage> {
    let root = parse_json_response(bytes, "IRM questions")?;
    let total = i64_field(&root, "total")
        .or_else(|| i64_field(&root, "totalRecord"))
        .unwrap_or(0);
    let total_pages = i64_field(&root, "totalPage").unwrap_or(0);
    let rows = match root.get("rows").or_else(|| root.get("results")) {
        Some(Value::Array(rows)) => rows.as_slice(),
        Some(Value::Null) | None if total == 0 => &[],
        _ => return Err(protocol("CNINFO IRM response is missing rows")),
    };
    let mut items = Vec::with_capacity(rows.len());
    let mut seen = std::collections::HashSet::new();
    for row in rows {
        let mut question_id = string_field(row, "indexId");
        if question_id.is_empty() {
            question_id = string_field(row, "questionId");
        }
        if question_id.is_empty() || !seen.insert(question_id.clone()) {
            continue;
        }
        let question = clean_title(&string_field(row, "mainContent"));
        if question.is_empty() {
            continue;
        }
        let answer = clean_title(&string_field(row, "attachedContent"));
        let asked_ms = i64_field(row, "pubDate").unwrap_or(0);
        let answered_ms = i64_field(row, "attachedPubDate").unwrap_or(0);
        items.push(CninfoIrmQuestion {
            question_id: question_id.clone(),
            code: string_field(row, "stockCode"),
            sec_name: string_field(row, "companyShortName"),
            answered: !answer.is_empty(),
            question,
            answer,
            asked_at: format_shanghai_time_ms(asked_ms),
            answered_at: format_shanghai_time_ms(answered_ms),
            asked_ms,
            answered_ms,
            source_url: format!(
                "https://irm.cninfo.com.cn/ircs/question/questionDetail?questionId={question_id}"
            ),
        });
    }
    let has_more = if total_pages > 0 {
        i64::from(page) < total_pages
    } else {
        total > i64::from(page) * i64::from(page_size)
    };
    Ok(CninfoIrmQuestionPage {
        items,
        total,
        total_pages,
        has_more,
    })
}

fn parse_company_profile(
    code: &str,
    org_id: &str,
    company: &Value,
    introduction: &Value,
) -> CninfoCompanyProfile {
    let company_data = company.get("data").unwrap_or(&Value::Null);
    let intro_record = introduction
        .get("data")
        .and_then(|data| data.get("records"))
        .and_then(Value::as_array)
        .and_then(|records| records.first());
    let basic = intro_record
        .and_then(|record| record.get("basicInformation"))
        .and_then(Value::as_array)
        .and_then(|rows| rows.first());
    let text = |key: &str| -> String {
        basic
            .map(|value| string_field(value, key))
            .unwrap_or_default()
    };
    let short_name = {
        let value = string_field(company_data, "shortName");
        if value.is_empty() {
            let fallback = string_field(company_data, "secName");
            if fallback.is_empty() {
                text("asecname")
            } else {
                fallback
            }
        } else {
            value
        }
    };
    let full_name = {
        let value = string_field(company_data, "fullname");
        if value.is_empty() {
            text("orgname")
        } else {
            value
        }
    };
    let name = if !short_name.is_empty() {
        short_name.clone()
    } else {
        string_field(company_data, "secName")
    };
    let website = {
        let value = text("f011V");
        if value.is_empty() {
            string_field(company_data, "webAddress")
        } else {
            value
        }
    };
    let market = text("market");
    CninfoCompanyProfile {
        code: code.to_owned(),
        name,
        short_name,
        full_name,
        org_id: org_id.to_owned(),
        stock_type: string_field(company_data, "stockType"),
        industry: text("f032V"),
        market,
        website,
        email: text("f012V"),
        phone: text("f013V"),
        address: text("f004V"),
        office_address: text("f005V"),
        business_scope: text("f015V"),
        company_intro: text("f017V"),
        main_business: text("f016V"),
        registered_capital: text("f007N"),
        founded_at: text("f010D"),
        listed_at: text("f006D"),
        legal_representative: text("f042V"),
        chairman: text("f018V"),
        controller: text("f003V"),
        concepts: text("f044V"),
        region: String::new(),
        raw_introduction: introduction.clone(),
    }
}

fn parse_data_center_page(
    root: &Value,
    dataset: CninfoDataCenterDataset,
) -> Result<CninfoDataCenterPage> {
    if let Some(status) = i64_field(root, "statusCode") {
        if status != 200 {
            let message = string_field(root, "message");
            return Err(protocol(&format!(
                "CNINFO {} returned status {status}: {message}",
                dataset.label()
            )));
        }
    }
    let data = root.get("data").unwrap_or(&Value::Null);
    let records = data
        .get("records")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let total = i64_field(data, "total").unwrap_or(records.len() as i64);
    Ok(CninfoDataCenterPage {
        dataset,
        records,
        total,
    })
}

fn protocol(message: &str) -> Error {
    Error::new(ErrorKind::Protocol, message)
}

fn invalid(message: &str) -> Error {
    Error::new(ErrorKind::InvalidArgument, message)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read as _, Write as _};
    use std::net::TcpListener;
    use std::thread;

    #[test]
    fn parses_company_search_and_infers_exchange_columns() {
        let payload = r#"[
            {"code":"000001","pinyin":"payh","category":"A股","orgId":"gssz0000001","zwjc":"平安银行","delisted":"false"},
            {"code":"600519","pinyin":"gzmt","category":"A股","orgId":"gssh0600519","zwjc":"贵州茅台"},
            {"code":"830799","pinyin":"arrj","category":"A股","orgId":"gfbj0830799","zwjc":"艾融软件","delisted":"true"}
        ]"#;
        let items = parse_companies(payload.as_bytes(), 10).unwrap();
        assert_eq!(items.len(), 3);
        assert_eq!(items[0].exchange, "szse");
        assert_eq!(items[1].exchange, "sse");
        assert_eq!(items[2].exchange, "bj");
        assert!(items[2].delisted);
    }

    #[test]
    fn parses_announcement_page_cleans_title_and_builds_urls() {
        let payload = r#"{
            "totalAnnouncement": 2,
            "totalRecordNum": 2,
            "totalpages": 1,
            "hasMore": false,
            "announcements": [
                {
                    "secCode": "000001",
                    "secName": "平安银行",
                    "orgId": "gssz0000001",
                    "announcementId": "1225724977",
                    "announcementTitle": "<em>平安银行</em>投资者关系活动记录表 &amp; 附件",
                    "announcementTime": 1797264000000,
                    "adjunctUrl": "finalpage/2026-12-15/1225724977.PDF",
                    "adjunctSize": 216,
                    "adjunctType": "PDF",
                    "columnId": "09020202||250101||251302",
                    "pageColumn": "SZZB",
                    "announcementType": "01010501||010112||012335"
                },
                {
                    "secCode": "000001",
                    "secName": "平安银行",
                    "orgId": "gssz0000001",
                    "announcementId": "1225724977",
                    "announcementTitle": "重复记录",
                    "announcementTime": 1797264000000,
                    "adjunctUrl": "finalpage/2026-12-15/1225724977.PDF"
                }
            ]
        }"#;
        let page =
            parse_announcement_page(payload.as_bytes(), CNINFO_STATIC_BASE_URL, 1, 20).unwrap();
        assert_eq!(page.total, 2);
        assert_eq!(page.total_pages, 1);
        assert!(!page.has_more);
        assert_eq!(page.items.len(), 1);
        let item = &page.items[0];
        assert_eq!(item.announcement_id, "1225724977");
        assert_eq!(item.title, "平安银行投资者关系活动记录表 & 附件");
        assert_eq!(item.published_at, "2026-12-15 00:00:00");
        assert_eq!(
            item.pdf_url.as_deref(),
            Some("https://static.cninfo.com.cn/finalpage/2026-12-15/1225724977.PDF")
        );
        assert!(item.detail_url.contains("announcementId=1225724977"));
        assert_eq!(item.adjunct_size, Some(216));
    }

    #[test]
    fn rejects_html_risk_control_response_and_invalid_pdf() {
        let error = parse_announcement_page(
            b"<!DOCTYPE html><html><title>error</title></html>",
            CNINFO_STATIC_BASE_URL,
            1,
            20,
        )
        .unwrap_err();
        assert_eq!(error.kind(), ErrorKind::Protocol);
        assert!(error.to_string().contains("risk-control"));

        let error = validate_pdf_body(b"<html>challenge</html>".to_vec()).unwrap_err();
        assert_eq!(error.kind(), ErrorKind::Protocol);
        assert!(error.to_string().contains("risk-control"));

        let error = validate_pdf_body(b"%PDF-1.7\n".to_vec());
        assert!(error.is_ok());
    }

    #[test]
    fn validates_pdf_urls_against_static_host() {
        assert_eq!(
            normalize_cninfo_pdf_url("finalpage/2026-12-15/1225724977.PDF").unwrap(),
            "https://static.cninfo.com.cn/finalpage/2026-12-15/1225724977.PDF"
        );
        let error = normalize_cninfo_pdf_url("https://evil.example/finalpage/a.PDF").unwrap_err();
        assert_eq!(error.kind(), ErrorKind::InvalidArgument);
        let error = normalize_cninfo_pdf_url("https://static.cninfo.com.cn/../a.PDF").unwrap_err();
        assert_eq!(error.kind(), ErrorKind::InvalidArgument);
        let error = normalize_cninfo_pdf_url("https://static.cninfo.com.cn/a.txt").unwrap_err();
        assert_eq!(error.kind(), ErrorKind::InvalidArgument);
    }

    #[test]
    fn validates_queries_and_dates() {
        let query = CninfoAnnouncementQuery::new("000001", "gssz0000001")
            .with_date_range("2026-12-01", "2026-12-23")
            .with_page_size(30);
        assert_eq!(query.column(), "szse");
        validate_announcement_query(&query).unwrap();
        let error =
            validate_announcement_query(&query.clone().with_date_range("2026-12-23", "2026-12-01"))
                .unwrap_err();
        assert_eq!(error.kind(), ErrorKind::InvalidArgument);
        let error = validate_announcement_query(&query.clone().with_page_size(31)).unwrap_err();
        assert_eq!(error.kind(), ErrorKind::InvalidArgument);
        let error = validate_company_query(&CninfoCompanyQuery::new()).unwrap_err();
        assert_eq!(error.kind(), ErrorKind::InvalidArgument);
    }

    #[test]
    fn client_posts_search_and_announcement_requests_to_local_server() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let server = thread::spawn(move || {
            let mut requests = Vec::new();
            for body in [
                r#"[{"code":"000001","pinyin":"payh","category":"A股","orgId":"gssz0000001","zwjc":"平安银行"}]"#,
                r#"{"totalAnnouncement":1,"totalpages":1,"hasMore":false,"announcements":[{"secCode":"000001","secName":"平安银行","orgId":"gssz0000001","announcementId":"1","announcementTitle":"<em>公告</em>标题","announcementTime":1797264000000,"adjunctUrl":"finalpage/2026-12-15/1.PDF","adjunctSize":12,"adjunctType":"PDF"}]}"#,
            ] {
                let (mut stream, _) = listener.accept().unwrap();
                let mut request = Vec::new();
                let mut buffer = [0_u8; 2048];
                while !request.windows(4).any(|window| window == b"\r\n\r\n") {
                    let read = stream.read(&mut buffer).unwrap();
                    if read == 0 {
                        break;
                    }
                    request.extend_from_slice(&buffer[..read]);
                }
                let headers_end = request
                    .windows(4)
                    .position(|window| window == b"\r\n\r\n")
                    .map(|index| index + 4)
                    .unwrap_or(request.len());
                let content_length = String::from_utf8_lossy(&request[..headers_end])
                    .lines()
                    .find_map(|line| {
                        let (name, value) = line.split_once(':')?;
                        name.eq_ignore_ascii_case("content-length")
                            .then(|| value.trim().parse::<usize>().ok())
                            .flatten()
                    })
                    .unwrap_or(0);
                while request.len() < headers_end + content_length {
                    let read = stream.read(&mut buffer).unwrap();
                    if read == 0 {
                        break;
                    }
                    request.extend_from_slice(&buffer[..read]);
                }
                requests.push(String::from_utf8_lossy(&request).into_owned());
                let response = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                stream.write_all(response.as_bytes()).unwrap();
            }
            requests
        });
        let client = CninfoClient::builder()
            .with_base_url(format!("http://{address}/"))
            .with_static_base_url(format!("http://{address}/"))
            .with_min_interval(Duration::from_millis(1))
            .with_jitter_percent(0)
            .with_max_retries(0)
            .with_timeout(Duration::from_secs(5))
            .build()
            .unwrap();
        let companies = client
            .search_companies(
                &CninfoCompanyQuery::new().with_keyword("000001"),
                &OperationOptions::default(),
            )
            .unwrap();
        assert_eq!(companies.len(), 1);
        assert_eq!(companies[0].org_id, "gssz0000001");
        let page = client
            .query_announcements(
                &CninfoAnnouncementQuery::new("000001", "gssz0000001")
                    .with_date_range("2026-12-01", "2026-12-23")
                    .with_page_size(5),
                &OperationOptions::default(),
            )
            .unwrap();
        assert_eq!(page.items.len(), 1);
        assert_eq!(page.items[0].title, "公告标题");
        let requests = server.join().unwrap();
        assert_eq!(requests.len(), 2);
        let search = &requests[0];
        assert!(search.starts_with("POST /new/information/topSearch/query "));
        assert!(search.contains("keyWord=000001"));
        assert!(search.contains("maxNum=10"));
        assert!(search
            .to_ascii_lowercase()
            .contains("content-type: application/x-www-form-urlencoded"));
        let announcements = &requests[1];
        assert!(announcements.starts_with("POST /new/hisAnnouncement/query "));
        assert!(announcements.contains("stock=000001%2Cgssz0000001"));
        assert!(announcements.contains("column=szse"));
        assert!(announcements.contains("seDate=2026-12-01%7E2026-12-23"));
        assert!(announcements.contains("pageSize=5"));
        client.close().unwrap();
    }

    #[test]
    fn parses_irm_questions_and_company_profile() {
        let questions = r#"{"pageNo":1,"pageSize":20,"total":1,"totalPage":1,"rows":[{"indexId":"q1","stockCode":"000001","companyShortName":"平安银行","mainContent":"<em>问题</em>正文","attachedContent":"公司回复","pubDate":1797469162000,"attachedPubDate":1797582543000}]}"#;
        let page = parse_irm_question_page(questions.as_bytes(), 1, 20).unwrap();
        assert_eq!(page.total, 1);
        assert_eq!(page.items.len(), 1);
        assert_eq!(page.items[0].question_id, "q1");
        assert_eq!(page.items[0].question, "问题正文");
        assert_eq!(page.items[0].answer, "公司回复");
        assert!(page.items[0].answered);
        assert!(page.items[0].source_url.contains("questionId=q1"));

        let company: Value = serde_json::from_str(
            r#"{"statusCode":200,"data":{"shortName":"平安银行","secName":"平安银行","fullname":"平安银行股份有限公司","stockType":"S","webAddress":"https://bank.example"}}"#,
        )
        .unwrap();
        let introduction: Value = serde_json::from_str(
            r#"{"statusCode":200,"data":{"records":[{"basicInformation":[{"orgname":"平安银行股份有限公司","asecname":"平安银行","f032V":"货币金融服务","market":"深交所主板","f011V":"bank.example","f012V":"ir@example.com","f013V":"0755-1","f004V":"深圳","f005V":"深圳福田","f015V":"吸收公众存款","f016V":"银行业务","f017V":"公司简介","f007N":1940591.8,"f010D":"1987-12-22","f006D":"1991-04-03","f042V":"周强","f018V":"谢永林","f003V":"中国平安","f044V":"沪深300"}]}]}}"#,
        )
        .unwrap();
        let profile = parse_company_profile("000001", "gssz0000001", &company, &introduction);
        assert_eq!(profile.name, "平安银行");
        assert_eq!(profile.full_name, "平安银行股份有限公司");
        assert_eq!(profile.industry, "货币金融服务");
        assert_eq!(profile.website, "bank.example");
        assert_eq!(profile.registered_capital, "1940591.8");
        assert_eq!(profile.listed_at, "1991-04-03");
        assert_eq!(profile.company_intro, "公司简介");

        let data: Value = serde_json::from_str(
            r#"{"statusCode":200,"data":{"total":2,"records":[{"enddate":"2026-06-30","f001N":406492}]}}"#,
        )
        .unwrap();
        let page = parse_data_center_page(&data, CninfoDataCenterDataset::StockholderNum).unwrap();
        assert_eq!(page.total, 2);
        assert_eq!(page.records.len(), 1);
    }

    #[test]
    fn client_fetches_irm_questions_profile_and_datacenter() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let responses = [
            r#"{"pageNo":1,"pageSize":20,"total":1,"totalPage":1,"rows":[{"indexId":"q1","stockCode":"000001","companyShortName":"平安银行","mainContent":"问题","attachedContent":"回复","pubDate":1797469162000,"attachedPubDate":1797582543000}]}"#,
            r#"{"statusCode":200,"data":{"shortName":"平安银行","secName":"平安银行","fullname":"平安银行股份有限公司","stockType":"S","webAddress":"https://bank.example"}}"#,
            r#"{"statusCode":200,"data":{"records":[{"basicInformation":[{"orgname":"平安银行股份有限公司","asecname":"平安银行","f032V":"货币金融服务","f017V":"公司简介"}]}]}}"#,
            r#"{"statusCode":200,"data":{"total":1,"records":[{"f002N":2}]}}"#,
            r#"{"statusCode":200,"data":{"total":1,"records":[{"year":[{"enddate":"2025-12-31","f004N":2.07}],"middle":[]}]}}"#,
        ];
        let server = thread::spawn(move || {
            let mut requests = Vec::new();
            for body in responses {
                let (mut stream, _) = listener.accept().unwrap();
                let mut request = Vec::new();
                let mut buffer = [0_u8; 2048];
                while !request.windows(4).any(|window| window == b"\r\n\r\n") {
                    let read = stream.read(&mut buffer).unwrap();
                    if read == 0 {
                        break;
                    }
                    request.extend_from_slice(&buffer[..read]);
                }
                let headers_end = request
                    .windows(4)
                    .position(|window| window == b"\r\n\r\n")
                    .map(|index| index + 4)
                    .unwrap_or(request.len());
                let content_length = String::from_utf8_lossy(&request[..headers_end])
                    .lines()
                    .find_map(|line| {
                        let (name, value) = line.split_once(':')?;
                        name.eq_ignore_ascii_case("content-length")
                            .then(|| value.trim().parse::<usize>().ok())
                            .flatten()
                    })
                    .unwrap_or(0);
                while request.len() < headers_end + content_length {
                    let read = stream.read(&mut buffer).unwrap();
                    if read == 0 {
                        break;
                    }
                    request.extend_from_slice(&buffer[..read]);
                }
                requests.push(String::from_utf8_lossy(&request).into_owned());
                let response = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                stream.write_all(response.as_bytes()).unwrap();
            }
            requests
        });
        let base = format!("http://{address}/");
        let client = CninfoClient::builder()
            .with_base_url(base.clone())
            .with_static_base_url(base.clone())
            .with_irm_base_url(base)
            .with_min_interval(Duration::from_millis(1))
            .with_jitter_percent(0)
            .with_max_retries(0)
            .with_timeout(Duration::from_secs(5))
            .build()
            .unwrap();
        let page = client
            .query_irm_questions(
                &CninfoIrmQuestionQuery::new("000001", "gssz0000001")
                    .with_date_range("2026-09-01", "2026-12-23")
                    .with_keyword("分红")
                    .with_page_size(5),
                &OperationOptions::default(),
            )
            .unwrap();
        assert_eq!(page.items.len(), 1);
        assert_eq!(page.items[0].question, "问题");
        let profile = client
            .fetch_company_profile("000001", "gssz0000001", &OperationOptions::default())
            .unwrap();
        assert_eq!(profile.name, "平安银行");
        assert_eq!(profile.company_intro, "公司简介");
        let data = client
            .fetch_data_center(
                "000001",
                CninfoDataCenterDataset::MainIndicators,
                &OperationOptions::default(),
            )
            .unwrap();
        assert_eq!(data.records.len(), 1);
        let requests = server.join().unwrap();
        assert_eq!(requests.len(), 5);
        assert!(requests[0].starts_with("POST /newircs/company/question?"));
        assert!(requests[0].contains("stockcode=000001"));
        assert!(requests[0].contains("orgId=gssz0000001"));
        assert!(requests[0].contains("keyWord=%E5%88%86%E7%BA%A2"));
        assert!(requests[0].contains("startDay=2026-09-01+00%3A00%3A00"));
        assert!(requests[1].starts_with("POST /newircs/company/company?"));
        assert!(requests[2].starts_with("POST /newircs/dataCenter/getCompanyIntroduction "));
        assert!(requests[2].contains("\"scode\":\"000001\""));
        assert!(requests[3].starts_with("POST /newircs/dataCenter/getCompanyInfo "));
        assert!(requests[4].starts_with("POST /newircs/dataCenter/getMainIndicators "));
        assert!(requests[4].contains("\"sign\":2"));
        client.close().unwrap();
    }

    #[test]
    fn single_sided_date_ranges_are_sent_to_remote_queries() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let server = thread::spawn(move || {
            let mut requests = Vec::new();
            for body in [
                r#"{"totalAnnouncement":0,"totalpages":0,"hasMore":false,"announcements":[]}"#,
                r#"{"pageNo":1,"pageSize":20,"total":0,"totalPage":0,"rows":[]}"#,
            ] {
                let (mut stream, _) = listener.accept().unwrap();
                let mut request = Vec::new();
                let mut buffer = [0_u8; 4096];
                while !request.windows(4).any(|window| window == b"\r\n\r\n") {
                    let read = stream.read(&mut buffer).unwrap();
                    if read == 0 {
                        break;
                    }
                    request.extend_from_slice(&buffer[..read]);
                }
                let headers_end = request
                    .windows(4)
                    .position(|window| window == b"\r\n\r\n")
                    .map(|index| index + 4)
                    .unwrap_or(request.len());
                let content_length = String::from_utf8_lossy(&request[..headers_end])
                    .lines()
                    .find_map(|line| {
                        let (name, value) = line.split_once(':')?;
                        name.eq_ignore_ascii_case("content-length")
                            .then(|| value.trim().parse::<usize>().ok())
                            .flatten()
                    })
                    .unwrap_or(0);
                while request.len() < headers_end + content_length {
                    let read = stream.read(&mut buffer).unwrap();
                    if read == 0 {
                        break;
                    }
                    request.extend_from_slice(&buffer[..read]);
                }
                requests.push(String::from_utf8_lossy(&request).into_owned());
                let response = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                stream.write_all(response.as_bytes()).unwrap();
            }
            requests
        });
        let base = format!("http://{address}/");
        let client = CninfoClient::builder()
            .with_base_url(base.clone())
            .with_static_base_url(base.clone())
            .with_irm_base_url(base)
            .with_min_interval(Duration::from_millis(1))
            .with_jitter_percent(0)
            .with_max_retries(0)
            .with_timeout(Duration::from_secs(5))
            .build()
            .unwrap();
        let from_only = CninfoAnnouncementQuery::new("000001", "gssz0000001")
            .with_date_from("2026-12-01")
            .with_page_size(5);
        assert_eq!(from_only.date_from(), Some("2026-12-01"));
        assert_eq!(from_only.date_to(), None);
        validate_announcement_query(&from_only).unwrap();
        client
            .query_announcements(&from_only, &OperationOptions::default())
            .unwrap();
        let to_only = CninfoIrmQuestionQuery::new("000001", "gssz0000001")
            .with_date_to("2026-12-23")
            .with_page_size(5);
        assert_eq!(to_only.date_from(), None);
        assert_eq!(to_only.date_to(), Some("2026-12-23"));
        validate_irm_question_query(&to_only).unwrap();
        client
            .query_irm_questions(&to_only, &OperationOptions::default())
            .unwrap();
        let requests = server.join().unwrap();
        assert!(requests[0].contains("seDate=2026-12-01%7E&"));
        assert!(requests[1].contains("startDay=&"));
        assert!(requests[1].contains("endDay=2026-12-23+23%3A59%3A59"));
        client.close().unwrap();
    }

    #[test]
    fn builder_rejects_invalid_policy_and_base_urls() {
        let error = CninfoClient::builder()
            .with_min_interval(Duration::ZERO)
            .build()
            .unwrap_err();
        assert_eq!(error.kind(), ErrorKind::InvalidArgument);
        let error = CninfoClient::builder()
            .with_jitter_percent(51)
            .build()
            .unwrap_err();
        assert_eq!(error.kind(), ErrorKind::InvalidArgument);
        let error = CninfoClient::builder()
            .with_base_url("ftp://example.com/")
            .build()
            .unwrap_err();
        assert_eq!(error.kind(), ErrorKind::InvalidArgument);
    }
}
