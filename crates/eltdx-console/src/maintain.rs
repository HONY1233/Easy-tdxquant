//! `eltdx-maintain` — the offline maintenance tool.
//!
//! Separate binary rather than a flag on the console, because the operations
//! here rewrite the database file and the console is a server. A flag can be
//! passed to a running process; a binary that holds an exclusive connection to
//! `VACUUM` cannot be started by accident from a shell that already has the
//! console running.
//!
//! Every mutating command is dry-run unless `--apply` is given, and `--apply`
//! always takes a snapshot first. The failure mode this guards against is not
//! "the command failed" — that is recoverable — it is "the command succeeded and
//! the data is now gone".

use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::{SystemTime, UNIX_EPOCH};

use eltdx_store::compress::DEFAULT_MIN_BYTES;
use eltdx_store::{PageStats, PayloadStats, Store};

const USAGE: &str = "\
eltdx-maintain — 离线维护工具（必须在控制台停止时运行）

用法:
  eltdx-maintain <命令> --db <PATH> [选项]

命令:
  report                     只读体检：体积、页面、压缩覆盖、建议
  verify                     只读校验：integrity_check + 压缩行抽样解压
  compress                   把历史明文载荷压缩（默认只报告，需 --apply）
  decompress                 把已压缩载荷还原为明文（压缩出问题时用）
  vacuum                     整库重写，回收空闲页并切换 auto_vacuum

选项:
  --db <PATH>                数据库文件，必填；无默认值，避免误操作其它库
  --apply                    真正执行；缺省时只报告将要做的事
  --batch <N>                每批处理行数，默认 500
  --min-bytes <N>            小于该字节数的载荷不压缩，默认 {MIN}
  -h, --help                 显示本帮助

退出码:
  0  成功
  1  校验未通过（verify 发现损坏或解压失败）
  2  参数错误

为什么需要它: `auto_vacuum` 的 PRAGMA 在数据库创建后是只读的，
删行不会缩小文件，只有 VACUUM 能重写。载荷压缩后同样需要一次
VACUUM 才能把空间真正还给文件系统。这两件事都要求独占连接。
";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Command {
    Report,
    Verify,
    Compress,
    Decompress,
    Vacuum,
}

impl Command {
    fn parse(value: &str) -> Option<Self> {
        match value {
            "report" => Some(Self::Report),
            "verify" => Some(Self::Verify),
            "compress" => Some(Self::Compress),
            "decompress" => Some(Self::Decompress),
            "vacuum" => Some(Self::Vacuum),
            _ => None,
        }
    }

    /// Whether the command writes to the database.
    fn mutates(self) -> bool {
        !matches!(self, Self::Report | Self::Verify)
    }

    fn name(self) -> &'static str {
        match self {
            Self::Report => "report",
            Self::Verify => "verify",
            Self::Compress => "compress",
            Self::Decompress => "decompress",
            Self::Vacuum => "vacuum",
        }
    }
}

struct Args {
    command: Command,
    db: PathBuf,
    apply: bool,
    batch: i64,
    min_bytes: i64,
}

enum Parsed {
    Help,
    Run(Box<Args>),
}

fn main() -> ExitCode {
    let parsed = match parse(std::env::args().skip(1)) {
        Ok(parsed) => parsed,
        Err(message) => {
            eprintln!("参数错误: {message}\n\n{USAGE}");
            return ExitCode::from(2);
        }
    };
    let args = match parsed {
        Parsed::Help => {
            println!("{USAGE}");
            return ExitCode::SUCCESS;
        }
        Parsed::Run(args) => *args,
    };

    match run(&args) {
        Ok(code) => code,
        Err(message) => {
            eprintln!("失败: {message}");
            ExitCode::FAILURE
        }
    }
}

fn run(args: &Args) -> Result<ExitCode, String> {
    if !args.db.exists() {
        return Err(format!("数据库不存在: {}", args.db.display()));
    }
    // Read-only connection whenever the command will not write. This is what
    // makes "dry-run" a guarantee rather than a promise: a read-write handle
    // checkpoints the WAL on close and rewrites the main file, so merely
    // *opening* it would change the file we were asked to inspect.
    let read_only = !args.command.mutates() || !args.apply;
    let store = if read_only {
        Store::open_readonly(&args.db)
    } else {
        Store::open(&args.db)
    }
    .map_err(|error| format!("打开数据库: {error}"))?;
    let version = store
        .schema_version()
        .map_err(|error| format!("读取 schema 版本: {error}"))?;
    println!("数据库: {}  (schema v{version})", store.path().display());
    if version != eltdx_store::schema::SCHEMA_VERSION {
        return Err(format!(
            "schema v{version} 与当前代码 v{} 不一致：只读模式不会自动迁移，\
             请先用 eltdx-console 打开一次该库以完成迁移",
            eltdx_store::schema::SCHEMA_VERSION
        ));
    }

    // Stated once, before any command runs: an operator who reads only the
    // first line of output still learns whether anything was written.
    if args.command.mutates() {
        if args.apply {
            println!("模式: 执行（写入前会先做快照）");
        } else {
            println!("模式: dry-run（只读连接，物理上不会写入）");
        }
    }

    match args.command {
        Command::Report => report(&store),
        Command::Verify => verify(&store),
        Command::Compress => compress(&store, args),
        Command::Decompress => decompress(&store, args),
        Command::Vacuum => vacuum(&store, args),
    }
}

// --------------------------------------------------------------------- report

fn report(store: &Store) -> Result<ExitCode, String> {
    let pages = store
        .page_stats()
        .map_err(|error| format!("页面统计: {error}"))?;
    print_pages(&pages);

    let payloads = store
        .payload_stats()
        .map_err(|error| format!("载荷统计: {error}"))?;
    print_payloads(&payloads);

    let footprints = store
        .table_footprints()
        .map_err(|error| format!("表占用统计: {error}"))?;
    if footprints.is_empty() {
        println!("\n对象占用: 该 SQLite 未启用 dbstat，无法按表统计");
    } else {
        println!("\n对象占用（前 12，含索引）:");
        println!("  {:>12}  {:<8} {:>10}  name", "bytes", "kind", "pages");
        for item in footprints.iter().take(12) {
            println!(
                "  {:>12}  {:<8} {:>10}  {}",
                human(item.bytes),
                item.kind,
                item.pages,
                item.name
            );
        }
    }

    print_advice(&pages, &payloads);
    Ok(ExitCode::SUCCESS)
}

fn print_pages(pages: &PageStats) {
    println!("\n文件:");
    println!("  大小            {}", human(pages.file_bytes()));
    println!("  page_size       {}", pages.page_size);
    println!("  page_count      {}", pages.page_count);
    println!(
        "  空闲页          {} ({})",
        pages.freelist_count,
        human(pages.reclaimable_bytes())
    );
    println!(
        "  auto_vacuum     {} ({})",
        pages.auto_vacuum,
        match pages.auto_vacuum {
            1 => "full",
            2 => "incremental",
            _ => "none — 删行不会缩小文件，需要 vacuum",
        }
    );
}

fn print_payloads(payloads: &PayloadStats) {
    println!("\n载荷压缩:");
    println!("  总行数          {}", payloads.rows);
    println!("  已压缩          {}", payloads.compressed_rows);
    println!("  待处理          {}", payloads.pending_rows);
    match payloads.ratio() {
        Some(ratio) => {
            println!(
                "  实测压缩比      {ratio:.2}x  ({} -> {})",
                human(payloads.logical_bytes),
                human(payloads.packed_bytes)
            );
        }
        None => println!("  实测压缩比      —（尚无已压缩行）"),
    }
}

fn print_advice(pages: &PageStats, payloads: &PayloadStats) {
    println!("\n建议:");
    let mut any = false;
    if payloads.pending_rows > 0 {
        println!(
            "  · 有 {} 行载荷未压缩，执行: eltdx-maintain compress --apply",
            payloads.pending_rows
        );
        any = true;
    }
    if pages.auto_vacuum == 0 {
        println!("  · auto_vacuum=none，删行不缩文件，执行: eltdx-maintain vacuum --apply");
        any = true;
    }
    if payloads.compressed_rows > 0 && pages.reclaimable_bytes() > 0 {
        println!(
            "  · 有 {} 空闲页（压缩留下的空洞），执行: eltdx-maintain vacuum --apply",
            pages.freelist_count
        );
        any = true;
    }
    if !any {
        println!("  · 无需动作");
    }
}

// --------------------------------------------------------------------- verify

fn verify(store: &Store) -> Result<ExitCode, String> {
    let integrity = store
        .integrity_check()
        .map_err(|error| format!("integrity_check: {error}"))?;
    println!("\n完整性: {integrity}");
    if integrity != "ok" {
        eprintln!("integrity_check 未通过");
        return Ok(ExitCode::FAILURE);
    }

    // Decompress-and-recheck every compressed row. `integrity_check` validates
    // page structure, not whether the bytes in a blob are still the zlib stream
    // this crate wrote — so a compressor bug would pass it silently.
    let payloads = store
        .payload_stats()
        .map_err(|error| format!("载荷统计: {error}"))?;
    if payloads.compressed_rows == 0 {
        println!("压缩行: 0（无需抽样）");
        return Ok(ExitCode::SUCCESS);
    }
    println!("压缩行: {}，逐行解压校验…", payloads.compressed_rows);
    // Reading every row through `get_payload` is the check: it inflates the
    // blob, compares the length against `payload_raw_bytes`, and parses the
    // JSON. Any of those failing returns an error naming the row. Paged by
    // offset so a full-market database does not have to fit in memory twice.
    let mut checked = 0_i64;
    let mut offset = 0_i64;
    let page = 500_i64;
    loop {
        let ids = store
            .compressed_payload_ids(page, offset)
            .map_err(|error| format!("列出压缩行: {error}"))?;
        if ids.is_empty() {
            break;
        }
        for id in &ids {
            store
                .get_payload(*id)
                .map_err(|error| format!("载荷 {id} 解压失败: {error}"))?;
        }
        let count = i64::try_from(ids.len()).unwrap_or(i64::MAX);
        checked += count;
        offset += count;
    }
    println!("解压校验: {checked} 行全部通过");
    Ok(ExitCode::SUCCESS)
}

// ------------------------------------------------------------------- compress

fn compress(store: &Store, args: &Args) -> Result<ExitCode, String> {
    let stats = store
        .payload_stats()
        .map_err(|error| format!("载荷统计: {error}"))?;
    if stats.pending_rows == 0 {
        println!("\n没有待压缩载荷，无需动作");
        return Ok(ExitCode::SUCCESS);
    }
    println!(
        "\n待评估 {} 行（阈值 {} 字节，批大小 {}）",
        stats.pending_rows, args.min_bytes, args.batch
    );
    if !args.apply {
        return Ok(ExitCode::SUCCESS);
    }
    let snapshot = snapshot_path(&args.db, "compress")?;
    store
        .backup_to(&snapshot)
        .map_err(|error| format!("备份到 {}: {error}", snapshot.display()))?;
    println!("快照: {}", snapshot.display());

    let mut total = eltdx_store::CompressProgress::default();
    loop {
        let progress = store
            .compress_payloads(args.batch, args.min_bytes)
            .map_err(|error| format!("压缩批次: {error}"))?;
        if progress.scanned == 0 {
            break;
        }
        total.scanned += progress.scanned;
        total.converted += progress.converted;
        total.skipped += progress.skipped;
        total.bytes_before += progress.bytes_before;
        total.bytes_after += progress.bytes_after;
        println!(
            "  批次: 扫描 {}，压缩 {}，跳过 {}，{} -> {}",
            progress.scanned,
            progress.converted,
            progress.skipped,
            human(progress.bytes_before),
            human(progress.bytes_after)
        );
    }
    println!(
        "\n完成: 扫描 {}，压缩 {}，跳过 {}，{} -> {}（省 {}）",
        total.scanned,
        total.converted,
        total.skipped,
        human(total.bytes_before),
        human(total.bytes_after),
        human(total.bytes_before - total.bytes_after)
    );
    println!("文件尚未缩小：需要执行 vacuum --apply 才会把空间还给文件系统。");
    Ok(ExitCode::SUCCESS)
}

// ----------------------------------------------------------------- decompress

fn decompress(store: &Store, args: &Args) -> Result<ExitCode, String> {
    let stats = store
        .payload_stats()
        .map_err(|error| format!("载荷统计: {error}"))?;
    if stats.compressed_rows == 0 {
        println!("\n没有已压缩载荷，无需动作");
        return Ok(ExitCode::SUCCESS);
    }
    println!("\n已压缩 {} 行，将还原为明文", stats.compressed_rows);
    if !args.apply {
        return Ok(ExitCode::SUCCESS);
    }
    let snapshot = snapshot_path(&args.db, "decompress")?;
    store
        .backup_to(&snapshot)
        .map_err(|error| format!("备份到 {}: {error}", snapshot.display()))?;
    println!("快照: {}", snapshot.display());

    let mut restored = 0_i64;
    loop {
        let count = store
            .decompress_payloads(args.batch)
            .map_err(|error| format!("解压批次: {error}"))?;
        if count == 0 {
            break;
        }
        restored += count;
        println!("  批次: 还原 {count}");
    }
    println!("\n完成: 还原 {restored} 行");
    Ok(ExitCode::SUCCESS)
}

// --------------------------------------------------------------------- vacuum

fn vacuum(store: &Store, args: &Args) -> Result<ExitCode, String> {
    let pages = store
        .page_stats()
        .map_err(|error| format!("页面统计: {error}"))?;
    print_pages(&pages);
    println!(
        "\nVACUUM 需要约 {} 的临时空间（当前文件大小），并会独占数据库。",
        human(pages.file_bytes())
    );
    if !args.apply {
        return Ok(ExitCode::SUCCESS);
    }
    let snapshot = snapshot_path(&args.db, "vacuum")?;
    store
        .backup_to(&snapshot)
        .map_err(|error| format!("备份到 {}: {error}", snapshot.display()))?;
    println!("快照: {}", snapshot.display());

    store
        .full_vacuum()
        .map_err(|error| format!("VACUUM: {error}"))?;
    let after = store
        .page_stats()
        .map_err(|error| format!("VACUUM 后统计: {error}"))?;
    let delta = pages.file_bytes() - after.file_bytes();
    if delta >= 0 {
        println!(
            "\n完成: {} -> {}（回收 {}）",
            human(pages.file_bytes()),
            human(after.file_bytes()),
            human(delta)
        );
    } else {
        // Switching to incremental auto_vacuum costs a little: the new file
        // carries a pointer page per free block. Printing this as a negative
        // "reclaimed" would read like an arithmetic bug.
        println!(
            "\n完成: {} -> {}（增加 {}，auto_vacuum 切换到增量模式带来的页布局开销）",
            human(pages.file_bytes()),
            human(after.file_bytes()),
            human(-delta)
        );
    }
    println!("auto_vacuum: {}", describe_auto_vacuum(after.auto_vacuum));
    Ok(ExitCode::SUCCESS)
}

fn describe_auto_vacuum(mode: i64) -> String {
    match mode {
        1 => "1 (full)".to_owned(),
        2 => "2 (incremental)".to_owned(),
        _ => "0 (none) — 若期望增量回收，需要以 INCREMENTAL 新建库后重新导入".to_owned(),
    }
}

// ---------------------------------------------------------------------- utils

/// A snapshot path that cannot collide with an earlier run.
///
/// Timestamped rather than fixed so a second run before the operator inspects
/// the first does not overwrite the only good copy — the same reasoning as the
/// pre-migration snapshot, with the extra pressure that these commands are
/// usually run twice while the operator is still deciding.
fn snapshot_path(db: &Path, label: &str) -> Result<PathBuf, String> {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|error| format!("系统时间: {error}"))?
        .as_secs();
    let mut name = db.as_os_str().to_owned();
    name.push(format!(".pre-{label}-{stamp}.bak"));
    Ok(PathBuf::from(name))
}

fn human(bytes: i64) -> String {
    const UNITS: [&str; 4] = ["B", "KB", "MB", "GB"];
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{bytes} B")
    } else {
        format!("{value:.1} {}", UNITS[unit])
    }
}

// ---------------------------------------------------------------------- parse

fn parse(mut argv: impl Iterator<Item = String>) -> Result<Parsed, String> {
    let Some(first) = argv.next() else {
        return Err("缺少命令".to_owned());
    };
    if first == "-h" || first == "--help" {
        return Ok(Parsed::Help);
    }
    let command = Command::parse(&first).ok_or_else(|| format!("未知命令: {first}"))?;

    let mut db = None;
    let mut apply = false;
    let mut batch = 500_i64;
    let mut min_bytes = DEFAULT_MIN_BYTES as i64;
    while let Some(arg) = argv.next() {
        match arg.as_str() {
            "--db" => {
                let value = argv.next().ok_or("--db 缺少路径")?;
                db = Some(PathBuf::from(value));
            }
            "--apply" => apply = true,
            "--batch" => {
                let value = argv.next().ok_or("--batch 缺少数值")?;
                batch = value
                    .parse::<i64>()
                    .map_err(|_| format!("--batch 不是整数: {value}"))?
                    .max(1);
            }
            "--min-bytes" => {
                let value = argv.next().ok_or("--min-bytes 缺少数值")?;
                min_bytes = value
                    .parse::<i64>()
                    .map_err(|_| format!("--min-bytes 不是整数: {value}"))?
                    .max(0);
            }
            "-h" | "--help" => return Ok(Parsed::Help),
            other => return Err(format!("未知选项: {other}")),
        }
    }
    let db = db.ok_or_else(|| format!("{} 需要 --db <PATH>", command.name()))?;
    Ok(Parsed::Run(Box::new(Args {
        command,
        db,
        apply,
        batch,
        min_bytes,
    })))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args_of(argv: &[&str]) -> Result<Parsed, String> {
        parse(argv.iter().map(ToString::to_string))
    }

    #[test]
    fn database_path_is_required() {
        // No default path: a default would eventually be run against whatever
        // database happened to be at that path, which is how a maintenance tool
        // destroys the wrong file.
        assert!(args_of(&["report"]).is_err());
        assert!(args_of(&["report", "--db", "/tmp/x.db"]).is_ok());
    }

    #[test]
    fn mutating_commands_are_distinguished_from_read_only_ones() {
        assert!(!Command::Report.mutates());
        assert!(!Command::Verify.mutates());
        assert!(Command::Compress.mutates());
        assert!(Command::Decompress.mutates());
        assert!(Command::Vacuum.mutates());
    }

    #[test]
    fn apply_defaults_to_off() {
        match args_of(&["compress", "--db", "/tmp/x.db"]) {
            Ok(Parsed::Run(args)) => assert!(!args.apply, "mutations must be opt-in"),
            other => panic!("unexpected: {:?}", other.map(|_| "run")),
        }
    }

    #[test]
    fn unknown_command_and_option_are_rejected() {
        assert!(args_of(&["frobnicate", "--db", "/tmp/x.db"]).is_err());
        assert!(args_of(&["report", "--db", "/tmp/x.db", "--force"]).is_err());
    }

    #[test]
    fn human_scales_bytes() {
        assert_eq!(human(512), "512 B");
        assert_eq!(human(2048), "2.0 KB");
        assert_eq!(human(5 * 1024 * 1024), "5.0 MB");
    }
}
