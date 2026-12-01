use rusqlite::{params, params_from_iter, types::Value, Connection};
use serde::Serialize;
use sha2::{Digest, Sha256};
use base64::{engine::general_purpose::STANDARD as BASE64_STANDARD, Engine as _};
use std::collections::{HashMap, HashSet, VecDeque};
use std::env;
use std::fs::File;
use std::io::{ErrorKind, Read};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread;
use std::time::{Duration, Instant};
use tauri::{Emitter, Manager};
use walkdir::WalkDir;

const REGISTER_CANCELLED: &str = "register_cancelled";
const THUMBNAIL_JOB_PROGRESS_EVENT: &str = "thumbnail-job-progress";
const DEFAULT_BG_FAIL_MARKER: &str = "__fail_bg__";
const DB_BUSY_TIMEOUT_MS: u64 = 5_000;
const ARCHIVE_VIRTUAL_DEFAULT_NESTED_DEPTH: usize = 2;
const ARCHIVE_VIRTUAL_MAX_NESTED_DEPTH: usize = 10;
const DB_PATH_OVERRIDE_ENV: &str = "THUMBSCONTAINER_DB_PATH_OVERRIDE";

#[derive(Serialize, Clone)]
struct RegisterResult {
    scanned_files: usize,
    inserted_files: usize,
    updated_paths: usize,
    skipped_files: usize,
    created_containers: usize,
    updated_containers: usize,
    created_group_containers: usize,
    updated_group_containers: usize,
    created_thumbnails: usize,
    updated_thumbnails: usize,
    queued_thumbnail_tasks: usize,
    background_job_id: Option<u64>,
    canceled: bool,
    hashed_bytes: u64,
    discovery_elapsed_ms: u64,
    processing_elapsed_ms: u64,
    postprocess_elapsed_ms: u64,
    total_elapsed_ms: u64,
}

#[derive(Serialize, Clone)]
struct ThumbnailJobProgress {
    job_id: u64,
    folder_path: String,
    total_tasks: usize,
    completed_tasks: usize,
    succeeded_tasks: usize,
    failed_tasks: usize,
    current_item: Option<String>,
    last_error: Option<String>,
    done: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum ThumbnailTaskKind {
    Image,
    Video,
    Archive,
}

#[derive(Clone)]
struct ThumbnailFileTask {
    file_id: i64,
    container_id: i64,
    file_path: String,
    file_hash: String,
    file_size: i64,
    kind: ThumbnailTaskKind,
}

#[derive(Clone)]
enum BackgroundThumbnailTask {
    Generate(ThumbnailFileTask),
    RebuildGroups {
        folder_path: String,
        max_slots: i64,
    },
}

struct ThumbnailJob {
    id: u64,
    folder_path: String,
    tasks: Vec<BackgroundThumbnailTask>,
}

#[derive(Default)]
struct ThumbnailJobQueueInner {
    jobs: Mutex<VecDeque<ThumbnailJob>>,
    worker_running: AtomicBool,
    next_job_id: AtomicU64,
}

#[derive(Clone, Default)]
struct ThumbnailJobQueue {
    inner: Arc<ThumbnailJobQueueInner>,
}

struct RegisterBlockingOutcome {
    result: RegisterResult,
    thumbnail_tasks: Vec<BackgroundThumbnailTask>,
}

#[derive(Clone)]
enum RegisterDiscoveryMode {
    SinglePass,
    DoublePass,
}

impl RegisterDiscoveryMode {
    fn as_str(&self) -> &'static str {
        match self {
            RegisterDiscoveryMode::SinglePass => "single",
            RegisterDiscoveryMode::DoublePass => "double",
        }
    }
}

#[derive(Clone)]
enum UnchangedFileMode {
    HashAlways,
    SkipPathSizeAndModifiedMatch,
}

impl UnchangedFileMode {
    fn as_str(&self) -> &'static str {
        match self {
            UnchangedFileMode::HashAlways => "hash_always",
            UnchangedFileMode::SkipPathSizeAndModifiedMatch => "skip_path_size_modified_match",
        }
    }
}

#[derive(Clone)]
struct RegistrationPerfOptions {
    discovery_mode: RegisterDiscoveryMode,
    hash_chunk_bytes: usize,
    unchanged_file_mode: UnchangedFileMode,
}

impl Default for RegistrationPerfOptions {
    fn default() -> Self {
        Self {
            discovery_mode: RegisterDiscoveryMode::SinglePass,
            hash_chunk_bytes: 1_048_576,
            unchanged_file_mode: UnchangedFileMode::HashAlways,
        }
    }
}

#[derive(Clone)]
struct RegistrationBenchmarkCliOptions {
    paths: Vec<String>,
    runs: usize,
    scenario: String,
    start_delay_seconds: u64,
    output_path: Option<String>,
    db_path: Option<String>,
    perf_options: RegistrationPerfOptions,
    preset: String,
}

#[derive(Serialize)]
struct RegistrationBenchmarkCliRunResult {
    scenario: String,
    folder_path: String,
    run_index: usize,
    discovery_mode: String,
    hash_chunk_kib: u64,
    unchanged_file_mode: String,
    wall_elapsed_ms: u64,
    result: RegisterResult,
}

#[derive(Serialize)]
struct RegistrationBenchmarkCliSummary {
    preset: String,
    discovery_mode: String,
    hash_chunk_kib: u64,
    unchanged_file_mode: String,
    runs_per_path: usize,
    start_delay_seconds: u64,
    db_path: Option<String>,
    measurements: Vec<RegistrationBenchmarkCliRunResult>,
}

#[derive(Serialize)]
struct RegistrationBenchmarkRecord {
    id: i64,
    folder_path: String,
    scanned_files: i64,
    inserted_files: i64,
    updated_paths: i64,
    skipped_files: i64,
    hashed_bytes: i64,
    discovery_elapsed_ms: i64,
    processing_elapsed_ms: i64,
    postprocess_elapsed_ms: i64,
    total_elapsed_ms: i64,
    created_at: String,
}

struct FileSourceCreatedAt {
    unix_ms: Option<i64>,
    source: &'static str,
}

#[derive(Clone)]
struct ExistingFileHint {
    size: i64,
    source_modified_unix_ms: Option<i64>,
}

#[derive(Serialize)]
struct FileRecord {
    id: i64,
    path: String,
    filename: String,
    hash: String,
    size: i64,
    created_at: String,
    source_created_unix_ms: Option<i64>,
    thumbnail_path: Option<String>,
    thumbnail_data_url: Option<String>,
}

#[derive(Serialize)]
struct FileClassification {
    tags: Vec<String>,
    rating: Option<i64>,
}

#[derive(Serialize)]
struct DuplicateFileRecord {
    id: i64,
    path: String,
    filename: String,
    hash: String,
    size: i64,
    created_at: String,
    source_created_unix_ms: Option<i64>,
    thumbnail_path: Option<String>,
    thumbnail_data_url: Option<String>,
    tags: Vec<String>,
    rating: Option<i64>,
}

#[derive(Serialize)]
struct DuplicateGroupRecord {
    hash: String,
    size: i64,
    file_count: i64,
    files: Vec<DuplicateFileRecord>,
}

#[derive(Serialize)]
struct DuplicateActionResult {
    file_id: i64,
    previous_path: String,
    current_path: String,
    action: String,
}

#[derive(Serialize)]
struct QuarantinedDuplicateRecord {
    file_id: i64,
    filename: String,
    hash: String,
    size: i64,
    original_path: String,
    quarantine_path: String,
    quarantined_at: String,
    thumbnail_data_url: Option<String>,
}

#[derive(Serialize)]
struct BulkPurgeResult {
    requested: usize,
    purged: usize,
    failed: usize,
    failures: Vec<String>,
}

#[derive(Serialize)]
struct DuplicateOverview {
    total_files: i64,
    duplicate_groups: i64,
    duplicate_files: i64,
    quarantined_files: i64,
}

#[derive(Serialize)]
struct ContainerRecord {
    id: i64,
    container_type: String,
    display_name: String,
    source_path: String,
    updated_at: String,
    child_count: i64,
    include_children_in_search: Option<bool>,
}

#[derive(Serialize)]
struct ContainerChildRecord {
    id: i64,
    container_type: String,
    display_name: String,
    source_path: String,
    updated_at: String,
    child_count: i64,
    include_children_in_search: Option<bool>,
}

#[derive(Serialize)]
struct CombinedContainerDetail {
    container_id: i64,
    display_name: String,
    include_children_in_search: bool,
    child_container_ids: Vec<i64>,
}

#[derive(Serialize)]
struct ContainerThumbnailRecord {
    slot_index: i64,
    thumbnail_path: String,
    thumbnail_data_url: Option<String>,
}

#[derive(Serialize)]
struct ArchiveBackfillResult {
    container_id: i64,
    generated_slots: usize,
    updated_slots: usize,
    updated_file_thumbnail: bool,
    skipped_reason: Option<String>,
}

#[derive(Serialize)]
struct ThumbnailMaintenanceResult {
    dry_run: bool,
    referenced_thumbnail_files: usize,
    missing_file_thumbnail_records: usize,
    missing_container_thumbnail_records: usize,
    orphaned_cache_files: usize,
    stale_archive_extract_dirs: usize,
    removed_file_thumbnail_records: usize,
    removed_container_thumbnail_records: usize,
    removed_orphaned_cache_files: usize,
    removed_archive_extract_dirs: usize,
}

#[derive(Serialize)]
struct StaleReferenceRepairSummary {
    stale_files_removed: usize,
    stale_quarantine_entries_removed: usize,
    stale_thumbnails_removed: usize,
    orphaned_container_records_removed: usize,
}

struct ContainerUpsertOutcome {
    created: bool,
    container_id: i64,
}

struct GroupRebuildResult {
    created: usize,
    updated: usize,
}

#[derive(Clone)]
struct ArchiveVirtualMediaEntry {
    relative_path: String,
    media_kind: &'static str,
    source_path: PathBuf,
}

#[derive(Default)]
struct ArchiveVirtualTreeNode {
    name: String,
    children: Vec<ArchiveVirtualTreeNode>,
    has_image_files: bool,
    has_video_files: bool,
}

impl ArchiveVirtualTreeNode {
    fn new(name: String) -> Self {
        Self {
            name,
            children: Vec::new(),
            has_image_files: false,
            has_video_files: false,
        }
    }
}

struct ArchiveVirtualPersistNode {
    virtual_path: String,
    parent_virtual_path: Option<String>,
    node_kind: &'static str,
    media_kind: Option<&'static str>,
    depth: i64,
}

#[derive(Serialize, Clone)]
struct RegisterProgress {
    folder_path: String,
    total_files: usize,
    scanned_files: usize,
    inserted_files: usize,
    updated_paths: usize,
    skipped_files: usize,
    current_file_path: Option<String>,
    current_file_size_bytes: u64,
    current_file_processed_bytes: u64,
    canceled: bool,
    done: bool,
}

#[derive(Default)]
struct RegisterControl {
    cancel_flag: Mutex<Option<Arc<AtomicBool>>>,
}

fn parse_registration_benchmark_cli_args(
    args: &[String],
) -> Result<Option<RegistrationBenchmarkCliOptions>, String> {
    if !args.iter().any(|arg| arg == "--register-benchmark") {
        return Ok(None);
    }

    let mut options = RegistrationBenchmarkCliOptions {
        paths: Vec::new(),
        runs: 1,
        scenario: "auto".to_string(),
        start_delay_seconds: 0,
        output_path: None,
        db_path: None,
        perf_options: RegistrationPerfOptions::default(),
        preset: "with".to_string(),
    };

    let mut idx = 1usize;
    while idx < args.len() {
        match args[idx].as_str() {
            "--register-benchmark" => {}
            "--bench-path" => {
                idx += 1;
                let Some(path) = args.get(idx) else {
                    return Err("--bench-path requires a value".to_string());
                };
                options.paths.push(path.to_string());
            }
            "--bench-runs" => {
                idx += 1;
                let Some(value) = args.get(idx) else {
                    return Err("--bench-runs requires a value".to_string());
                };
                let parsed = value
                    .parse::<usize>()
                    .map_err(|_| format!("invalid --bench-runs value: {value}"))?;
                if parsed == 0 {
                    return Err("--bench-runs must be >= 1".to_string());
                }
                options.runs = parsed;
            }
            "--bench-scenario" => {
                idx += 1;
                let Some(value) = args.get(idx) else {
                    return Err("--bench-scenario requires a value".to_string());
                };
                options.scenario = value.to_string();
            }
            "--bench-start-delay-seconds" => {
                idx += 1;
                let Some(value) = args.get(idx) else {
                    return Err("--bench-start-delay-seconds requires a value".to_string());
                };
                options.start_delay_seconds = value
                    .parse::<u64>()
                    .map_err(|_| format!("invalid --bench-start-delay-seconds value: {value}"))?;
            }
            "--bench-db-path" => {
                idx += 1;
                let Some(value) = args.get(idx) else {
                    return Err("--bench-db-path requires a value".to_string());
                };
                options.db_path = Some(value.to_string());
            }
            "--bench-output" => {
                idx += 1;
                let Some(value) = args.get(idx) else {
                    return Err("--bench-output requires a value".to_string());
                };
                options.output_path = Some(value.to_string());
            }
            "--bench-preset" => {
                idx += 1;
                let Some(value) = args.get(idx) else {
                    return Err("--bench-preset requires a value ('with' or 'without')".to_string());
                };

                match value.as_str() {
                    "with" => {
                        options.perf_options.discovery_mode = RegisterDiscoveryMode::SinglePass;
                        options.perf_options.hash_chunk_bytes = 1_048_576;
                        options.perf_options.unchanged_file_mode =
                            UnchangedFileMode::SkipPathSizeAndModifiedMatch;
                        options.preset = "with".to_string();
                    }
                    "without" => {
                        options.perf_options.discovery_mode = RegisterDiscoveryMode::DoublePass;
                        options.perf_options.hash_chunk_bytes = 8 * 1024;
                        options.perf_options.unchanged_file_mode = UnchangedFileMode::HashAlways;
                        options.preset = "without".to_string();
                    }
                    _ => {
                        return Err(format!(
                            "invalid --bench-preset value: {value} (use 'with' or 'without')"
                        ));
                    }
                }
            }
            "--bench-discovery-mode" => {
                idx += 1;
                let Some(value) = args.get(idx) else {
                    return Err("--bench-discovery-mode requires a value ('single' or 'double')".to_string());
                };

                options.perf_options.discovery_mode = match value.as_str() {
                    "single" => RegisterDiscoveryMode::SinglePass,
                    "double" => RegisterDiscoveryMode::DoublePass,
                    _ => {
                        return Err(format!(
                            "invalid --bench-discovery-mode value: {value} (use 'single' or 'double')"
                        ));
                    }
                };
            }
            "--bench-hash-chunk-kib" => {
                idx += 1;
                let Some(value) = args.get(idx) else {
                    return Err("--bench-hash-chunk-kib requires a value".to_string());
                };
                let kib = value
                    .parse::<usize>()
                    .map_err(|_| format!("invalid --bench-hash-chunk-kib value: {value}"))?;
                if kib == 0 {
                    return Err("--bench-hash-chunk-kib must be >= 1".to_string());
                }
                options.perf_options.hash_chunk_bytes = kib.saturating_mul(1024);
            }
            "--bench-unchanged-file-mode" => {
                idx += 1;
                let Some(value) = args.get(idx) else {
                    return Err(
                        "--bench-unchanged-file-mode requires a value ('hash-always' or 'skip-path-size-modified')"
                            .to_string(),
                    );
                };

                options.perf_options.unchanged_file_mode = match value.as_str() {
                    "hash-always" => UnchangedFileMode::HashAlways,
                    "skip-path-size-modified" => UnchangedFileMode::SkipPathSizeAndModifiedMatch,
                    _ => {
                        return Err(format!(
                            "invalid --bench-unchanged-file-mode value: {value} (use 'hash-always' or 'skip-path-size-modified')"
                        ));
                    }
                };
            }
            _ => {}
        }

        idx += 1;
    }

    if options.paths.is_empty() {
        return Err("--register-benchmark requires one or more --bench-path values".to_string());
    }

    Ok(Some(options))
}

fn configure_db_connection(conn: &Connection) -> Result<(), String> {
    conn.busy_timeout(Duration::from_millis(DB_BUSY_TIMEOUT_MS))
        .map_err(|e| format!("failed to configure db busy_timeout: {e}"))?;
    conn.execute("PRAGMA foreign_keys = ON", [])
        .map_err(|e| format!("failed to enable foreign keys: {e}"))?;
    let _mode: String = conn
        .query_row("PRAGMA journal_mode = WAL", [], |row| row.get(0))
        .map_err(|e| format!("failed to enable WAL journal mode: {e}"))?;
    Ok(())
}

fn open_db(app: &tauri::AppHandle) -> Result<Connection, String> {
    let db_path = if let Ok(override_path) = env::var(DB_PATH_OVERRIDE_ENV) {
        let trimmed = override_path.trim();
        if trimmed.is_empty() {
            return Err(format!("{DB_PATH_OVERRIDE_ENV} is set but empty"));
        }
        PathBuf::from(trimmed)
    } else {
        let app_data = app
            .path()
            .app_data_dir()
            .map_err(|e| format!("failed to resolve app data dir: {e}"))?;

        std::fs::create_dir_all(&app_data)
            .map_err(|e| format!("failed to create app data dir {:?}: {e}", app_data))?;

        app_data.join("thumbscontainer.db")
    };

    if let Some(parent) = db_path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("failed to create db parent dir {:?}: {e}", parent))?;
    }

    let conn = Connection::open(db_path).map_err(|e| format!("failed to open db: {e}"))?;
    configure_db_connection(&conn)?;
    Ok(conn)
}

#[tauri::command]
fn init_database(app: tauri::AppHandle) -> Result<String, String> {
    let conn = open_db(&app)?;
    conn.execute("PRAGMA foreign_keys = ON", [])
        .map_err(|e| format!("failed to enable foreign keys: {e}"))?;

    conn.execute_batch(
        "
        CREATE TABLE IF NOT EXISTS files (
          id INTEGER PRIMARY KEY,
          hash TEXT NOT NULL,
          size INTEGER NOT NULL,
          path TEXT NOT NULL UNIQUE,
          filename TEXT NOT NULL,
          source_created_unix_ms INTEGER,
          source_created_source TEXT NOT NULL DEFAULT 'unknown',
          source_modified_unix_ms INTEGER,
          created_at TEXT NOT NULL DEFAULT (datetime('now')),
          updated_at TEXT NOT NULL DEFAULT (datetime('now'))
        );

        CREATE INDEX IF NOT EXISTS idx_files_hash_size ON files(hash, size);
        CREATE INDEX IF NOT EXISTS idx_files_updated_at ON files(updated_at, id);

                CREATE TABLE IF NOT EXISTS duplicate_quarantine_history (
                    id INTEGER PRIMARY KEY,
                    file_id INTEGER NOT NULL,
                    original_path TEXT NOT NULL,
                    quarantine_path TEXT NOT NULL,
                    quarantined_at TEXT NOT NULL DEFAULT (datetime('now')),
                    restored_at TEXT,
                    purged_at TEXT
                );

                CREATE INDEX IF NOT EXISTS idx_duplicate_quarantine_history_file_id
                    ON duplicate_quarantine_history(file_id);
                CREATE INDEX IF NOT EXISTS idx_duplicate_quarantine_history_active_id
                    ON duplicate_quarantine_history(id DESC)
                    WHERE restored_at IS NULL AND purged_at IS NULL;

                CREATE TABLE IF NOT EXISTS containers (
                    id INTEGER PRIMARY KEY,
                    container_type TEXT NOT NULL,
                    display_name TEXT NOT NULL,
                    source_path TEXT NOT NULL,
                    source_created_unix_ms INTEGER,
                    created_at TEXT NOT NULL DEFAULT (datetime('now')),
                    updated_at TEXT NOT NULL DEFAULT (datetime('now'))
                );

                CREATE TABLE IF NOT EXISTS file_containers (
                    file_id INTEGER PRIMARY KEY,
                    container_id INTEGER NOT NULL,
                    FOREIGN KEY (file_id) REFERENCES files(id) ON DELETE CASCADE,
                    FOREIGN KEY (container_id) REFERENCES containers(id) ON DELETE CASCADE
                );

                CREATE INDEX IF NOT EXISTS idx_containers_updated_at ON containers(updated_at);
                CREATE INDEX IF NOT EXISTS idx_containers_type_updated_at ON containers(container_type, updated_at, id);
                CREATE UNIQUE INDEX IF NOT EXISTS idx_containers_type_source
                    ON containers(container_type, source_path);
                CREATE INDEX IF NOT EXISTS idx_file_containers_container_id ON file_containers(container_id);

                CREATE TABLE IF NOT EXISTS container_children (
                    parent_container_id INTEGER NOT NULL,
                    child_container_id INTEGER NOT NULL,
                    created_at TEXT NOT NULL DEFAULT (datetime('now')),
                    PRIMARY KEY (parent_container_id, child_container_id),
                    FOREIGN KEY (parent_container_id) REFERENCES containers(id) ON DELETE CASCADE,
                    FOREIGN KEY (child_container_id) REFERENCES containers(id) ON DELETE CASCADE
                );

                CREATE INDEX IF NOT EXISTS idx_container_children_parent ON container_children(parent_container_id);
                CREATE INDEX IF NOT EXISTS idx_container_children_child ON container_children(child_container_id);

                CREATE TABLE IF NOT EXISTS tags (
                    id INTEGER PRIMARY KEY,
                    name TEXT NOT NULL UNIQUE,
                    created_at TEXT NOT NULL DEFAULT (datetime('now'))
                );
                CREATE INDEX IF NOT EXISTS idx_tags_name_nocase ON tags(name COLLATE NOCASE);

                CREATE TABLE IF NOT EXISTS file_tags (
                    file_id INTEGER NOT NULL,
                    tag_id INTEGER NOT NULL,
                    created_at TEXT NOT NULL DEFAULT (datetime('now')),
                    PRIMARY KEY (file_id, tag_id),
                    FOREIGN KEY (file_id) REFERENCES files(id) ON DELETE CASCADE,
                    FOREIGN KEY (tag_id) REFERENCES tags(id) ON DELETE CASCADE
                );

                CREATE TABLE IF NOT EXISTS file_ratings (
                    file_id INTEGER PRIMARY KEY,
                    rating INTEGER NOT NULL CHECK (rating >= 1 AND rating <= 5),
                    updated_at TEXT NOT NULL DEFAULT (datetime('now')),
                    FOREIGN KEY (file_id) REFERENCES files(id) ON DELETE CASCADE
                );

                CREATE INDEX IF NOT EXISTS idx_file_tags_file_id ON file_tags(file_id);
                CREATE INDEX IF NOT EXISTS idx_file_tags_tag_id ON file_tags(tag_id);
                CREATE INDEX IF NOT EXISTS idx_file_tags_tag_id_file_id ON file_tags(tag_id, file_id);
                CREATE INDEX IF NOT EXISTS idx_file_ratings_rating ON file_ratings(rating);
                CREATE INDEX IF NOT EXISTS idx_file_ratings_rating_file_id ON file_ratings(rating, file_id);

                CREATE TABLE IF NOT EXISTS thumbnails (
                    file_id INTEGER PRIMARY KEY,
                    thumbnail_path TEXT NOT NULL,
                    created_at TEXT NOT NULL DEFAULT (datetime('now')),
                    updated_at TEXT NOT NULL DEFAULT (datetime('now')),
                    FOREIGN KEY (file_id) REFERENCES files(id) ON DELETE CASCADE
                );

                CREATE INDEX IF NOT EXISTS idx_thumbnails_updated_at ON thumbnails(updated_at);

                CREATE TABLE IF NOT EXISTS container_thumbnails (
                    container_id INTEGER NOT NULL,
                    slot_index INTEGER NOT NULL,
                    thumbnail_path TEXT NOT NULL,
                    created_at TEXT NOT NULL DEFAULT (datetime('now')),
                    updated_at TEXT NOT NULL DEFAULT (datetime('now')),
                    PRIMARY KEY (container_id, slot_index),
                    FOREIGN KEY (container_id) REFERENCES containers(id) ON DELETE CASCADE
                );

                CREATE INDEX IF NOT EXISTS idx_container_thumbnails_container_id
                    ON container_thumbnails(container_id);
        ",
    )
    .map_err(|e| format!("failed to create schema: {e}"))?;

    ensure_app_settings_schema(&conn)?;
    ensure_registration_benchmark_schema(&conn)?;
    ensure_archive_virtual_container_meta_schema(&conn)?;
    ensure_combined_container_meta_schema(&conn)?;
    ensure_creation_datetime_schema(&conn)?;

    Ok("database ready".to_string())
}

fn ensure_app_settings_schema(conn: &Connection) -> Result<(), String> {
    conn.execute_batch(
        "
        CREATE TABLE IF NOT EXISTS app_settings (
            key TEXT PRIMARY KEY,
            value TEXT NOT NULL,
            updated_at TEXT NOT NULL DEFAULT (datetime('now'))
        );
        CREATE INDEX IF NOT EXISTS idx_app_settings_updated_at ON app_settings(updated_at);
        ",
    )
    .map_err(|e| format!("failed to create app settings table: {e}"))?;

    Ok(())
}

fn ensure_registration_benchmark_schema(conn: &Connection) -> Result<(), String> {
    conn.execute_batch(
        "
        CREATE TABLE IF NOT EXISTS registration_benchmark_runs (
            id INTEGER PRIMARY KEY,
            folder_path TEXT NOT NULL,
            scanned_files INTEGER NOT NULL,
            inserted_files INTEGER NOT NULL,
            updated_paths INTEGER NOT NULL,
            skipped_files INTEGER NOT NULL,
            hashed_bytes INTEGER NOT NULL,
            discovery_elapsed_ms INTEGER NOT NULL,
            processing_elapsed_ms INTEGER NOT NULL,
            postprocess_elapsed_ms INTEGER NOT NULL,
            total_elapsed_ms INTEGER NOT NULL,
            created_at TEXT NOT NULL DEFAULT (datetime('now'))
        );
        CREATE INDEX IF NOT EXISTS idx_registration_benchmark_created_at
            ON registration_benchmark_runs(created_at);
        ",
    )
    .map_err(|e| format!("failed to create registration benchmark schema: {e}"))?;

    Ok(())
}

fn ensure_creation_datetime_schema(conn: &Connection) -> Result<(), String> {
    let mut file_columns = HashSet::new();
    let mut file_stmt = conn
        .prepare("PRAGMA table_info(files)")
        .map_err(|e| format!("failed to inspect files table columns: {e}"))?;
    let file_rows = file_stmt
        .query_map([], |row| row.get::<_, String>(1))
        .map_err(|e| format!("failed to read files table columns: {e}"))?;
    for row in file_rows {
        file_columns.insert(row.map_err(|e| format!("failed to map files column: {e}"))?);
    }

    if !file_columns.contains("source_created_unix_ms") {
        conn.execute("ALTER TABLE files ADD COLUMN source_created_unix_ms INTEGER", [])
            .map_err(|e| format!("failed to add source_created_unix_ms to files: {e}"))?;
    }

    if !file_columns.contains("source_created_source") {
        conn.execute(
            "ALTER TABLE files ADD COLUMN source_created_source TEXT NOT NULL DEFAULT 'unknown'",
            [],
        )
        .map_err(|e| format!("failed to add source_created_source to files: {e}"))?;
    }
    if !file_columns.contains("source_modified_unix_ms") {
        conn.execute("ALTER TABLE files ADD COLUMN source_modified_unix_ms INTEGER", [])
            .map_err(|e| format!("failed to add source_modified_unix_ms to files: {e}"))?;
    }

    conn.execute(
        "CREATE INDEX IF NOT EXISTS idx_files_source_created_unix_ms ON files(source_created_unix_ms)",
        [],
    )
    .map_err(|e| format!("failed to create files source datetime index: {e}"))?;
    conn.execute(
        "CREATE INDEX IF NOT EXISTS idx_files_source_modified_unix_ms ON files(source_modified_unix_ms)",
        [],
    )
    .map_err(|e| format!("failed to create files source modified datetime index: {e}"))?;

    let mut container_columns = HashSet::new();
    let mut container_stmt = conn
        .prepare("PRAGMA table_info(containers)")
        .map_err(|e| format!("failed to inspect containers table columns: {e}"))?;
    let container_rows = container_stmt
        .query_map([], |row| row.get::<_, String>(1))
        .map_err(|e| format!("failed to read containers table columns: {e}"))?;
    for row in container_rows {
        container_columns
            .insert(row.map_err(|e| format!("failed to map containers column: {e}"))?);
    }

    if !container_columns.contains("source_created_unix_ms") {
        conn.execute(
            "ALTER TABLE containers ADD COLUMN source_created_unix_ms INTEGER",
            [],
        )
        .map_err(|e| format!("failed to add source_created_unix_ms to containers: {e}"))?;
    }

    conn.execute(
        "CREATE INDEX IF NOT EXISTS idx_containers_source_created_unix_ms ON containers(source_created_unix_ms)",
        [],
    )
    .map_err(|e| format!("failed to create containers source datetime index: {e}"))?;

    Ok(())
}

fn archive_traversal_depth_for_connection(conn: &Connection) -> Result<usize, String> {
    let stored = conn
        .query_row(
            "SELECT value FROM app_settings WHERE key = 'archive_virtual_nested_depth' LIMIT 1",
            [],
            |row| row.get::<_, String>(0),
        )
        .unwrap_or_else(|_| ARCHIVE_VIRTUAL_DEFAULT_NESTED_DEPTH.to_string());

    let parsed = stored
        .trim()
        .parse::<usize>()
        .unwrap_or(ARCHIVE_VIRTUAL_DEFAULT_NESTED_DEPTH);

    Ok(parsed.min(ARCHIVE_VIRTUAL_MAX_NESTED_DEPTH))
}

fn set_archive_traversal_depth_for_connection(
    conn: &Connection,
    requested: usize,
) -> Result<usize, String> {
    let depth = requested.min(ARCHIVE_VIRTUAL_MAX_NESTED_DEPTH).max(0);

    conn.execute(
        "
        INSERT INTO app_settings(key, value, updated_at)
        VALUES ('archive_virtual_nested_depth', ?, datetime('now'))
        ON CONFLICT(key) DO UPDATE SET
            value = excluded.value,
            updated_at = datetime('now')
        ",
        params![depth.to_string()],
    )
    .map_err(|e| format!("failed to persist archive traversal depth: {e}"))?;

    Ok(depth)
}

fn ensure_archive_virtual_container_meta_schema(conn: &Connection) -> Result<(), String> {
    // Check existing columns before CREATE TABLE IF NOT EXISTS so we can detect
    // a legacy table whose PRIMARY KEY column name differs from the current schema.
    let mut pre_stmt = conn
        .prepare("PRAGMA table_info(archive_virtual_container_meta)")
        .map_err(|e| format!("failed to inspect archive virtual metadata table: {e}"))?;
    let pre_rows = pre_stmt
        .query_map([], |row| row.get::<_, String>(1))
        .map_err(|e| format!("failed to read archive virtual metadata columns: {e}"))?;
    let mut pre_columns: HashSet<String> = HashSet::new();
    for row in pre_rows {
        pre_columns.insert(
            row.map_err(|e| format!("failed to map archive virtual metadata column: {e}"))?,
        );
    }

    // Legacy table exists but uses a different primary key — drop and recreate.
    if !pre_columns.is_empty() && !pre_columns.contains("virtual_container_id") {
        conn.execute_batch(
            "DROP TABLE IF EXISTS archive_virtual_container_meta;",
        )
        .map_err(|e| format!("failed to drop legacy archive virtual metadata table: {e}"))?;
        pre_columns.clear();
    }

    conn.execute_batch(
        "
        CREATE TABLE IF NOT EXISTS archive_virtual_container_meta (
            virtual_container_id INTEGER PRIMARY KEY,
            archive_container_id INTEGER NOT NULL,
            parent_virtual_container_id INTEGER,
            virtual_path TEXT NOT NULL,
            node_kind TEXT NOT NULL,
            media_kind TEXT,
            depth INTEGER NOT NULL,
            created_at TEXT NOT NULL DEFAULT (datetime('now')),
            updated_at TEXT NOT NULL DEFAULT (datetime('now')),
            FOREIGN KEY (virtual_container_id) REFERENCES containers(id) ON DELETE CASCADE,
            FOREIGN KEY (archive_container_id) REFERENCES containers(id) ON DELETE CASCADE,
            FOREIGN KEY (parent_virtual_container_id) REFERENCES containers(id) ON DELETE CASCADE
        );
        ",
    )
    .map_err(|e| format!("failed to create archive virtual metadata table: {e}"))?;

    let mut columns_stmt = conn
        .prepare("PRAGMA table_info(archive_virtual_container_meta)")
        .map_err(|e| format!("failed to inspect archive virtual metadata columns: {e}"))?;
    let columns_rows = columns_stmt
        .query_map([], |row| row.get::<_, String>(1))
        .map_err(|e| format!("failed to read archive virtual metadata columns: {e}"))?;

    let mut columns: HashSet<String> = HashSet::new();
    for row in columns_rows {
        columns.insert(
            row.map_err(|e| format!("failed to map archive virtual metadata column: {e}"))?,
        );
    }

    if !columns.contains("archive_container_id") {
        conn.execute(
            "ALTER TABLE archive_virtual_container_meta ADD COLUMN archive_container_id INTEGER",
            [],
        )
        .map_err(|e| {
            format!(
                "failed to add archive_container_id to archive virtual metadata table: {e}"
            )
        })?;
    }
    if !columns.contains("virtual_path") {
        conn.execute(
            "ALTER TABLE archive_virtual_container_meta ADD COLUMN virtual_path TEXT NOT NULL DEFAULT ''",
            [],
        )
        .map_err(|e| {
            format!(
                "failed to add virtual_path to archive virtual metadata table: {e}"
            )
        })?;
    }
    if !columns.contains("parent_virtual_container_id") {
        conn.execute(
            "ALTER TABLE archive_virtual_container_meta ADD COLUMN parent_virtual_container_id INTEGER",
            [],
        )
        .map_err(|e| {
            format!(
                "failed to add parent_virtual_container_id to archive virtual metadata table: {e}"
            )
        })?;
    }
    if !columns.contains("node_kind") {
        conn.execute(
            "ALTER TABLE archive_virtual_container_meta ADD COLUMN node_kind TEXT NOT NULL DEFAULT 'path'",
            [],
        )
        .map_err(|e| format!("failed to add node_kind to archive virtual metadata table: {e}"))?;
    }
    if !columns.contains("media_kind") {
        conn.execute(
            "ALTER TABLE archive_virtual_container_meta ADD COLUMN media_kind TEXT",
            [],
        )
        .map_err(|e| format!("failed to add media_kind to archive virtual metadata table: {e}"))?;
    }
    if !columns.contains("depth") {
        conn.execute(
            "ALTER TABLE archive_virtual_container_meta ADD COLUMN depth INTEGER NOT NULL DEFAULT 0",
            [],
        )
        .map_err(|e| format!("failed to add depth to archive virtual metadata table: {e}"))?;
    }
    if !columns.contains("created_at") {
        conn.execute(
            "ALTER TABLE archive_virtual_container_meta ADD COLUMN created_at TEXT NOT NULL DEFAULT (datetime('now'))",
            [],
        )
        .map_err(|e| format!("failed to add created_at to archive virtual metadata table: {e}"))?;
    }
    if !columns.contains("updated_at") {
        conn.execute(
            "ALTER TABLE archive_virtual_container_meta ADD COLUMN updated_at TEXT NOT NULL DEFAULT (datetime('now'))",
            [],
        )
        .map_err(|e| format!("failed to add updated_at to archive virtual metadata table: {e}"))?;
    }

    conn.execute_batch(
        "
        CREATE INDEX IF NOT EXISTS idx_archive_virtual_meta_archive_id
            ON archive_virtual_container_meta(archive_container_id);
        CREATE INDEX IF NOT EXISTS idx_archive_virtual_meta_parent_id
            ON archive_virtual_container_meta(parent_virtual_container_id);
        CREATE INDEX IF NOT EXISTS idx_archive_virtual_meta_virtual_path
            ON archive_virtual_container_meta(virtual_path);
        ",
    )
    .map_err(|e| format!("failed to create archive virtual metadata indexes: {e}"))?;

    Ok(())
}

fn ensure_combined_container_meta_schema(conn: &Connection) -> Result<(), String> {
    conn.execute_batch(
        "
        CREATE TABLE IF NOT EXISTS combined_container_meta (
            container_id INTEGER PRIMARY KEY,
            include_children_in_search INTEGER NOT NULL DEFAULT 1,
            created_at TEXT NOT NULL DEFAULT (datetime('now')),
            updated_at TEXT NOT NULL DEFAULT (datetime('now')),
            FOREIGN KEY (container_id) REFERENCES containers(id) ON DELETE CASCADE
        );

        CREATE INDEX IF NOT EXISTS idx_combined_container_meta_include_children
            ON combined_container_meta(include_children_in_search);
        ",
    )
    .map_err(|e| format!("failed to create combined container metadata schema: {e}"))?;

    Ok(())
}

fn detect_container_type(filename: &str) -> String {
    let lower = filename.to_lowercase();
    let extension = lower.rsplit('.').next().unwrap_or_default();

    if is_video_extension(extension) {
        return "video".to_string();
    }
    if is_image_extension(extension) {
        return "image".to_string();
    }
    if is_archive_container_extension(extension) {
        return "archive".to_string();
    }

    "other".to_string()
}

fn detect_thumbnailable_kind(filename: &str) -> Option<&'static str> {
    let lower = filename.to_lowercase();
    let extension = lower.rsplit('.').next().unwrap_or_default();

    if is_video_extension(extension) {
        return Some("video");
    }
    if is_image_extension(extension) {
        return Some("image");
    }
    None
}

fn thumbnail_cache_path(app: &tauri::AppHandle, file_hash: &str, size: i64) -> Result<PathBuf, String> {
    let app_data = app
        .path()
        .app_data_dir()
        .map_err(|e| format!("failed to resolve app data dir: {e}"))?;
    let thumb_dir = app_data.join("thumbnails");
    std::fs::create_dir_all(&thumb_dir)
        .map_err(|e| format!("failed to create thumbnail dir {:?}: {e}", thumb_dir))?;

    Ok(thumb_dir.join(format!("{file_hash}_{size}.png")))
}

fn thumbnail_cache_dir(app: &tauri::AppHandle) -> Result<PathBuf, String> {
    let app_data = app
        .path()
        .app_data_dir()
        .map_err(|e| format!("failed to resolve app data dir: {e}"))?;
    let thumb_dir = app_data.join("thumbnails");
    std::fs::create_dir_all(&thumb_dir)
        .map_err(|e| format!("failed to create thumbnail dir {:?}: {e}", thumb_dir))?;
    Ok(thumb_dir)
}

fn thumbnail_cache_path_for_slot(
    app: &tauri::AppHandle,
    file_hash: &str,
    size: i64,
    slot_index: i64,
) -> Result<PathBuf, String> {
    let thumb_dir = thumbnail_cache_dir(app)?;
    Ok(thumb_dir.join(format!("{file_hash}_{size}_s{slot_index}.png")))
}

fn collect_referenced_thumbnail_paths(conn: &Connection) -> Result<HashSet<PathBuf>, String> {
    let mut paths = HashSet::new();

    let mut file_stmt = conn
        .prepare("SELECT thumbnail_path FROM thumbnails")
        .map_err(|e| format!("failed to prepare file thumbnail query: {e}"))?;
    let file_rows = file_stmt
        .query_map([], |row| row.get::<_, String>(0))
        .map_err(|e| format!("failed to query file thumbnails: {e}"))?;
    for row in file_rows {
        paths.insert(PathBuf::from(
            row.map_err(|e| format!("failed to map file thumbnail row: {e}"))?,
        ));
    }

    let mut container_stmt = conn
        .prepare("SELECT thumbnail_path FROM container_thumbnails")
        .map_err(|e| format!("failed to prepare container thumbnail query: {e}"))?;
    let container_rows = container_stmt
        .query_map([], |row| row.get::<_, String>(0))
        .map_err(|e| format!("failed to query container thumbnails: {e}"))?;
    for row in container_rows {
        paths.insert(PathBuf::from(
            row.map_err(|e| format!("failed to map container thumbnail row: {e}"))?,
        ));
    }

    Ok(paths)
}

fn collect_missing_file_thumbnail_record_ids(conn: &Connection) -> Result<Vec<i64>, String> {
    let mut stmt = conn
        .prepare("SELECT file_id, thumbnail_path FROM thumbnails")
        .map_err(|e| format!("failed to prepare file thumbnail scan: {e}"))?;
    let rows = stmt
        .query_map([], |row| Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?)))
        .map_err(|e| format!("failed to query file thumbnail scan: {e}"))?;

    let mut missing = Vec::new();
    for row in rows {
        let (file_id, path) = row.map_err(|e| format!("failed to map file thumbnail scan row: {e}"))?;
        if !Path::new(&path).exists() {
            missing.push(file_id);
        }
    }
    Ok(missing)
}

fn collect_missing_container_thumbnail_keys(conn: &Connection) -> Result<Vec<(i64, i64)>, String> {
    let mut stmt = conn
        .prepare("SELECT container_id, slot_index, thumbnail_path FROM container_thumbnails")
        .map_err(|e| format!("failed to prepare container thumbnail scan: {e}"))?;
    let rows = stmt
        .query_map([], |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, i64>(1)?,
                row.get::<_, String>(2)?,
            ))
        })
        .map_err(|e| format!("failed to query container thumbnail scan: {e}"))?;

    let mut missing = Vec::new();
    for row in rows {
        let (container_id, slot_index, path) =
            row.map_err(|e| format!("failed to map container thumbnail scan row: {e}"))?;
        if !Path::new(&path).exists() {
            missing.push((container_id, slot_index));
        }
    }
    Ok(missing)
}

fn list_thumbnail_cache_files(app: &tauri::AppHandle) -> Result<Vec<PathBuf>, String> {
    let thumb_dir = thumbnail_cache_dir(app)?;
    let mut files = Vec::new();

    let entries = std::fs::read_dir(&thumb_dir)
        .map_err(|e| format!("failed to read thumbnail dir {:?}: {e}", thumb_dir))?;
    for entry in entries {
        let entry = entry.map_err(|e| format!("failed to read thumbnail dir entry: {e}"))?;
        let path = entry.path();
        if path.is_file() {
            files.push(path);
        }
    }

    Ok(files)
}

static TEMP_EXTRACT_SEQ: AtomicU64 = AtomicU64::new(0);

fn active_archive_extract_dirs() -> &'static Mutex<HashSet<PathBuf>> {
    static ACTIVE_DIRS: OnceLock<Mutex<HashSet<PathBuf>>> = OnceLock::new();
    ACTIVE_DIRS.get_or_init(|| Mutex::new(HashSet::new()))
}

struct TempExtractDir {
    path: PathBuf,
}

impl TempExtractDir {
    fn create_under(base_dir: &Path, prefix: &str) -> Result<Self, String> {
        std::fs::create_dir_all(base_dir)
            .map_err(|e| format!("failed to create archive extraction base dir {:?}: {e}", base_dir))?;

        let seq = TEMP_EXTRACT_SEQ.fetch_add(1, Ordering::Relaxed);
        let dir = base_dir.join(format!("{prefix}_{}_{}", std::process::id(), seq));

        if let Ok(mut active) = active_archive_extract_dirs().lock() {
            active.insert(dir.clone());
        }

        if dir.exists() {
            let _ = std::fs::remove_dir_all(&dir);
        }

        if let Err(err) = std::fs::create_dir_all(&dir) {
            if let Ok(mut active) = active_archive_extract_dirs().lock() {
                active.remove(&dir);
            }
            return Err(format!("failed to create archive extraction dir {:?}: {err}", dir));
        }

        Ok(Self { path: dir })
    }

    fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempExtractDir {
    fn drop(&mut self) {
        if self.path.exists() {
            let _ = std::fs::remove_dir_all(&self.path);
        }
        if let Ok(mut active) = active_archive_extract_dirs().lock() {
            active.remove(&self.path);
        }
    }
}

fn list_stale_archive_extract_dirs_in_root(app_data_dir: &Path) -> Result<Vec<PathBuf>, String> {
    let active_snapshot: HashSet<PathBuf> = active_archive_extract_dirs()
        .lock()
        .map(|guard| guard.clone())
        .unwrap_or_default();

    let mut stale = Vec::new();
    for subdir in ["archive_extract", "archive_extract_virtual"] {
        let parent = app_data_dir.join(subdir);
        if !parent.exists() || !parent.is_dir() {
            continue;
        }
        let entries = std::fs::read_dir(&parent)
            .map_err(|e| format!("failed to read archive extraction dir {:?}: {e}", parent))?;
        for entry in entries {
            let entry = entry.map_err(|e| format!("failed to read archive extraction entry: {e}"))?;
            let path = entry.path();
            if !active_snapshot.contains(&path) {
                stale.push(path);
            }
        }
    }

    Ok(stale)
}

fn cleanup_stale_archive_extract_dirs_in_root(app_data_dir: &Path) -> Result<usize, String> {
    let stale_paths = list_stale_archive_extract_dirs_in_root(app_data_dir)?;
    let mut removed = 0usize;

    for path in stale_paths {
        if path.is_dir() {
            match std::fs::remove_dir_all(&path) {
                Ok(()) => removed += 1,
                Err(err) if err.kind() == ErrorKind::NotFound => {}
                Err(err) => {
                    return Err(format!(
                        "failed to remove stale archive extraction dir {:?}: {err}",
                        path
                    ));
                }
            }
        } else {
            match std::fs::remove_file(&path) {
                Ok(()) => removed += 1,
                Err(err) if err.kind() == ErrorKind::NotFound => {}
                Err(err) => {
                    return Err(format!(
                        "failed to remove stale archive extraction file {:?}: {err}",
                        path
                    ));
                }
            }
        }
    }

    let legacy_virtual_dir = app_data_dir.join("archive_extract_virtual");
    if legacy_virtual_dir.exists() && legacy_virtual_dir.is_dir() {
        let is_empty = std::fs::read_dir(&legacy_virtual_dir)
            .map(|mut entries| entries.next().is_none())
            .unwrap_or(false);
        if is_empty {
            let _ = std::fs::remove_dir(&legacy_virtual_dir);
        }
    }

    Ok(removed)
}

fn build_thumbnail_maintenance_result(
    conn: &Connection,
    cache_files: &[PathBuf],
    stale_archive_extract_dirs: usize,
    dry_run: bool,
    removed_file_thumbnail_records: usize,
    removed_container_thumbnail_records: usize,
    removed_orphaned_cache_files: usize,
    removed_archive_extract_dirs: usize,
) -> Result<ThumbnailMaintenanceResult, String> {
    let referenced_paths = collect_referenced_thumbnail_paths(conn)?;
    let missing_file_thumbnail_records = collect_missing_file_thumbnail_record_ids(conn)?;
    let missing_container_thumbnail_records = collect_missing_container_thumbnail_keys(conn)?;
    let orphaned_cache_files = cache_files
        .iter()
        .filter(|path| !referenced_paths.contains(*path))
        .count();

    Ok(ThumbnailMaintenanceResult {
        dry_run,
        referenced_thumbnail_files: referenced_paths.len(),
        missing_file_thumbnail_records: missing_file_thumbnail_records.len(),
        missing_container_thumbnail_records: missing_container_thumbnail_records.len(),
        orphaned_cache_files,
        stale_archive_extract_dirs,
        removed_file_thumbnail_records,
        removed_container_thumbnail_records,
        removed_orphaned_cache_files,
        removed_archive_extract_dirs,
    })
}

fn probe_video_duration_seconds(file_path: &str) -> Option<f64> {
    let output = std::process::Command::new("ffprobe.exe")
        .arg("-v")
        .arg("error")
        .arg("-show_entries")
        .arg("format=duration")
        .arg("-of")
        .arg("default=noprint_wrappers=1:nokey=1")
        .arg(file_path)
        .output()
        .ok()?;

    if !output.status.success() {
        return None;
    }

    let text = String::from_utf8(output.stdout).ok()?;
    text.trim().parse::<f64>().ok().filter(|v| *v > 0.0)
}

fn generate_video_thumbnail_set(
    app: &tauri::AppHandle,
    file_path: &str,
    file_hash: &str,
    size: i64,
    slots: i64,
) -> Result<Vec<(i64, String)>, String> {
    let source_path = Path::new(file_path);
    if !source_path.exists() || slots <= 0 {
        return Ok(Vec::new());
    }

    let duration = probe_video_duration_seconds(file_path).unwrap_or(0.0);
    let mut generated = Vec::new();

    for slot in 0..slots {
        let output_path = thumbnail_cache_path_for_slot(app, file_hash, size, slot)?;
        if output_path.exists() {
            generated.push((slot, output_path.to_string_lossy().to_string()));
            continue;
        }

        let ts = if duration > 0.0 {
            ((slot as f64 + 0.5) / slots as f64) * duration
        } else {
            1.0 + slot as f64
        };

        let timestamp = format!("{ts:.3}");
        let output = std::process::Command::new("ffmpeg.exe")
            .arg("-y")
            .arg("-loglevel")
            .arg("error")
            .arg("-ss")
            .arg(timestamp)
            .arg("-i")
            .arg(source_path)
            .arg("-vf")
            .arg("scale=320:-1:flags=lanczos")
            .arg("-frames:v")
            .arg("1")
            .arg(&output_path)
            .output()
            .map_err(|e| format!("failed to run ffmpeg for video thumbnail slot {slot}: {e}"))?;

        if output.status.success() && output_path.exists() {
            generated.push((slot, output_path.to_string_lossy().to_string()));
        }
    }

    Ok(generated)
}

fn find_archive_extractor() -> Option<&'static str> {
    let candidates = ["7z.exe", "7za.exe", "7z"];
    for cmd in candidates {
        let ok = std::process::Command::new(cmd)
            .arg("-h")
            .output()
            .map(|o| o.status.success() || !o.stdout.is_empty() || !o.stderr.is_empty())
            .unwrap_or(false);
        if ok {
            return Some(cmd);
        }
    }
    None
}

enum ArchiveExtractOutcome {
    Extracted {
        dir: TempExtractDir,
        extractor: &'static str,
    },
    Skipped(String),
}

fn extract_archive_to_temp_dir(
    app: &tauri::AppHandle,
    archive_path: &str,
    file_hash: &str,
    size: i64,
) -> Result<ArchiveExtractOutcome, String> {
    let extractor = match find_archive_extractor() {
        Some(v) => v,
        None => {
            return Ok(ArchiveExtractOutcome::Skipped(
                "archive extractor not found (7z/7za)".to_string(),
            ));
        }
    };

    let app_data = app
        .path()
        .app_data_dir()
        .map_err(|e| format!("failed to resolve app data dir: {e}"))?;
    let extract_dir =
        TempExtractDir::create_under(&app_data.join("archive_extract"), &format!("{file_hash}_{size}"))?;

    let extract_status = std::process::Command::new(extractor)
        .arg("x")
        .arg("-y")
        .arg(format!("-o{}", extract_dir.path().to_string_lossy()))
        .arg(archive_path)
        .output();

    match extract_status {
        Ok(output) if output.status.success() => Ok(ArchiveExtractOutcome::Extracted {
            dir: extract_dir,
            extractor,
        }),
        _ => Ok(ArchiveExtractOutcome::Skipped(
            "archive extraction failed".to_string(),
        )),
    }
}

fn generate_archive_thumbnail_set_from_extracted_dir(
    app: &tauri::AppHandle,
    extract_dir: &Path,
    file_hash: &str,
    size: i64,
    slots: i64,
) -> Result<(Vec<(i64, String)>, Option<String>), String> {
    if slots <= 0 {
        return Ok((Vec::new(), Some("no thumbnail slots requested".to_string())));
    }

    let scan = scan_archive_extracted_images(extract_dir)?;
    let mut image_candidates = scan.image_candidates;
    if image_candidates.is_empty() {
        let sampled = if scan.sampled_extensions.is_empty() {
            "none".to_string()
        } else {
            scan.sampled_extensions.join(", ")
        };
        return Ok((
            Vec::new(),
            Some(format!(
                "no image files found in archive (extracted files: {}, sampled extensions: {})",
                scan.extracted_file_count, sampled
            )),
        ));
    }

    let total_candidates = image_candidates.len();
    image_candidates.sort();

    let mut generated = Vec::new();
    for (slot, image_path) in image_candidates.into_iter().take(slots as usize).enumerate() {
        let slot_index = slot as i64;
        let output_path = thumbnail_cache_path_for_slot(app, file_hash, size, slot_index)?;
        if output_path.exists() {
            generated.push((slot_index, output_path.to_string_lossy().to_string()));
            continue;
        }

        let output = std::process::Command::new("ffmpeg.exe")
            .arg("-y")
            .arg("-loglevel")
            .arg("error")
            .arg("-i")
            .arg(&image_path)
            .arg("-vf")
            .arg("scale=320:-1:flags=lanczos")
            .arg("-frames:v")
            .arg("1")
            .arg(&output_path)
            .output()
            .map_err(|e| format!("failed to run ffmpeg for archive thumbnail slot {slot_index}: {e}"))?;

        if output.status.success() && output_path.exists() {
            generated.push((slot_index, output_path.to_string_lossy().to_string()));
        }
    }

    if generated.is_empty() {
        return Ok((
            generated,
            Some(format!(
                "failed to generate thumbnails from extracted images (candidates: {total_candidates})"
            )),
        ));
    }

    Ok((generated, None))
}

fn generate_archive_thumbnail_set(
    app: &tauri::AppHandle,
    archive_path: &str,
    file_hash: &str,
    size: i64,
    slots: i64,
) -> Result<(Vec<(i64, String)>, Option<String>), String> {
    if slots <= 0 {
        return Ok((Vec::new(), Some("no thumbnail slots requested".to_string())));
    }

    let extract_dir = match extract_archive_to_temp_dir(app, archive_path, file_hash, size)? {
        ArchiveExtractOutcome::Extracted { dir, .. } => dir,
        ArchiveExtractOutcome::Skipped(reason) => return Ok((Vec::new(), Some(reason))),
    };

    generate_archive_thumbnail_set_from_extracted_dir(app, extract_dir.path(), file_hash, size, slots)
}

struct ArchiveImageScanResult {
    image_candidates: Vec<PathBuf>,
    extracted_file_count: usize,
    sampled_extensions: Vec<String>,
}

fn normalize_extension_from_path(path: &Path) -> String {
    path.extension()
        .and_then(|v| v.to_str())
        .map(|s| s.trim().trim_start_matches('.').to_ascii_lowercase())
        .unwrap_or_default()
}

fn is_archive_image_extension(ext: &str) -> bool {
    is_image_extension(ext)
        || matches!(
            ext,
            "jfif" | "dib" | "tif" | "tiff" | "heic" | "heif"
        )
}

fn is_archive_video_extension(ext: &str) -> bool {
    is_video_extension(ext)
}

fn is_archive_container_extension(ext: &str) -> bool {
    matches!(ext, "rar" | "7z" | "zip" | "lzh" | "cbz" | "cbr" | "cb7" | "iso" | "pdf")
}

fn scan_archive_extracted_images(extract_dir: &Path) -> Result<ArchiveImageScanResult, String> {
    let mut image_candidates: Vec<PathBuf> = Vec::new();
    let mut extracted_file_count = 0usize;
    let mut sampled_extensions: Vec<String> = Vec::new();

    for entry in WalkDir::new(&extract_dir).into_iter().filter_map(Result::ok) {
        if !entry.file_type().is_file() {
            continue;
        }
        extracted_file_count += 1;

        let ext = normalize_extension_from_path(entry.path());
        let sample = if ext.is_empty() {
            "(no_ext)".to_string()
        } else {
            ext.clone()
        };
        if sampled_extensions.len() < 8 && !sampled_extensions.iter().any(|v| v == &sample) {
            sampled_extensions.push(sample);
        }

        if is_archive_image_extension(&ext) {
            image_candidates.push(entry.path().to_path_buf());
        }
    }

    Ok(ArchiveImageScanResult {
        image_candidates,
        extracted_file_count,
        sampled_extensions,
    })
}

fn normalize_archive_relative_path(path: &Path) -> String {
    let mut parts: Vec<String> = Vec::new();
    for component in path.components() {
        if let Component::Normal(segment) = component {
            let value = segment.to_string_lossy().trim().to_string();
            if !value.is_empty() {
                parts.push(value);
            }
        }
    }
    parts.join("/")
}

struct NestedArchiveCandidate {
    archive_file_path: PathBuf,
    archive_logical_path: String,
}

fn collect_media_and_nested_archives_in_dir(
    scan_root: &Path,
    logical_prefix: Option<&str>,
) -> (Vec<ArchiveVirtualMediaEntry>, Vec<NestedArchiveCandidate>) {
    let mut files: Vec<(String, PathBuf)> = Vec::new();

    for entry in WalkDir::new(scan_root).into_iter().filter_map(Result::ok) {
        if !entry.file_type().is_file() {
            continue;
        }
        let Ok(relative) = entry.path().strip_prefix(scan_root) else {
            continue;
        };
        let rel = normalize_archive_relative_path(relative);
        if rel.is_empty() {
            continue;
        }
        files.push((rel, entry.path().to_path_buf()));
    }

    files.sort_by(|a, b| a.0.cmp(&b.0));

    let mut media_entries: Vec<ArchiveVirtualMediaEntry> = Vec::new();
    let mut nested_archives: Vec<NestedArchiveCandidate> = Vec::new();

    for (relative_path, absolute_path) in files {
        let logical_path = match logical_prefix {
            Some(prefix) if !prefix.is_empty() => format!("{prefix}/{relative_path}"),
            _ => relative_path,
        };

        let ext = normalize_extension_from_path(&absolute_path);
        if is_archive_image_extension(&ext) {
            media_entries.push(ArchiveVirtualMediaEntry {
                relative_path: logical_path.clone(),
                media_kind: "image",
                source_path: absolute_path.clone(),
            });
        } else if is_archive_video_extension(&ext) {
            media_entries.push(ArchiveVirtualMediaEntry {
                relative_path: logical_path.clone(),
                media_kind: "video",
                source_path: absolute_path.clone(),
            });
        }

        if is_archive_container_extension(&ext) {
            nested_archives.push(NestedArchiveCandidate {
                archive_file_path: absolute_path,
                archive_logical_path: logical_path,
            });
        }
    }

    (media_entries, nested_archives)
}

fn collect_archive_virtual_media_entries(
    extractor: &str,
    extract_dir: &Path,
    max_depth: usize,
) -> Vec<ArchiveVirtualMediaEntry> {
    let (mut entries, initial_nested_archives) =
        collect_media_and_nested_archives_in_dir(extract_dir, None);

    let mut queue: VecDeque<NestedArchiveCandidate> = VecDeque::from(initial_nested_archives);
    let nested_root = extract_dir.join("__nested_archives");
    let _ = std::fs::create_dir_all(&nested_root);
    let mut extraction_counter: usize = 0;

    while let Some(candidate) = queue.pop_front() {
        let depth = candidate
            .archive_logical_path
            .split('/')
            .filter(|segment| {
                let ext = Path::new(segment)
                    .extension()
                    .and_then(|v| v.to_str())
                    .map(|v| v.to_ascii_lowercase())
                    .unwrap_or_default();
                is_archive_container_extension(&ext)
            })
            .count();

        if depth > max_depth {
            continue;
        }

        let nested_extract_dir = nested_root.join(format!("d{depth}_{:06}", extraction_counter));
        extraction_counter = extraction_counter.saturating_add(1);

        if nested_extract_dir.exists() {
            let _ = std::fs::remove_dir_all(&nested_extract_dir);
        }
        if let Err(err) = std::fs::create_dir_all(&nested_extract_dir) {
            eprintln!(
                "archive virtual nested extraction dir create failed [{}]: {}",
                candidate.archive_logical_path, err
            );
            continue;
        }

        let extraction = std::process::Command::new(extractor)
            .arg("x")
            .arg("-y")
            .arg(format!("-o{}", nested_extract_dir.to_string_lossy()))
            .arg(&candidate.archive_file_path)
            .output();

        match extraction {
            Ok(output) if output.status.success() => {
                let (nested_media, nested_archives) = collect_media_and_nested_archives_in_dir(
                    &nested_extract_dir,
                    Some(&candidate.archive_logical_path),
                );
                entries.extend(nested_media);

                if depth < max_depth {
                    for nested in nested_archives {
                        queue.push_back(nested);
                    }
                }
            }
            Ok(_) => {
                eprintln!(
                    "archive virtual nested extraction command failed [{}]",
                    candidate.archive_logical_path
                );
            }
            Err(err) => {
                eprintln!(
                    "archive virtual nested extraction invocation failed [{}]: {}",
                    candidate.archive_logical_path, err
                );
            }
        }
    }

    entries.sort_by(|a, b| {
        a.relative_path
            .cmp(&b.relative_path)
            .then(a.media_kind.cmp(b.media_kind))
            .then(a.source_path.to_string_lossy().cmp(&b.source_path.to_string_lossy()))
    });
    entries.dedup_by(|a, b| a.relative_path == b.relative_path && a.media_kind == b.media_kind);
    entries
}

fn tree_child_mut<'a>(node: &'a mut ArchiveVirtualTreeNode, name: &str) -> &'a mut ArchiveVirtualTreeNode {
    if let Some(index) = node.children.iter().position(|child| child.name == name) {
        return &mut node.children[index];
    }
    node.children.push(ArchiveVirtualTreeNode::new(name.to_string()));
    let index = node.children.len().saturating_sub(1);
    &mut node.children[index]
}

fn build_archive_virtual_tree(entries: &[ArchiveVirtualMediaEntry]) -> ArchiveVirtualTreeNode {
    let mut root = ArchiveVirtualTreeNode::default();

    for entry in entries {
        let parts: Vec<&str> = entry
            .relative_path
            .split('/')
            .map(str::trim)
            .filter(|part| !part.is_empty())
            .collect();
        if parts.is_empty() {
            continue;
        }

        let mut node = &mut root;
        if parts.len() > 1 {
            for part in &parts[..parts.len() - 1] {
                node = tree_child_mut(node, part);
            }
        }

        if entry.media_kind == "image" {
            node.has_image_files = true;
        } else if entry.media_kind == "video" {
            node.has_video_files = true;
        }
    }

    root
}

fn compress_archive_virtual_tree(node: &mut ArchiveVirtualTreeNode, allow_self_compress: bool) {
    for child in &mut node.children {
        compress_archive_virtual_tree(child, true);
    }

    if !allow_self_compress {
        node.children.sort_by(|a, b| a.name.cmp(&b.name));
        return;
    }

    loop {
        let can_compress = !node.has_image_files && !node.has_video_files && node.children.len() == 1;
        if !can_compress {
            break;
        }

        let child = node.children.remove(0);
        if node.name.is_empty() {
            node.name = child.name;
        } else if !child.name.is_empty() {
            node.name = format!("{}/{}", node.name, child.name);
        }
        node.has_image_files = child.has_image_files;
        node.has_video_files = child.has_video_files;
        node.children = child.children;
    }

    node.children.sort_by(|a, b| a.name.cmp(&b.name));
}

fn join_virtual_path(base: &str, child: &str) -> String {
    if base == "." {
        child.to_string()
    } else {
        format!("{base}/{child}")
    }
}

fn collect_archive_virtual_nodes(
    node: &ArchiveVirtualTreeNode,
    current_path: &str,
    parent_path: Option<&str>,
    depth: i64,
    out: &mut Vec<ArchiveVirtualPersistNode>,
) {
    out.push(ArchiveVirtualPersistNode {
        virtual_path: current_path.to_string(),
        parent_virtual_path: parent_path.map(|v| v.to_string()),
        node_kind: "path",
        media_kind: None,
        depth,
    });

    if node.has_image_files {
        out.push(ArchiveVirtualPersistNode {
            virtual_path: join_virtual_path(current_path, "@image"),
            parent_virtual_path: Some(current_path.to_string()),
            node_kind: "media",
            media_kind: Some("image"),
            depth: depth + 1,
        });
    }
    if node.has_video_files {
        out.push(ArchiveVirtualPersistNode {
            virtual_path: join_virtual_path(current_path, "@video"),
            parent_virtual_path: Some(current_path.to_string()),
            node_kind: "media",
            media_kind: Some("video"),
            depth: depth + 1,
        });
    }

    for child in &node.children {
        let child_path = join_virtual_path(current_path, &child.name);
        collect_archive_virtual_nodes(child, &child_path, Some(current_path), depth + 1, out);
    }
}

fn virtual_container_slot_thumbnail_cache_path(
    app: &tauri::AppHandle,
    file_hash: &str,
    size: i64,
    virtual_path: &str,
    slot_index: i64,
) -> Result<PathBuf, String> {
    let thumb_dir = thumbnail_cache_dir(app)?;
    let mut hasher = Sha256::new();
    hasher.update(virtual_path.as_bytes());
    let virtual_key = hex::encode(hasher.finalize());
    Ok(thumb_dir.join(format!(
        "{file_hash}_{size}_v_{virtual_key}_{slot_index}.png"
    )))
}

fn pick_even_index(total: usize, position: usize, slots: usize) -> usize {
    if total == 0 || slots == 0 {
        return 0;
    }
    (position.saturating_mul(total)) / slots
}

fn path_parent_virtual_path(path: &str) -> String {
    if path == "." {
        return ".".to_string();
    }
    let p = Path::new(path);
    let Some(parent) = p.parent() else {
        return ".".to_string();
    };
    let normalized = normalize_archive_relative_path(parent);
    if normalized.is_empty() {
        ".".to_string()
    } else {
        normalized
    }
}

fn resolve_media_parent_path(parent: &str, path_nodes: &[String]) -> String {
    let mut best = ".".to_string();
    let mut best_len = 0usize;

    for candidate in path_nodes {
        let matches = if candidate == "." {
            true
        } else {
            parent == candidate || parent.starts_with(&format!("{candidate}/"))
        };

        if matches && candidate.len() >= best_len {
            best = candidate.clone();
            best_len = candidate.len();
        }
    }

    best
}

fn generate_image_virtual_slot(
    app: &tauri::AppHandle,
    source_path: &Path,
    file_hash: &str,
    size: i64,
    virtual_path: &str,
    slot_index: i64,
) -> Result<Option<String>, String> {
    let output_path = virtual_container_slot_thumbnail_cache_path(
        app,
        file_hash,
        size,
        virtual_path,
        slot_index,
    )?;

    if output_path.exists() {
        return Ok(Some(output_path.to_string_lossy().to_string()));
    }

    let output = std::process::Command::new("ffmpeg.exe")
        .arg("-y")
        .arg("-loglevel")
        .arg("error")
        .arg("-i")
        .arg(source_path)
        .arg("-vf")
        .arg("scale=320:-1:flags=lanczos")
        .arg("-frames:v")
        .arg("1")
        .arg(&output_path)
        .output()
        .map_err(|e| format!("failed to run ffmpeg for virtual image thumbnail: {e}"))?;

    if output.status.success() && output_path.exists() {
        return Ok(Some(output_path.to_string_lossy().to_string()));
    }

    if output_path.exists() {
        let _ = std::fs::remove_file(&output_path);
    }
    Ok(None)
}

fn generate_video_virtual_slot(
    app: &tauri::AppHandle,
    source_path: &Path,
    file_hash: &str,
    size: i64,
    virtual_path: &str,
    slot_index: i64,
    slot_position_in_video: usize,
    slots_for_video: usize,
) -> Result<Option<String>, String> {
    let output_path = virtual_container_slot_thumbnail_cache_path(
        app,
        file_hash,
        size,
        virtual_path,
        slot_index,
    )?;

    if output_path.exists() {
        return Ok(Some(output_path.to_string_lossy().to_string()));
    }

    let source_text = source_path.to_string_lossy().to_string();
    let duration = probe_video_duration_seconds(&source_text).unwrap_or(0.0);
    let ts = if duration > 0.0 && slots_for_video > 0 {
        ((slot_position_in_video as f64 + 0.5) / slots_for_video as f64) * duration
    } else {
        1.0 + slot_position_in_video as f64
    };

    let output = std::process::Command::new("ffmpeg.exe")
        .arg("-y")
        .arg("-loglevel")
        .arg("error")
        .arg("-ss")
        .arg(format!("{ts:.3}"))
        .arg("-i")
        .arg(source_path)
        .arg("-vf")
        .arg("scale=320:-1:flags=lanczos")
        .arg("-frames:v")
        .arg("1")
        .arg(&output_path)
        .output()
        .map_err(|e| format!("failed to run ffmpeg for virtual video thumbnail: {e}"))?;

    if output.status.success() && output_path.exists() {
        return Ok(Some(output_path.to_string_lossy().to_string()));
    }

    if output_path.exists() {
        let _ = std::fs::remove_file(&output_path);
    }
    Ok(None)
}

fn persist_container_thumbnail_slots(
    conn: &Connection,
    container_id: i64,
    slot_paths: &[String],
) -> Result<(), String> {
    conn.execute(
        "DELETE FROM container_thumbnails WHERE container_id = ?",
        [container_id],
    )
    .map_err(|e| format!("failed to clear virtual container thumbnails for {container_id}: {e}"))?;

    for (idx, path) in slot_paths.iter().enumerate() {
        let slot = idx as i64;
        let _ = upsert_container_thumbnail(conn, container_id, slot, path)?;
    }

    Ok(())
}

fn build_non_leaf_aggregate_slots(
    child_slot_sets: &[Vec<String>],
    max_slots: usize,
) -> Vec<String> {
    let active_children: Vec<&Vec<String>> = child_slot_sets
        .iter()
        .filter(|slots| !slots.is_empty())
        .collect();
    let child_count = active_children.len();

    if child_count == 0 || max_slots == 0 {
        return Vec::new();
    }

    if child_count >= max_slots {
        return active_children
            .iter()
            .take(max_slots)
            .map(|slots| slots[0].clone())
            .collect();
    }

    let mut counts = vec![max_slots / child_count; child_count];
    for count in counts.iter_mut().take(max_slots % child_count) {
        *count += 1;
    }

    let mut cursors = vec![0usize; child_count];
    let mut output: Vec<String> = Vec::with_capacity(max_slots);

    while output.len() < max_slots {
        let mut progressed = false;
        for i in 0..child_count {
            if counts[i] == 0 {
                continue;
            }
            let source = active_children[i];
            let value = source[cursors[i] % source.len()].clone();
            output.push(value);
            counts[i] -= 1;
            cursors[i] += 1;
            progressed = true;
            if output.len() >= max_slots {
                break;
            }
        }

        if !progressed {
            break;
        }
    }

    output
}

fn rebuild_archive_virtual_container_thumbnails(
    app: &tauri::AppHandle,
    conn: &Connection,
    archive_file_hash: &str,
    archive_file_size: i64,
    nodes: &[ArchiveVirtualPersistNode],
    entries: &[ArchiveVirtualMediaEntry],
    id_by_virtual_path: &HashMap<String, i64>,
    max_slots: usize,
) -> Result<(), String> {
    if max_slots == 0 {
        return Ok(());
    }

    let path_nodes: Vec<String> = nodes
        .iter()
        .filter(|node| node.node_kind == "path")
        .map(|node| node.virtual_path.clone())
        .collect();
    let media_nodes: HashSet<String> = nodes
        .iter()
        .filter(|node| node.node_kind == "media")
        .map(|node| node.virtual_path.clone())
        .collect();

    let mut media_entries_by_node: HashMap<String, Vec<&ArchiveVirtualMediaEntry>> = HashMap::new();
    for entry in entries {
        let parent = path_parent_virtual_path(&entry.relative_path);
        let resolved_parent = resolve_media_parent_path(&parent, &path_nodes);
        let media_path = join_virtual_path(&resolved_parent, if entry.media_kind == "video" { "@video" } else { "@image" });
        if media_nodes.contains(&media_path) {
            media_entries_by_node.entry(media_path).or_default().push(entry);
        }
    }

    let mut slot_paths_by_virtual_path: HashMap<String, Vec<String>> = HashMap::new();

    for node in nodes.iter().filter(|node| node.node_kind == "media") {
        let Some(container_id) = id_by_virtual_path.get(&node.virtual_path).copied() else {
            continue;
        };

        let mut group_entries: Vec<&ArchiveVirtualMediaEntry> = media_entries_by_node
            .get(&node.virtual_path)
            .cloned()
            .unwrap_or_default();
        group_entries.sort_by(|a, b| a.relative_path.cmp(&b.relative_path));

        let mut generated_paths: Vec<String> = Vec::new();
        if node.media_kind == Some("image") {
            if !group_entries.is_empty() {
                for slot in 0..max_slots {
                    let idx = pick_even_index(group_entries.len(), slot, max_slots).min(group_entries.len() - 1);
                    if let Some(path) = generate_image_virtual_slot(
                        app,
                        &group_entries[idx].source_path,
                        archive_file_hash,
                        archive_file_size,
                        &node.virtual_path,
                        slot as i64,
                    )? {
                        generated_paths.push(path);
                    }
                }
            }
        } else if node.media_kind == Some("video") {
            if !group_entries.is_empty() {
                let mut slots_per_video = vec![0usize; group_entries.len()];
                let mut slot_video_index: Vec<usize> = Vec::with_capacity(max_slots);
                for slot in 0..max_slots {
                    let idx = pick_even_index(group_entries.len(), slot, max_slots).min(group_entries.len() - 1);
                    slot_video_index.push(idx);
                    slots_per_video[idx] += 1;
                }

                let mut used_per_video = vec![0usize; group_entries.len()];
                for (slot, video_idx) in slot_video_index.into_iter().enumerate() {
                    let position = used_per_video[video_idx];
                    used_per_video[video_idx] = used_per_video[video_idx].saturating_add(1);
                    if let Some(path) = generate_video_virtual_slot(
                        app,
                        &group_entries[video_idx].source_path,
                        archive_file_hash,
                        archive_file_size,
                        &node.virtual_path,
                        slot as i64,
                        position,
                        slots_per_video[video_idx].max(1),
                    )? {
                        generated_paths.push(path);
                    }
                }
            }
        }

        persist_container_thumbnail_slots(conn, container_id, &generated_paths)?;
        slot_paths_by_virtual_path.insert(node.virtual_path.clone(), generated_paths);
    }

    let mut children_by_parent: HashMap<String, Vec<String>> = HashMap::new();
    for node in nodes {
        if let Some(parent) = &node.parent_virtual_path {
            children_by_parent
                .entry(parent.clone())
                .or_default()
                .push(node.virtual_path.clone());
        }
    }
    for children in children_by_parent.values_mut() {
        children.sort();
    }

    let mut path_nodes_desc: Vec<&ArchiveVirtualPersistNode> = nodes
        .iter()
        .filter(|node| node.node_kind == "path")
        .collect();
    path_nodes_desc.sort_by(|a, b| b.depth.cmp(&a.depth).then(a.virtual_path.cmp(&b.virtual_path)));

    for node in path_nodes_desc {
        let Some(container_id) = id_by_virtual_path.get(&node.virtual_path).copied() else {
            continue;
        };

        let child_paths = children_by_parent
            .get(&node.virtual_path)
            .cloned()
            .unwrap_or_default();
        let child_slot_sets: Vec<Vec<String>> = child_paths
            .iter()
            .map(|child| slot_paths_by_virtual_path.get(child).cloned().unwrap_or_default())
            .collect();

        let aggregated = build_non_leaf_aggregate_slots(&child_slot_sets, max_slots);
        persist_container_thumbnail_slots(conn, container_id, &aggregated)?;
        slot_paths_by_virtual_path.insert(node.virtual_path.clone(), aggregated);
    }

    Ok(())
}

fn persist_archive_virtual_hierarchy(
    conn: &Connection,
    archive_container_id: i64,
    archive_source_path: &str,
    nodes: &[ArchiveVirtualPersistNode],
) -> Result<HashMap<String, i64>, String> {
    let mut existing_stmt = conn
        .prepare(
            "
            SELECT virtual_container_id
            FROM archive_virtual_container_meta
            WHERE archive_container_id = ?
            ",
        )
        .map_err(|e| format!("failed to prepare archive virtual metadata query: {e}"))?;

    let existing_rows = existing_stmt
        .query_map([archive_container_id], |row| row.get::<_, i64>(0))
        .map_err(|e| format!("failed to query archive virtual metadata rows: {e}"))?;

    let mut stale_container_ids: Vec<i64> = Vec::new();
    for row in existing_rows {
        stale_container_ids.push(row.map_err(|e| format!("failed to map archive virtual metadata row: {e}"))?);
    }

    for container_id in stale_container_ids {
        conn.execute("DELETE FROM containers WHERE id = ?", [container_id])
            .map_err(|e| format!("failed to delete stale archive virtual container {container_id}: {e}"))?;
    }

    if nodes.is_empty() {
        return Ok(HashMap::new());
    }

    let mut id_by_virtual_path: HashMap<String, i64> = HashMap::new();

    for node in nodes {
        let source_path = format!("{archive_source_path}::{}", node.virtual_path);
        conn.execute(
            "
            INSERT INTO containers(container_type, display_name, source_path)
            VALUES ('archive_virtual', ?, ?)
            ",
            params![node.virtual_path, source_path],
        )
        .map_err(|e| format!("failed to insert archive virtual container {}: {e}", node.virtual_path))?;

        let virtual_container_id = conn.last_insert_rowid();
        let parent_virtual_container_id = node
            .parent_virtual_path
            .as_ref()
            .and_then(|path| id_by_virtual_path.get(path))
            .copied();

        conn.execute(
            "
            INSERT INTO archive_virtual_container_meta(
                virtual_container_id,
                archive_container_id,
                parent_virtual_container_id,
                virtual_path,
                node_kind,
                media_kind,
                depth,
                created_at,
                updated_at
            )
            VALUES (?, ?, ?, ?, ?, ?, ?, datetime('now'), datetime('now'))
            ",
            params![
                virtual_container_id,
                archive_container_id,
                parent_virtual_container_id,
                node.virtual_path,
                node.node_kind,
                node.media_kind,
                node.depth,
            ],
        )
        .map_err(|e| format!("failed to insert archive virtual metadata {}: {e}", node.virtual_path))?;

        if let Some(parent_id) = parent_virtual_container_id {
            conn.execute(
                "
                INSERT OR IGNORE INTO container_children(parent_container_id, child_container_id)
                VALUES (?, ?)
                ",
                params![parent_id, virtual_container_id],
            )
            .map_err(|e| format!("failed to link archive virtual parent-child: {e}"))?;
        } else {
            conn.execute(
                "
                INSERT OR IGNORE INTO container_children(parent_container_id, child_container_id)
                VALUES (?, ?)
                ",
                params![archive_container_id, virtual_container_id],
            )
            .map_err(|e| format!("failed to link archive root virtual container: {e}"))?;
        }

        id_by_virtual_path.insert(node.virtual_path.clone(), virtual_container_id);
    }

    conn.execute(
        "UPDATE containers SET updated_at = datetime('now') WHERE id = ?",
        [archive_container_id],
    )
    .map_err(|e| format!("failed to update archive container timestamp after virtual rebuild: {e}"))?;

    Ok(id_by_virtual_path)
}

fn rebuild_archive_virtual_hierarchy_from_extracted_dir(
    app: &tauri::AppHandle,
    conn: &Connection,
    archive_container_id: i64,
    archive_source_path: &str,
    file_hash: &str,
    file_size: i64,
    extractor: &str,
    extract_dir: &Path,
) -> Result<usize, String> {
    let nested_depth_limit = archive_traversal_depth_for_connection(conn)?;
    let entries = collect_archive_virtual_media_entries(extractor, extract_dir, nested_depth_limit);
    if entries.is_empty() {
        persist_archive_virtual_hierarchy(conn, archive_container_id, archive_source_path, &[])?;
        return Ok(0);
    }

    let mut tree = build_archive_virtual_tree(&entries);
    for child in &mut tree.children {
        compress_archive_virtual_tree(child, true);
    }
    tree.children.sort_by(|a, b| a.name.cmp(&b.name));

    let mut nodes: Vec<ArchiveVirtualPersistNode> = Vec::new();
    collect_archive_virtual_nodes(&tree, ".", None, 0, &mut nodes);
    let node_count = nodes.len();
    let id_by_virtual_path =
        persist_archive_virtual_hierarchy(conn, archive_container_id, archive_source_path, &nodes)?;

    rebuild_archive_virtual_container_thumbnails(
        app,
        conn,
        file_hash,
        file_size,
        &nodes,
        &entries,
        &id_by_virtual_path,
        16,
    )?;

    Ok(node_count)
}

fn rebuild_archive_virtual_hierarchy(
    app: &tauri::AppHandle,
    conn: &Connection,
    archive_container_id: i64,
    archive_source_path: &str,
    file_hash: &str,
    file_size: i64,
) -> Result<(), String> {
    let (extract_dir, extractor) =
        match extract_archive_to_temp_dir(app, archive_source_path, file_hash, file_size)? {
            ArchiveExtractOutcome::Extracted { dir, extractor } => (dir, extractor),
            ArchiveExtractOutcome::Skipped(_) => return Ok(()),
        };

    let _ = rebuild_archive_virtual_hierarchy_from_extracted_dir(
        app,
        conn,
        archive_container_id,
        archive_source_path,
        file_hash,
        file_size,
        extractor,
        extract_dir.path(),
    )?;

    Ok(())
}

fn generate_thumbnail_for_file(
    app: &tauri::AppHandle,
    file_path: &str,
    file_hash: &str,
    size: i64,
    kind: &str,
) -> Result<Option<String>, String> {
    let source_path = Path::new(file_path);
    if !source_path.exists() {
        return Ok(None);
    }

    let output_path = thumbnail_cache_path(app, file_hash, size)?;
    if output_path.exists() {
        return Ok(Some(output_path.to_string_lossy().to_string()));
    }

    let mut command = std::process::Command::new("ffmpeg.exe");
    command
        .arg("-y")
        .arg("-loglevel")
        .arg("error");

    if kind == "video" {
        command.arg("-ss").arg("00:00:01.000");
    }

    let output = command
        .arg("-i")
        .arg(source_path)
        .arg("-vf")
        .arg("scale=320:-1:flags=lanczos")
        .arg("-frames:v")
        .arg("1")
        .arg(&output_path)
        .output()
        .map_err(|e| format!("failed to run ffmpeg for thumbnail generation: {e}"))?;

    if output.status.success() && output_path.exists() {
        return Ok(Some(output_path.to_string_lossy().to_string()));
    }

    if output_path.exists() {
        let _ = std::fs::remove_file(&output_path);
    }

    Ok(None)
}

fn upsert_thumbnail(conn: &Connection, file_id: i64, thumbnail_path: &str) -> Result<bool, String> {
    let changed = conn
        .execute(
            "
            INSERT INTO thumbnails(file_id, thumbnail_path, created_at, updated_at)
            VALUES (?, ?, datetime('now'), datetime('now'))
            ON CONFLICT(file_id) DO UPDATE SET
              thumbnail_path = excluded.thumbnail_path,
              updated_at = datetime('now')
            ",
            params![file_id, thumbnail_path],
        )
        .map_err(|e| format!("failed to upsert thumbnail: {e}"))?;

    Ok(changed > 0)
}

fn upsert_container_thumbnail(
    conn: &Connection,
    container_id: i64,
    slot_index: i64,
    thumbnail_path: &str,
) -> Result<bool, String> {
    let changed = conn
        .execute(
            "
            INSERT INTO container_thumbnails(container_id, slot_index, thumbnail_path, created_at, updated_at)
            VALUES (?, ?, ?, datetime('now'), datetime('now'))
            ON CONFLICT(container_id, slot_index) DO UPDATE SET
              thumbnail_path = excluded.thumbnail_path,
              updated_at = datetime('now')
            ",
            params![container_id, slot_index, thumbnail_path],
        )
        .map_err(|e| format!("failed to upsert container thumbnail: {e}"))?;

    Ok(changed > 0)
}

fn thumbnail_data_url_from_path(path: &str) -> Option<String> {
    let bytes = std::fs::read(path).ok()?;
    let ext = Path::new(path)
        .extension()
        .and_then(|v| v.to_str())
        .unwrap_or_default()
        .to_lowercase();
    let mime = match ext.as_str() {
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "avif" => "image/avif",
        _ => "image/png",
    };
    Some(format!("data:{mime};base64,{}", BASE64_STANDARD.encode(bytes)))
}

fn thumbnail_data_url_from_path_cached(
    path: &str,
    cache: &mut HashMap<String, Option<String>>,
) -> Option<String> {
    if let Some(value) = cache.get(path) {
        return value.clone();
    }

    let value = thumbnail_data_url_from_path(path);
    cache.insert(path.to_string(), value.clone());
    value
}

fn split_tags_csv(tags_csv: &str) -> Vec<String> {
    tags_csv
        .split(',')
        .map(|v| v.trim())
        .filter(|v| !v.is_empty())
        .map(|v| v.to_string())
        .collect()
}

fn duplicate_identity_for_file(
    conn: &Connection,
    file_id: i64,
) -> Result<(String, String, String, i64), String> {
    conn.query_row(
        "SELECT path, filename, hash, size FROM files WHERE id = ?",
        [file_id],
        |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, i64>(3)?,
            ))
        },
    )
    .map_err(|e| format!("failed to resolve file {file_id}: {e}"))
}

fn file_has_duplicate_peer(conn: &Connection, hash: &str, size: i64, file_id: i64) -> Result<bool, String> {
    let count = conn
        .query_row(
            "SELECT COUNT(1) FROM files WHERE hash = ? AND size = ? AND id != ?",
            params![hash, size, file_id],
            |row| row.get::<_, i64>(0),
        )
        .map_err(|e| format!("failed to query duplicate peers for file {file_id}: {e}"))?;
    Ok(count > 0)
}

fn move_file_path(source_path: &Path, destination_path: &Path) -> Result<(), String> {
    if destination_path.exists() {
        return Err(format!(
            "destination already exists: {}",
            destination_path.to_string_lossy()
        ));
    }

    if let Some(parent) = destination_path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| {
            format!(
                "failed to create destination directory {}: {e}",
                parent.to_string_lossy()
            )
        })?;
    }

    if let Err(rename_err) = std::fs::rename(source_path, destination_path) {
        std::fs::copy(source_path, destination_path).map_err(|copy_err| {
            format!(
                "failed to move file (rename: {rename_err}, copy fallback: {copy_err})"
            )
        })?;
        std::fs::remove_file(source_path)
            .map_err(|e| format!("failed to remove original file after copy move: {e}"))?;
    }

    Ok(())
}

fn unique_destination_path(base_dir: &Path, base_name: &str) -> PathBuf {
    let initial = base_dir.join(base_name);
    if !initial.exists() {
        return initial;
    }

    let path = Path::new(base_name);
    let stem = path
        .file_stem()
        .and_then(|value| value.to_str())
        .filter(|value| !value.is_empty())
        .unwrap_or(base_name);
    let ext = path
        .extension()
        .and_then(|value| value.to_str())
        .filter(|value| !value.is_empty());

    for idx in 1..=1000 {
        let candidate_name = match ext {
            Some(extension) => format!("{stem}_{idx}.{extension}"),
            None => format!("{stem}_{idx}"),
        };
        let candidate = base_dir.join(candidate_name);
        if !candidate.exists() {
            return candidate;
        }
    }

    let fallback_name = match ext {
        Some(extension) => format!("{stem}_{}_{}.{extension}", std::process::id(), std::process::id()),
        None => format!("{stem}_{}_{}", std::process::id(), std::process::id()),
    };
    base_dir.join(fallback_name)
}

fn quarantine_directory_for_source(app: &tauri::AppHandle, source: &Path) -> Result<PathBuf, String> {
    if let Some(parent) = source.parent() {
        return Ok(parent.join(".thumbscontainer_quarantine"));
    }

    let app_data = app
        .path()
        .app_data_dir()
        .map_err(|e| format!("failed to resolve app data dir for fallback quarantine: {e}"))?;
    Ok(app_data.join("duplicate_quarantine"))
}

fn path_is_quarantine_path(path: &Path) -> bool {
    path.components().any(|component| match component {
        Component::Normal(segment) => {
            segment
                .to_str()
                .map(|s| s.eq_ignore_ascii_case(".thumbscontainer_quarantine") || s.eq_ignore_ascii_case("duplicate_quarantine"))
                .unwrap_or(false)
        }
        _ => false,
    })
}

fn quarantine_parent_if_quarantine(path: &Path) -> Option<PathBuf> {
    let parent = path.parent()?;
    if !path_is_quarantine_path(parent) {
        return None;
    }
    Some(parent.to_path_buf())
}

fn cleanup_quarantine_directory_if_empty(dir: &Path) -> Result<(), String> {
    if !path_is_quarantine_path(dir) {
        return Ok(());
    }

    if !dir.exists() {
        return Ok(());
    }

    let mut entries = std::fs::read_dir(dir)
        .map_err(|e| format!("failed to read quarantine directory {}: {e}", dir.to_string_lossy()))?;
    if entries.next().is_none() {
        std::fs::remove_dir(dir)
            .map_err(|e| format!("failed to remove empty quarantine directory {}: {e}", dir.to_string_lossy()))?;
    }

    Ok(())
}

fn cleanup_quarantine_parent_if_empty(path: &Path) -> Result<(), String> {
    let Some(parent) = quarantine_parent_if_quarantine(path) else {
        return Ok(());
    };
    cleanup_quarantine_directory_if_empty(&parent)
}

fn mark_existing_active_quarantine_history_resolved(conn: &Connection, file_id: i64) -> Result<(), String> {
    conn.execute(
        "
        UPDATE duplicate_quarantine_history
        SET restored_at = COALESCE(restored_at, datetime('now'))
        WHERE file_id = ? AND restored_at IS NULL AND purged_at IS NULL
        ",
        [file_id],
    )
    .map_err(|e| format!("failed to close existing active quarantine history for file {file_id}: {e}"))?;

    Ok(())
}

fn active_quarantine_entry(
    conn: &Connection,
    file_id: i64,
) -> Result<Option<(i64, String, String, String)>, String> {
    let entry = conn
        .query_row(
            "
            SELECT id, original_path, quarantine_path, quarantined_at
            FROM duplicate_quarantine_history
            WHERE file_id = ? AND restored_at IS NULL AND purged_at IS NULL
            ORDER BY id DESC
            LIMIT 1
            ",
            [file_id],
            |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, String>(3)?,
                ))
            },
        )
        .ok();

    Ok(entry)
}

fn remove_file_and_orphaned_container(conn: &Connection, file_id: i64) -> Result<(), String> {
    let linked_container_id = conn
        .query_row(
            "SELECT container_id FROM file_containers WHERE file_id = ?",
            [file_id],
            |row| row.get::<_, i64>(0),
        )
        .ok();

    remove_file_and_orphaned_container_with_linked_container(conn, file_id, linked_container_id)
}

fn remove_file_and_orphaned_container_with_linked_container(
    conn: &Connection,
    file_id: i64,
    linked_container_id: Option<i64>,
) -> Result<(), String> {

    conn.execute("DELETE FROM file_containers WHERE file_id = ?", [file_id])
        .map_err(|e| format!("failed to delete file-container link for file {file_id}: {e}"))?;

    conn.execute("DELETE FROM files WHERE id = ?", [file_id])
        .map_err(|e| format!("failed to delete file record {file_id}: {e}"))?;

    if let Some(container_id) = linked_container_id {
        conn.execute(
            "
            DELETE FROM containers
            WHERE id = ?
              AND NOT EXISTS (
                  SELECT 1 FROM file_containers WHERE container_id = ?
              )
              AND NOT EXISTS (
                  SELECT 1 FROM container_children WHERE child_container_id = ?
              )
              AND NOT EXISTS (
                  SELECT 1 FROM container_children WHERE parent_container_id = ?
              )
            ",
            params![container_id, container_id, container_id, container_id],
        )
        .map_err(|e| format!("failed to delete orphaned container {container_id}: {e}"))?;
    }

    Ok(())
}

fn upsert_file_container(
    conn: &Connection,
    file_id: i64,
    filename: &str,
    source_path: &str,
) -> Result<ContainerUpsertOutcome, String> {
    let container_type = detect_container_type(filename);
    let source_created_unix_ms = conn
        .query_row(
            "SELECT source_created_unix_ms FROM files WHERE id = ?",
            [file_id],
            |row| row.get::<_, Option<i64>>(0),
        )
        .unwrap_or(None);

    let linked_container_id = conn
        .query_row(
            "SELECT container_id FROM file_containers WHERE file_id = ?",
            [file_id],
            |row| row.get::<_, i64>(0),
        )
        .ok();

    if let Some(container_id) = linked_container_id {
        conn.execute(
            "
            UPDATE containers
            SET container_type = ?, display_name = ?, source_path = ?, source_created_unix_ms = ?, updated_at = datetime('now')
            WHERE id = ?
            ",
            params![
                container_type,
                filename,
                source_path,
                source_created_unix_ms,
                container_id
            ],
        )
        .map_err(|e| format!("failed to update container {container_id}: {e}"))?;

        return Ok(ContainerUpsertOutcome {
            created: false,
            container_id,
        });
    }

    conn.execute(
        "
        INSERT INTO containers(container_type, display_name, source_path, source_created_unix_ms)
        VALUES (?, ?, ?, ?)
        ",
        params![container_type, filename, source_path, source_created_unix_ms],
    )
    .map_err(|e| format!("failed to insert container: {e}"))?;

    let container_id = conn.last_insert_rowid();
    conn.execute(
        "INSERT INTO file_containers(file_id, container_id) VALUES (?, ?)",
        params![file_id, container_id],
    )
    .map_err(|e| format!("failed to link file to container: {e}"))?;

    Ok(ContainerUpsertOutcome {
        created: true,
        container_id,
    })
}

fn upsert_group_container(
    conn: &Connection,
    container_type: &str,
    source_path: &str,
    display_name: &str,
    source_created_unix_ms: Option<i64>,
) -> Result<(i64, bool), String> {
    let existing_id = conn
        .query_row(
            "SELECT id FROM containers WHERE container_type = ? AND source_path = ?",
            params![container_type, source_path],
            |row| row.get::<_, i64>(0),
        )
        .ok();

    if let Some(id) = existing_id {
        conn.execute(
            "
            UPDATE containers
            SET display_name = ?, source_created_unix_ms = ?, updated_at = datetime('now')
            WHERE id = ?
            ",
            params![display_name, source_created_unix_ms, id],
        )
        .map_err(|e| format!("failed to update group container {id}: {e}"))?;
        return Ok((id, false));
    }

    conn.execute(
        "
        INSERT INTO containers(container_type, display_name, source_path, source_created_unix_ms)
        VALUES (?, ?, ?, ?)
        ",
        params![container_type, display_name, source_path, source_created_unix_ms],
    )
    .map_err(|e| format!("failed to insert group container: {e}"))?;

    Ok((conn.last_insert_rowid(), true))
}

fn insert_combined_container_child_links(
    conn: &Connection,
    parent_container_id: i64,
    child_container_ids: &[i64],
) -> Result<(), String> {
    let mut seen: HashSet<i64> = HashSet::new();

    for child_id in child_container_ids {
        if *child_id <= 0 || *child_id == parent_container_id || !seen.insert(*child_id) {
            continue;
        }

        let child_exists = conn
            .query_row(
                "SELECT 1 FROM containers WHERE id = ?",
                [child_id],
                |_| Ok(()),
            )
            .is_ok();

        if !child_exists {
            return Err(format!("child container {child_id} does not exist"));
        }

        conn.execute(
            "
            INSERT OR IGNORE INTO container_children(parent_container_id, child_container_id)
            VALUES (?, ?)
            ",
            params![parent_container_id, child_id],
        )
        .map_err(|e| {
            format!(
                "failed to link combined container {parent_container_id} to child {child_id}: {e}"
            )
        })?;
    }

    Ok(())
}

fn rebuild_combined_container_thumbnail_slots(
    conn: &Connection,
    container_id: i64,
    slot_limit: u32,
) -> Result<(), String> {
    conn.execute(
        "DELETE FROM container_thumbnails WHERE container_id = ?",
        [container_id],
    )
    .map_err(|e| {
        format!("failed to clear previous thumbnails for combined container {container_id}: {e}")
    })?;

    let mut stmt = conn
        .prepare(
            "
            SELECT ct.thumbnail_path
            FROM container_children cc
            INNER JOIN containers c ON c.id = cc.child_container_id
            INNER JOIN container_thumbnails ct ON ct.container_id = cc.child_container_id
            WHERE cc.parent_container_id = ?
            ORDER BY c.updated_at DESC, c.id DESC, ct.slot_index ASC
            LIMIT ?
            ",
        )
        .map_err(|e| {
            format!(
                "failed to prepare thumbnail aggregation query for combined container {container_id}: {e}"
            )
        })?;

    let rows = stmt
        .query_map(params![container_id, slot_limit], |row| row.get::<_, String>(0))
        .map_err(|e| {
            format!(
                "failed to query thumbnail aggregation rows for combined container {container_id}: {e}"
            )
        })?;

    let mut slot_index: i64 = 0;
    for row in rows {
        let thumb_path = row.map_err(|e| {
            format!(
                "failed to map thumbnail aggregation row for combined container {container_id}: {e}"
            )
        })?;
        upsert_container_thumbnail(conn, container_id, slot_index, &thumb_path)?;
        slot_index += 1;
    }

    Ok(())
}

fn is_image_extension(ext: &str) -> bool {
    matches!(ext, "jpg" | "jpeg" | "jpe" | "png" | "gif" | "webp" | "avif" | "bmp")
}

fn is_video_extension(ext: &str) -> bool {
    matches!(
        ext,
        "mp4"
            | "mkv"
            | "avi"
            | "webm"
            | "3gp"
            | "asf"
            | "divx"
            | "flv"
            | "m2t"
            | "m2ts"
            | "m4v"
            | "mov"
            | "mpeg"
            | "mpg"
            | "ogm"
            | "rm"
            | "swf"
            | "ts"
            | "vg2"
            | "wmv"
    )
}

fn rebuild_image_group_containers(conn: &Connection, folder_path: &str) -> Result<GroupRebuildResult, String> {
    let root = Path::new(folder_path).to_path_buf();

    let mut stmt = conn
        .prepare(
            "
                        SELECT c.id, f.path, COALESCE(f.source_created_unix_ms, CAST(strftime('%s', f.created_at) AS INTEGER) * 1000)
            FROM containers c
            INNER JOIN file_containers fc ON fc.container_id = c.id
            INNER JOIN files f ON f.id = fc.file_id
            WHERE c.container_type = 'image'
              AND f.path LIKE ?
            ",
        )
        .map_err(|e| format!("failed to prepare image container query: {e}"))?;

    let prefix = format!("{}%", folder_path);
    let rows = stmt
        .query_map([prefix], |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, Option<i64>>(2)?,
            ))
        })
        .map_err(|e| format!("failed to query image containers: {e}"))?;

    let mut image_children_by_dir: HashMap<PathBuf, Vec<(i64, Option<i64>)>> = HashMap::new();
    for row in rows {
        let (child_id, file_path, source_created_unix_ms) =
            row.map_err(|e| format!("failed to map image row: {e}"))?;
        let p = Path::new(&file_path);
        if let Some(parent) = p.parent() {
            image_children_by_dir
                .entry(parent.to_path_buf())
                .or_default()
                .push((child_id, source_created_unix_ms));
        }
    }

    if image_children_by_dir.is_empty() {
        return Ok(GroupRebuildResult { created: 0, updated: 0 });
    }

    let mut directory_has_subdirs: HashMap<PathBuf, bool> = HashMap::new();
    let mut dir_all_direct_files_are_images: HashMap<PathBuf, bool> = HashMap::new();

    let mut file_stmt = conn
        .prepare(
            "
            SELECT path
            FROM files
            WHERE path LIKE ?
            ",
        )
        .map_err(|e| format!("failed to prepare direct file query: {e}"))?;

    let file_rows = file_stmt
        .query_map([format!("{}%", folder_path)], |row| row.get::<_, String>(0))
        .map_err(|e| format!("failed to query direct files: {e}"))?;

    let mut direct_file_exts_by_dir: HashMap<PathBuf, Vec<String>> = HashMap::new();
    for row in file_rows {
        let path_text = row.map_err(|e| format!("failed to map file path row: {e}"))?;
        let p = Path::new(&path_text);
        if let Some(parent) = p.parent() {
            let ext = p
                .extension()
                .and_then(|v| v.to_str())
                .unwrap_or_default()
                .to_lowercase();
            direct_file_exts_by_dir
                .entry(parent.to_path_buf())
                .or_default()
                .push(ext);
        }
    }

    for (dir, exts) in &direct_file_exts_by_dir {
        let all_images = !exts.is_empty() && exts.iter().all(|ext| is_image_extension(ext));
        dir_all_direct_files_are_images.insert(dir.clone(), all_images);
    }

    let all_dirs: Vec<PathBuf> = image_children_by_dir.keys().cloned().collect();
    for dir in &all_dirs {
        let mut has_subdir = false;
        for candidate in &all_dirs {
            if candidate != dir && candidate.starts_with(dir) {
                let rel = candidate.strip_prefix(dir).ok();
                if let Some(r) = rel {
                    if r.components().count() >= 1 {
                        has_subdir = true;
                        break;
                    }
                }
            }
        }
        directory_has_subdirs.insert(dir.clone(), has_subdir);
    }

    let mut created = 0usize;
    let mut updated = 0usize;

    let mut managed_group_container_ids: HashSet<i64> = HashSet::new();

    for (dir, child_entries) in image_children_by_dir {
        if child_entries.is_empty() {
            continue;
        }

        if !dir.starts_with(&root) {
            continue;
        }

        let has_subdirs = directory_has_subdirs.get(&dir).copied().unwrap_or(false);
        let all_direct_files_are_images = dir_all_direct_files_are_images.get(&dir).copied().unwrap_or(false);

        let group_type = if !has_subdirs && all_direct_files_are_images {
            "image_folder"
        } else {
            "virtual_group"
        };

        let child_ids: Vec<i64> = child_entries.iter().map(|(child_id, _)| *child_id).collect();
        let image_folder_source_created_unix_ms =
            child_entries.iter().filter_map(|(_, source)| *source).min();
        let group_source_created_unix_ms = if group_type == "image_folder" {
            image_folder_source_created_unix_ms
        } else {
            None
        };

        let source_path = dir.to_string_lossy().to_string();
        let display_name = dir
            .file_name()
            .and_then(|v| v.to_str())
            .map(|v| v.to_string())
            .unwrap_or_else(|| source_path.clone());

        let (group_container_id, was_created) = upsert_group_container(
            conn,
            group_type,
            &source_path,
            &display_name,
            group_source_created_unix_ms,
        )?;
        managed_group_container_ids.insert(group_container_id);
        if was_created {
            created += 1;
        } else {
            updated += 1;
        }

        conn.execute(
            "DELETE FROM container_children WHERE parent_container_id = ?",
            [group_container_id],
        )
        .map_err(|e| format!("failed to clear child links for group container {group_container_id}: {e}"))?;

        for child_id in child_ids {
            conn.execute(
                "
                INSERT OR IGNORE INTO container_children(parent_container_id, child_container_id)
                VALUES (?, ?)
                ",
                params![group_container_id, child_id],
            )
            .map_err(|e| format!("failed to insert group child link: {e}"))?;
        }
    }

    if !managed_group_container_ids.is_empty() {
        let mut stale_stmt = conn
            .prepare(
                "
                SELECT id
                FROM containers
                WHERE source_path LIKE ?
                  AND container_type IN ('image_folder', 'virtual_group')
                ",
            )
            .map_err(|e| format!("failed to prepare stale group query: {e}"))?;

        let stale_rows = stale_stmt
            .query_map([format!("{}%", folder_path)], |row| row.get::<_, i64>(0))
            .map_err(|e| format!("failed to query stale groups: {e}"))?;

        for row in stale_rows {
            let id = row.map_err(|e| format!("failed to map stale group row: {e}"))?;
            if !managed_group_container_ids.contains(&id) {
                conn.execute("DELETE FROM containers WHERE id = ?", [id])
                    .map_err(|e| format!("failed to delete stale group container {id}: {e}"))?;
            }
        }
    }

    Ok(GroupRebuildResult { created, updated })
}

fn rebuild_group_container_thumbnail_slots(
    conn: &Connection,
    folder_path: &str,
    max_slots: i64,
) -> Result<(), String> {
    if max_slots <= 0 {
        return Ok(());
    }

    let mut parents_stmt = conn
        .prepare(
            "
            SELECT id
            FROM containers
            WHERE source_path LIKE ?
              AND container_type IN ('image_folder', 'virtual_group')
            ",
        )
        .map_err(|e| format!("failed to prepare group parent query: {e}"))?;

    let parent_rows = parents_stmt
        .query_map([format!("{}%", folder_path)], |row| row.get::<_, i64>(0))
        .map_err(|e| format!("failed to query group parents: {e}"))?;

    let mut child_thumb_stmt = conn
        .prepare(
            "
            SELECT ct.thumbnail_path
            FROM container_children cc
            INNER JOIN container_thumbnails ct ON ct.container_id = cc.child_container_id
            WHERE cc.parent_container_id = ?
              AND ct.slot_index = 0
            ORDER BY cc.child_container_id ASC
            ",
        )
        .map_err(|e| format!("failed to prepare child thumbnail query: {e}"))?;

    for parent_row in parent_rows {
        let parent_id = parent_row.map_err(|e| format!("failed to map group parent row: {e}"))?;

        let child_thumb_rows = child_thumb_stmt
            .query_map([parent_id], |row| row.get::<_, String>(0))
            .map_err(|e| format!("failed to query child thumbnails for parent {parent_id}: {e}"))?;

        let mut thumb_paths = Vec::new();
        for row in child_thumb_rows {
            let path = row.map_err(|e| format!("failed to map child thumbnail row: {e}"))?;
            if !path.trim().is_empty() {
                thumb_paths.push(path);
            }
            if thumb_paths.len() as i64 >= max_slots {
                break;
            }
        }

        conn.execute(
            "DELETE FROM container_thumbnails WHERE container_id = ?",
            [parent_id],
        )
        .map_err(|e| format!("failed to clear group thumbnails for {parent_id}: {e}"))?;

        for (idx, path) in thumb_paths.into_iter().enumerate() {
            let slot = idx as i64;
            conn.execute(
                "
                INSERT INTO container_thumbnails(container_id, slot_index, thumbnail_path, created_at, updated_at)
                VALUES (?, ?, ?, datetime('now'), datetime('now'))
                ",
                params![parent_id, slot, path],
            )
            .map_err(|e| format!("failed to insert group thumbnail slot {slot} for {parent_id}: {e}"))?;
        }
    }

    Ok(())
}

fn collect_registration_file_entries(
    root: &Path,
    discovery_mode: &RegisterDiscoveryMode,
) -> Result<(Vec<walkdir::DirEntry>, usize), String> {
    let collect_entries = || {
        WalkDir::new(root)
            .into_iter()
            .filter_map(Result::ok)
            .filter(|entry| entry.file_type().is_file())
            .collect::<Vec<_>>()
    };

    match discovery_mode {
        RegisterDiscoveryMode::SinglePass => {
            let entries = collect_entries();
            let total = entries.len();
            Ok((entries, total))
        }
        RegisterDiscoveryMode::DoublePass => {
            let total = WalkDir::new(root)
                .into_iter()
                .filter_map(Result::ok)
                .filter(|entry| entry.file_type().is_file())
                .count();
            let entries = collect_entries();
            Ok((entries, total))
        }
    }
}

fn hash_file<F>(
    path: &Path,
    cancel_flag: &Arc<AtomicBool>,
    chunk_size_bytes: usize,
    mut on_progress: F,
) -> Result<String, String>
where
    F: FnMut(u64),
{
    let mut file = File::open(path).map_err(|e| format!("failed to open file {:?}: {e}", path))?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0u8; chunk_size_bytes.max(1024)];
    let mut processed: u64 = 0;

    loop {
        if cancel_flag.load(Ordering::Relaxed) {
            return Err(REGISTER_CANCELLED.to_string());
        }
        let n = file
            .read(&mut buffer)
            .map_err(|e| format!("failed to read file {:?}: {e}", path))?;
        if n == 0 {
            break;
        }
        processed = processed.saturating_add(n as u64);
        on_progress(processed);
        hasher.update(&buffer[..n]);
    }

    Ok(hex::encode(hasher.finalize()))
}

fn elapsed_ms(start: Instant) -> u64 {
    u64::try_from(start.elapsed().as_millis()).unwrap_or(u64::MAX)
}

fn system_time_to_unix_ms(value: std::time::SystemTime) -> Option<i64> {
    let duration = value.duration_since(std::time::UNIX_EPOCH).ok()?;
    i64::try_from(duration.as_millis()).ok()
}

fn detect_file_source_created_at(metadata: &std::fs::Metadata) -> FileSourceCreatedAt {
    if let Ok(created) = metadata.created() {
        if let Some(unix_ms) = system_time_to_unix_ms(created) {
            return FileSourceCreatedAt {
                unix_ms: Some(unix_ms),
                source: "filesystem_created",
            };
        }
    }

    if let Ok(modified) = metadata.modified() {
        if let Some(unix_ms) = system_time_to_unix_ms(modified) {
            return FileSourceCreatedAt {
                unix_ms: Some(unix_ms),
                source: "filesystem_modified_fallback",
            };
        }
    }

    FileSourceCreatedAt {
        unix_ms: None,
        source: "unknown",
    }
}

fn detect_file_source_modified_at(metadata: &std::fs::Metadata) -> Option<i64> {
    metadata.modified().ok().and_then(system_time_to_unix_ms)
}

fn load_existing_file_hints_for_folder(
    conn: &Connection,
    folder_path: &str,
) -> Result<HashMap<String, ExistingFileHint>, String> {
    let mut stmt = conn
        .prepare(
            "
            SELECT path, size, source_modified_unix_ms
            FROM files
            WHERE path LIKE ?
            ",
        )
        .map_err(|e| format!("failed to prepare existing file hint query: {e}"))?;

    let rows = stmt
        .query_map([format!("{folder_path}%")], |row| {
            Ok((
                row.get::<_, String>(0)?,
                ExistingFileHint {
                    size: row.get::<_, i64>(1)?,
                    source_modified_unix_ms: row.get::<_, Option<i64>>(2)?,
                },
            ))
        })
        .map_err(|e| format!("failed to query existing file hints: {e}"))?;

    let mut hints = HashMap::new();
    for row in rows {
        let (path, hint) = row.map_err(|e| format!("failed to map existing file hint row: {e}"))?;
        hints.insert(path, hint);
    }

    Ok(hints)
}

fn existing_file_matches_unchanged_hint_from_map(
    hints: &HashMap<String, ExistingFileHint>,
    path_text: &str,
    size: i64,
    source_modified_unix_ms: Option<i64>,
) -> bool {
    let Some(source_modified_unix_ms) = source_modified_unix_ms else {
        return false;
    };

    let Some(stored) = hints.get(path_text) else {
        return false;
    };

    stored.size == size && stored.source_modified_unix_ms == Some(source_modified_unix_ms)
}

#[cfg(test)]
fn existing_file_matches_unchanged_hint(
    conn: &Connection,
    path_text: &str,
    size: i64,
    source_modified_unix_ms: Option<i64>,
) -> Result<bool, String> {
    let Some(source_modified_unix_ms) = source_modified_unix_ms else {
        return Ok(false);
    };

    let existing = conn
        .query_row(
            "
            SELECT size, source_modified_unix_ms
            FROM files
            WHERE path = ?
            LIMIT 1
            ",
            [path_text],
            |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, Option<i64>>(1)?,
                ))
            },
        );

    match existing {
        Ok((stored_size, stored_modified)) => {
            Ok(stored_size == size && stored_modified == Some(source_modified_unix_ms))
        }
        Err(rusqlite::Error::QueryReturnedNoRows) => Ok(false),
        Err(e) => Err(format!("failed to check unchanged file shortcut candidate: {e}")),
    }
}

fn to_i64_saturated(value: u64) -> i64 {
    i64::try_from(value).unwrap_or(i64::MAX)
}

fn record_registration_benchmark_run(
    conn: &Connection,
    folder_path: &str,
    result: &RegisterResult,
) -> Result<(), String> {
    conn.execute(
        "
        INSERT INTO registration_benchmark_runs (
            folder_path,
            scanned_files,
            inserted_files,
            updated_paths,
            skipped_files,
            hashed_bytes,
            discovery_elapsed_ms,
            processing_elapsed_ms,
            postprocess_elapsed_ms,
            total_elapsed_ms
        )
        VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
        ",
        params![
            folder_path,
            i64::try_from(result.scanned_files).unwrap_or(i64::MAX),
            i64::try_from(result.inserted_files).unwrap_or(i64::MAX),
            i64::try_from(result.updated_paths).unwrap_or(i64::MAX),
            i64::try_from(result.skipped_files).unwrap_or(i64::MAX),
            to_i64_saturated(result.hashed_bytes),
            to_i64_saturated(result.discovery_elapsed_ms),
            to_i64_saturated(result.processing_elapsed_ms),
            to_i64_saturated(result.postprocess_elapsed_ms),
            to_i64_saturated(result.total_elapsed_ms),
        ],
    )
    .map_err(|e| format!("failed to store registration benchmark run: {e}"))?;

    Ok(())
}

fn list_registration_benchmarks_for_connection(
    conn: &Connection,
    limit: u32,
) -> Result<Vec<RegistrationBenchmarkRecord>, String> {
    let cap = limit.min(1000).max(1);
    let mut stmt = conn
        .prepare(
            "
            SELECT
                id,
                folder_path,
                scanned_files,
                inserted_files,
                updated_paths,
                skipped_files,
                hashed_bytes,
                discovery_elapsed_ms,
                processing_elapsed_ms,
                postprocess_elapsed_ms,
                total_elapsed_ms,
                created_at
            FROM registration_benchmark_runs
            ORDER BY id DESC
            LIMIT ?
            ",
        )
        .map_err(|e| format!("failed to prepare registration benchmark list query: {e}"))?;

    let rows = stmt
        .query_map([cap], |row| {
            Ok(RegistrationBenchmarkRecord {
                id: row.get(0)?,
                folder_path: row.get(1)?,
                scanned_files: row.get(2)?,
                inserted_files: row.get(3)?,
                updated_paths: row.get(4)?,
                skipped_files: row.get(5)?,
                hashed_bytes: row.get(6)?,
                discovery_elapsed_ms: row.get(7)?,
                processing_elapsed_ms: row.get(8)?,
                postprocess_elapsed_ms: row.get(9)?,
                total_elapsed_ms: row.get(10)?,
                created_at: row.get(11)?,
            })
        })
        .map_err(|e| format!("failed to query registration benchmark runs: {e}"))?;

    let mut records = Vec::new();
    for row in rows {
        records.push(
            row.map_err(|e| format!("failed to map registration benchmark run row: {e}"))?,
        );
    }

    Ok(records)
}

fn emit_register_progress(app: &tauri::AppHandle, progress: &RegisterProgress) {
    let _ = app.emit("register-progress", progress.clone());
}

fn emit_thumbnail_job_progress(app: &tauri::AppHandle, progress: &ThumbnailJobProgress) {
    let _ = app.emit(THUMBNAIL_JOB_PROGRESS_EVENT, progress.clone());
}

impl ThumbnailJobQueue {
    fn enqueue_job(
        &self,
        folder_path: String,
        tasks: Vec<BackgroundThumbnailTask>,
    ) -> Result<Option<u64>, String> {
        if tasks.is_empty() {
            return Ok(None);
        }

        let id = self
            .inner
            .next_job_id
            .fetch_add(1, Ordering::Relaxed)
            .saturating_add(1);

        let mut jobs = self
            .inner
            .jobs
            .lock()
            .map_err(|_| "failed to lock thumbnail job queue".to_string())?;
        jobs.push_back(ThumbnailJob {
            id,
            folder_path,
            tasks,
        });
        Ok(Some(id))
    }

    fn pop_job(&self) -> Option<ThumbnailJob> {
        let mut jobs = self.inner.jobs.lock().ok()?;
        jobs.pop_front()
    }

    fn ensure_worker(&self, app: tauri::AppHandle) {
        if self
            .inner
            .worker_running
            .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .is_err()
        {
            return;
        }

        let queue = self.clone();
        tauri::async_runtime::spawn(async move {
            let app_handle = app.clone();
            let queue_for_worker = queue.clone();
            let _ = tauri::async_runtime::spawn_blocking(move || {
                while let Some(job) = queue_for_worker.pop_job() {
                    process_thumbnail_job(&app_handle, job);
                }
            })
            .await;

            queue.inner.worker_running.store(false, Ordering::SeqCst);

            let has_pending = queue
                .inner
                .jobs
                .lock()
                .map(|jobs| !jobs.is_empty())
                .unwrap_or(false);
            if has_pending {
                queue.ensure_worker(app);
            }
        });
    }
}

fn enqueue_thumbnail_task(
    tasks: &mut Vec<BackgroundThumbnailTask>,
    file_id: i64,
    container_id: i64,
    path_text: &str,
    hash: &str,
    size_i64: i64,
    filename: &str,
) {
    let kind = if let Some(v) = detect_thumbnailable_kind(filename) {
        if v == "video" {
            Some(ThumbnailTaskKind::Video)
        } else {
            Some(ThumbnailTaskKind::Image)
        }
    } else if detect_container_type(filename) == "archive" {
        Some(ThumbnailTaskKind::Archive)
    } else {
        None
    };

    if let Some(kind) = kind {
        tasks.push(BackgroundThumbnailTask::Generate(ThumbnailFileTask {
            file_id,
            container_id,
            file_path: path_text.to_string(),
            file_hash: hash.to_string(),
            file_size: size_i64,
            kind,
        }));
    }
}

fn background_fail_marker_for_debug() -> Option<String> {
    if !cfg!(debug_assertions) {
        return None;
    }

    let marker = std::env::var("THUMBS_BG_FAIL_MARKER")
        .unwrap_or_else(|_| DEFAULT_BG_FAIL_MARKER.to_string())
        .trim()
        .to_string();

    if marker.is_empty() {
        None
    } else {
        Some(marker)
    }
}

fn injected_background_task_error(file_path: &str) -> Option<String> {
    let marker = background_fail_marker_for_debug()?;
    let path_lower = file_path.to_ascii_lowercase();
    let marker_lower = marker.to_ascii_lowercase();
    if path_lower.contains(&marker_lower) {
        Some(format!(
            "injected background thumbnail failure for testing (marker: {marker})"
        ))
    } else {
        None
    }
}

fn process_archive_thumbnails_and_virtual_hierarchy(
    app: &tauri::AppHandle,
    conn: &Connection,
    task: &ThumbnailFileTask,
) -> Result<(), String> {
    let (extract_dir, extractor) = match extract_archive_to_temp_dir(
        app,
        &task.file_path,
        &task.file_hash,
        task.file_size,
    )? {
        ArchiveExtractOutcome::Extracted { dir, extractor } => (dir, extractor),
        ArchiveExtractOutcome::Skipped(reason) => return Err(reason),
    };

    // Scan archive root images before virtual-hierarchy traversal creates `__nested_archives`.
    let (slots, skip_reason) = generate_archive_thumbnail_set_from_extracted_dir(
        app,
        extract_dir.path(),
        &task.file_hash,
        task.file_size,
        16,
    )?;

    if !slots.is_empty() {
        for (slot_index, thumb_path) in &slots {
            let _ = upsert_container_thumbnail(conn, task.container_id, *slot_index, thumb_path)?;
        }
        if let Some((_, primary)) = slots.first() {
            let _ = upsert_thumbnail(conn, task.file_id, primary)?;
        }
    }

    let virtual_node_count = rebuild_archive_virtual_hierarchy_from_extracted_dir(
        app,
        conn,
        task.container_id,
        &task.file_path,
        &task.file_hash,
        task.file_size,
        extractor,
        extract_dir.path(),
    )?;

    if slots.is_empty() && virtual_node_count == 0 {
        return Err(skip_reason.unwrap_or_else(|| "no archive thumbnails generated".to_string()));
    }

    Ok(())
}

fn process_thumbnail_file_task(
    app: &tauri::AppHandle,
    conn: &Connection,
    task: &ThumbnailFileTask,
) -> Result<(), String> {
    if let Some(err) = injected_background_task_error(&task.file_path) {
        return Err(err);
    }

    if !Path::new(&task.file_path).exists() {
        return Err("source file does not exist".to_string());
    }

    match task.kind {
        ThumbnailTaskKind::Video => {
            let slots = generate_video_thumbnail_set(
                app,
                &task.file_path,
                &task.file_hash,
                task.file_size,
                16,
            )?;
            if slots.is_empty() {
                return Err("no video thumbnails generated".to_string());
            }
            for (slot_index, thumb_path) in &slots {
                let _ = upsert_container_thumbnail(conn, task.container_id, *slot_index, thumb_path)?;
            }
            if let Some((_, primary)) = slots.first() {
                let _ = upsert_thumbnail(conn, task.file_id, primary)?;
            }
        }
        ThumbnailTaskKind::Image => {
            if let Some(thumbnail_path) = generate_thumbnail_for_file(
                app,
                &task.file_path,
                &task.file_hash,
                task.file_size,
                "image",
            )? {
                let _ = upsert_thumbnail(conn, task.file_id, &thumbnail_path)?;
                let _ = upsert_container_thumbnail(conn, task.container_id, 0, &thumbnail_path)?;
            } else {
                return Err("no image thumbnail generated".to_string());
            }
        }
        ThumbnailTaskKind::Archive => {
            process_archive_thumbnails_and_virtual_hierarchy(app, conn, task)?;
        }
    }

    conn.execute(
        "UPDATE containers SET updated_at = datetime('now') WHERE id = ?",
        [task.container_id],
    )
    .map_err(|e| {
        format!(
            "failed to update container timestamp for {}: {e}",
            task.container_id
        )
    })?;

    Ok(())
}

fn process_thumbnail_job(app: &tauri::AppHandle, job: ThumbnailJob) {
    let total_tasks = job.tasks.len();
    let mut completed_tasks = 0usize;
    let mut succeeded_tasks = 0usize;
    let mut failed_tasks = 0usize;
    let mut last_error_message: Option<String> = None;

    let conn = match open_db(app) {
        Ok(conn) => conn,
        Err(err) => {
            emit_thumbnail_job_progress(
                app,
                &ThumbnailJobProgress {
                    job_id: job.id,
                    folder_path: job.folder_path,
                    total_tasks,
                    completed_tasks: total_tasks,
                    succeeded_tasks: 0,
                    failed_tasks: total_tasks,
                    current_item: None,
                    last_error: Some(err),
                    done: true,
                },
            );
            return;
        }
    };

    emit_thumbnail_job_progress(
        app,
        &ThumbnailJobProgress {
            job_id: job.id,
            folder_path: job.folder_path.clone(),
            total_tasks,
            completed_tasks,
            succeeded_tasks,
            failed_tasks,
            current_item: None,
            last_error: None,
            done: false,
        },
    );

    for task in job.tasks {
        let current_item = match &task {
            BackgroundThumbnailTask::Generate(file_task) => Some(file_task.file_path.clone()),
            BackgroundThumbnailTask::RebuildGroups { folder_path, .. } => {
                Some(format!("rebuild_group_thumbnails:{folder_path}"))
            }
        };

        let task_result = match task {
            BackgroundThumbnailTask::Generate(file_task) => {
                process_thumbnail_file_task(app, &conn, &file_task)
            }
            BackgroundThumbnailTask::RebuildGroups {
                folder_path,
                max_slots,
            } => rebuild_group_container_thumbnail_slots(&conn, &folder_path, max_slots),
        };

        completed_tasks += 1;
        if let Err(err) = task_result {
            failed_tasks += 1;
            last_error_message = Some(err);
        } else {
            succeeded_tasks += 1;
        }

        emit_thumbnail_job_progress(
            app,
            &ThumbnailJobProgress {
                job_id: job.id,
                folder_path: job.folder_path.clone(),
                total_tasks,
                completed_tasks,
                succeeded_tasks,
                failed_tasks,
                current_item,
                last_error: last_error_message.clone(),
                done: completed_tasks >= total_tasks,
            },
        );
    }
}

fn find_moved_file_candidate(
    conn: &Connection,
    hash: &str,
    size: i64,
    current_path: &str,
) -> Result<Option<i64>, String> {
    let mut stmt = conn
        .prepare(
            "
            SELECT id, path
            FROM files
            WHERE hash = ? AND size = ? AND path != ?
            ORDER BY updated_at DESC, id DESC
            ",
        )
        .map_err(|e| format!("failed to prepare moved-file candidate query: {e}"))?;

    let rows = stmt
        .query_map(params![hash, size, current_path], |row| {
            Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?))
        })
        .map_err(|e| format!("failed to query moved-file candidates: {e}"))?;

    for row in rows {
        let (candidate_id, candidate_path) =
            row.map_err(|e| format!("failed to map moved-file candidate row: {e}"))?;
        if !Path::new(&candidate_path).exists() {
            return Ok(Some(candidate_id));
        }
    }

    Ok(None)
}

fn register_folder_blocking(
    app: &tauri::AppHandle,
    folder_path: &str,
    cancel_flag: Arc<AtomicBool>,
    perf_options: &RegistrationPerfOptions,
) -> Result<RegisterBlockingOutcome, String> {
    let registration_started = Instant::now();
    let path = Path::new(folder_path);
    if !path.exists() || !path.is_dir() {
        return Err("folder_path does not exist or is not a directory".to_string());
    }

    let mut conn = open_db(app)?;
    let mut tx = conn
        .transaction()
        .map_err(|e| format!("failed to start registration transaction: {e}"))?;
    let mut batch_count: usize = 0;

    let discovery_started = Instant::now();
    let (file_entries, total_files) =
        collect_registration_file_entries(path, &perf_options.discovery_mode)?;
    let discovery_elapsed_ms = elapsed_ms(discovery_started);
    let existing_file_hints = if matches!(
        perf_options.unchanged_file_mode,
        UnchangedFileMode::SkipPathSizeAndModifiedMatch
    ) {
        Some(load_existing_file_hints_for_folder(&tx, folder_path)?)
    } else {
        None
    };

    let mut result = RegisterResult {
        scanned_files: 0,
        inserted_files: 0,
        updated_paths: 0,
        skipped_files: 0,
        created_containers: 0,
        updated_containers: 0,
        created_group_containers: 0,
        updated_group_containers: 0,
        created_thumbnails: 0,
        updated_thumbnails: 0,
        queued_thumbnail_tasks: 0,
        background_job_id: None,
        canceled: false,
        hashed_bytes: 0,
        discovery_elapsed_ms,
        processing_elapsed_ms: 0,
        postprocess_elapsed_ms: 0,
        total_elapsed_ms: 0,
    };

    let mut thumbnail_tasks: Vec<BackgroundThumbnailTask> = Vec::new();
    let processing_started = Instant::now();

    emit_register_progress(
        app,
        &RegisterProgress {
            folder_path: folder_path.to_string(),
            total_files,
            scanned_files: 0,
            inserted_files: 0,
            updated_paths: 0,
            skipped_files: 0,
            current_file_path: None,
            current_file_size_bytes: 0,
            current_file_processed_bytes: 0,
            canceled: false,
            done: false,
        },
    );

    for entry in file_entries {

        if cancel_flag.load(Ordering::Relaxed) {
            result.canceled = true;
            break;
        }

        result.scanned_files += 1;
        let file_path = entry.path();
        let metadata = match entry.metadata() {
            Ok(meta) => meta,
            Err(_) => {
                result.skipped_files += 1;
                continue;
            }
        };

        let size_i64 = match i64::try_from(metadata.len()) {
            Ok(v) => v,
            Err(_) => {
                result.skipped_files += 1;
                continue;
            }
        };

        let size_u64 = metadata.len();
        let current_file_path = file_path.to_string_lossy().to_string();
        let source_created = detect_file_source_created_at(&metadata);
        let source_modified_unix_ms = detect_file_source_modified_at(&metadata);
        let path_text = current_file_path.clone();
        let filename = file_path
            .file_name()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_else(|| path_text.clone());

        emit_register_progress(
            app,
            &RegisterProgress {
                folder_path: folder_path.to_string(),
                total_files,
                scanned_files: result.scanned_files,
                inserted_files: result.inserted_files,
                updated_paths: result.updated_paths,
                skipped_files: result.skipped_files,
                current_file_path: Some(current_file_path.clone()),
                current_file_size_bytes: size_u64,
                current_file_processed_bytes: 0,
                canceled: false,
                done: false,
            },
        );

        if matches!(
            perf_options.unchanged_file_mode,
            UnchangedFileMode::SkipPathSizeAndModifiedMatch
        ) && existing_file_hints.as_ref().is_some_and(|hints| {
            existing_file_matches_unchanged_hint_from_map(
                hints,
                &path_text,
                size_i64,
                source_modified_unix_ms,
            )
        })
        {
            if result.scanned_files % 25 == 0 || result.scanned_files == total_files {
                emit_register_progress(
                    app,
                    &RegisterProgress {
                        folder_path: folder_path.to_string(),
                        total_files,
                        scanned_files: result.scanned_files,
                        inserted_files: result.inserted_files,
                        updated_paths: result.updated_paths,
                        skipped_files: result.skipped_files,
                        current_file_path: Some(current_file_path.clone()),
                        current_file_size_bytes: size_u64,
                        current_file_processed_bytes: size_u64,
                        canceled: false,
                        done: false,
                    },
                );
            }
            continue;
        }

        let mut last_file_emit_bytes: u64 = 0;
        let mut file_hashed_bytes: u64 = 0;
        let hash = match hash_file(
            file_path,
            &cancel_flag,
            perf_options.hash_chunk_bytes,
            |processed_bytes| {
            file_hashed_bytes = processed_bytes;
            // Emit every 1 MiB or at file completion to avoid event flooding.
            if processed_bytes.saturating_sub(last_file_emit_bytes) >= 1_048_576 || processed_bytes >= size_u64 {
                last_file_emit_bytes = processed_bytes;
                emit_register_progress(
                    app,
                    &RegisterProgress {
                        folder_path: folder_path.to_string(),
                        total_files,
                        scanned_files: result.scanned_files,
                        inserted_files: result.inserted_files,
                        updated_paths: result.updated_paths,
                        skipped_files: result.skipped_files,
                        current_file_path: Some(current_file_path.clone()),
                        current_file_size_bytes: size_u64,
                        current_file_processed_bytes: processed_bytes,
                        canceled: false,
                        done: false,
                    },
                );
            }
        },
        ) {
            Ok(v) => v,
            Err(err) if err == REGISTER_CANCELLED => {
                result.canceled = true;
                break;
            }
            Err(_) => {
                result.skipped_files += 1;
                continue;
            }
        };
        result.hashed_bytes = result.hashed_bytes.saturating_add(file_hashed_bytes);

        let moved_file_id = find_moved_file_candidate(&tx, &hash, size_i64, &path_text)?;

        if let Some(moved_file_id) = moved_file_id {
            tx.execute(
                "
                UPDATE files
                SET path = ?, filename = ?, source_modified_unix_ms = ?, updated_at = datetime('now')
                WHERE id = ?
                ",
                params![path_text, filename, source_modified_unix_ms, moved_file_id],
            )
            .map_err(|e| format!("failed to update moved file path for id {moved_file_id}: {e}"))?;

            result.updated_paths += 1;
            let outcome = upsert_file_container(&tx, moved_file_id, &filename, &path_text)?;
            if outcome.created {
                result.created_containers += 1;
            } else {
                result.updated_containers += 1;
            }

            enqueue_thumbnail_task(
                &mut thumbnail_tasks,
                moved_file_id,
                outcome.container_id,
                &path_text,
                &hash,
                size_i64,
                &filename,
            );

            batch_count = batch_count.saturating_add(1);
            if batch_count >= 64 {
                tx.commit()
                    .map_err(|e| format!("failed to commit registration batch: {e}"))?;
                tx = conn
                    .transaction()
                    .map_err(|e| format!("failed to start registration transaction: {e}"))?;
                batch_count = 0;
            }
            continue;
        }

        let inserted = tx
            .execute(
                "
                INSERT OR IGNORE INTO files (
                    hash,
                    size,
                    path,
                    filename,
                    source_created_unix_ms,
                    source_created_source,
                    source_modified_unix_ms
                )
                VALUES (?, ?, ?, ?, ?, ?, ?)
                ",
                params![
                    hash,
                    size_i64,
                    path_text,
                    filename,
                    source_created.unix_ms,
                    source_created.source,
                    source_modified_unix_ms
                ],
            )
            .map_err(|e| format!("failed to insert file: {e}"))?;

        if inserted > 0 {
            result.inserted_files += 1;

            let inserted_file_id = tx.last_insert_rowid();
            let outcome = upsert_file_container(&tx, inserted_file_id, &filename, &path_text)?;
            if outcome.created {
                result.created_containers += 1;
            } else {
                result.updated_containers += 1;
            }

            enqueue_thumbnail_task(
                &mut thumbnail_tasks,
                inserted_file_id,
                outcome.container_id,
                &path_text,
                &hash,
                size_i64,
                &filename,
            );
        }

        batch_count = batch_count.saturating_add(1);
        if batch_count >= 64 {
            tx.commit()
                .map_err(|e| format!("failed to commit registration batch: {e}"))?;
            tx = conn
                .transaction()
                .map_err(|e| format!("failed to start registration transaction: {e}"))?;
            batch_count = 0;
        }

        if result.scanned_files % 25 == 0 || result.scanned_files == total_files {
            emit_register_progress(
                app,
                &RegisterProgress {
                    folder_path: folder_path.to_string(),
                    total_files,
                    scanned_files: result.scanned_files,
                    inserted_files: result.inserted_files,
                    updated_paths: result.updated_paths,
                    skipped_files: result.skipped_files,
                    current_file_path: Some(current_file_path.clone()),
                    current_file_size_bytes: size_u64,
                    current_file_processed_bytes: size_u64,
                    canceled: false,
                    done: false,
                },
            );
        }
    }

    tx.commit()
        .map_err(|e| format!("failed to commit final registration batch: {e}"))?;

    result.processing_elapsed_ms = elapsed_ms(processing_started);

    if result.canceled {
        thumbnail_tasks.clear();
    }

    emit_register_progress(
        app,
        &RegisterProgress {
            folder_path: folder_path.to_string(),
            total_files,
            scanned_files: result.scanned_files,
            inserted_files: result.inserted_files,
            updated_paths: result.updated_paths,
            skipped_files: result.skipped_files,
            current_file_path: None,
            current_file_size_bytes: 0,
            current_file_processed_bytes: 0,
            canceled: result.canceled,
            done: true,
        },
    );

    let postprocess_started = Instant::now();
    let should_rebuild_groups = result.inserted_files > 0 || result.updated_paths > 0;
    if !result.canceled && should_rebuild_groups {
        let grouping = rebuild_image_group_containers(&conn, folder_path)?;
        result.created_group_containers = grouping.created;
        result.updated_group_containers = grouping.updated;
        if thumbnail_tasks.is_empty() {
            rebuild_group_container_thumbnail_slots(&conn, folder_path, 16)?;
        } else {
            thumbnail_tasks.push(BackgroundThumbnailTask::RebuildGroups {
                folder_path: folder_path.to_string(),
                max_slots: 16,
            });
        }
    }
    result.postprocess_elapsed_ms = elapsed_ms(postprocess_started);
    result.queued_thumbnail_tasks = thumbnail_tasks.len();
    result.total_elapsed_ms = elapsed_ms(registration_started);

    if let Err(err) = record_registration_benchmark_run(&conn, folder_path, &result) {
        eprintln!(
            "failed to record registration benchmark run for {}: {}",
            folder_path, err
        );
    }

    Ok(RegisterBlockingOutcome {
        result,
        thumbnail_tasks,
    })
}

#[tauri::command]
fn get_archive_traversal_depth(app: tauri::AppHandle) -> Result<u32, String> {
    let conn = open_db(&app)?;
    Ok(archive_traversal_depth_for_connection(&conn)? as u32)
}

#[tauri::command]
fn set_archive_traversal_depth(app: tauri::AppHandle, depth: u32) -> Result<u32, String> {
    let conn = open_db(&app)?;
    Ok(set_archive_traversal_depth_for_connection(&conn, depth as usize)? as u32)
}

#[tauri::command]
fn list_recent_containers(
    app: tauri::AppHandle,
    limit: Option<u32>,
) -> Result<Vec<ContainerRecord>, String> {
    let conn = open_db(&app)?;
    list_recent_containers_for_connection(&conn, limit)
}

fn list_recent_containers_for_connection(
    conn: &Connection,
    limit: Option<u32>,
) -> Result<Vec<ContainerRecord>, String> {
    let cap = limit.unwrap_or(25).min(250);

    let mut stmt = conn
        .prepare(
            "
            SELECT
                c.id,
                c.container_type,
                c.display_name,
                c.source_path,
                c.updated_at,
                CASE
                    WHEN c.container_type = 'combined' THEN COALESCE(ccm.include_children_in_search, 1)
                    ELSE NULL
                END AS include_children_in_search
            FROM containers AS c
            LEFT JOIN combined_container_meta ccm ON ccm.container_id = c.id
            WHERE c.container_type != 'archive_virtual'
            ORDER BY
                CASE
                    WHEN c.container_type = 'archive'
                        AND NOT EXISTS (
                            SELECT 1
                            FROM container_thumbnails ct
                            WHERE ct.container_id = c.id
                            LIMIT 1 OFFSET 15
                        )
                    THEN 0
                    ELSE 1
                END ASC,
                c.updated_at DESC,
                c.id DESC
            LIMIT ?
            ",
        )
        .map_err(|e| format!("failed to prepare container list query: {e}"))?;

    let rows = stmt
        .query_map([cap], |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?,
                row.get::<_, String>(4)?,
                row.get::<_, Option<i64>>(5)?,
            ))
        })
        .map_err(|e| format!("failed to query containers: {e}"))?;

    let mut base_rows: Vec<(i64, String, String, String, String, Option<i64>)> = Vec::new();
    for row in rows {
        base_rows.push(row.map_err(|e| format!("failed to map container row: {e}"))?);
    }

    if base_rows.is_empty() {
        return Ok(Vec::new());
    }

    let placeholders = vec!["?"; base_rows.len()].join(",");
    let count_sql = format!(
        "
        SELECT parent_container_id, COUNT(*) AS child_count
        FROM container_children
        WHERE parent_container_id IN ({placeholders})
        GROUP BY parent_container_id
        "
    );
    let count_params: Vec<Value> = base_rows.iter().map(|(id, ..)| Value::Integer(*id)).collect();
    let mut count_stmt = conn
        .prepare(&count_sql)
        .map_err(|e| format!("failed to prepare recent-container child-count query: {e}"))?;
    let count_rows = count_stmt
        .query_map(params_from_iter(count_params.iter()), |row| {
            Ok((row.get::<_, i64>(0)?, row.get::<_, i64>(1)?))
        })
        .map_err(|e| format!("failed to query recent-container child counts: {e}"))?;

    let mut child_count_by_id: HashMap<i64, i64> = HashMap::new();
    for row in count_rows {
        let (container_id, child_count) =
            row.map_err(|e| format!("failed to map recent-container child-count row: {e}"))?;
        child_count_by_id.insert(container_id, child_count);
    }

    let out = base_rows
        .into_iter()
        .map(
            |(id, container_type, display_name, source_path, updated_at, include_children)| {
                ContainerRecord {
                    id,
                    container_type,
                    display_name,
                    source_path,
                    updated_at,
                    child_count: child_count_by_id.get(&id).copied().unwrap_or(0),
                    include_children_in_search: include_children.map(|v| v != 0),
                }
            },
        )
        .collect();

    Ok(out)
}

#[tauri::command]
fn list_container_children(
    app: tauri::AppHandle,
    container_id: i64,
) -> Result<Vec<ContainerChildRecord>, String> {
    let conn = open_db(&app)?;
    list_container_children_for_connection(&conn, container_id)
}

fn list_container_children_for_connection(
    conn: &Connection,
    container_id: i64,
) -> Result<Vec<ContainerChildRecord>, String> {
    let mut stmt = conn
        .prepare(
            "
            SELECT
                c.id,
                c.container_type,
                c.display_name,
                c.source_path,
                c.updated_at,
                CASE
                    WHEN c.container_type = 'combined' THEN COALESCE(ccm.include_children_in_search, 1)
                    ELSE NULL
                END AS include_children_in_search
            FROM container_children cc
            INNER JOIN containers c ON c.id = cc.child_container_id
            LEFT JOIN combined_container_meta ccm ON ccm.container_id = c.id
            WHERE cc.parent_container_id = ?
            ORDER BY
                CASE WHEN c.container_type = 'archive_virtual' THEN 0 ELSE 1 END ASC,
                c.display_name ASC,
                c.updated_at DESC,
                c.id DESC
            ",
        )
        .map_err(|e| format!("failed to prepare child container query: {e}"))?;

    let rows = stmt
        .query_map([container_id], |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?,
                row.get::<_, String>(4)?,
                row.get::<_, Option<i64>>(5)?,
            ))
        })
        .map_err(|e| format!("failed to query child containers: {e}"))?;

    let mut base_rows: Vec<(i64, String, String, String, String, Option<i64>)> = Vec::new();
    for row in rows {
        base_rows.push(row.map_err(|e| format!("failed to map child container row: {e}"))?);
    }

    if base_rows.is_empty() {
        return Ok(Vec::new());
    }

    let placeholders = vec!["?"; base_rows.len()].join(",");
    let count_sql = format!(
        "
        SELECT parent_container_id, COUNT(*) AS child_count
        FROM container_children
        WHERE parent_container_id IN ({placeholders})
        GROUP BY parent_container_id
        "
    );
    let count_params: Vec<Value> = base_rows.iter().map(|(id, ..)| Value::Integer(*id)).collect();
    let mut count_stmt = conn
        .prepare(&count_sql)
        .map_err(|e| format!("failed to prepare child-container count query: {e}"))?;
    let count_rows = count_stmt
        .query_map(params_from_iter(count_params.iter()), |row| {
            Ok((row.get::<_, i64>(0)?, row.get::<_, i64>(1)?))
        })
        .map_err(|e| format!("failed to query child-container counts: {e}"))?;

    let mut child_count_by_id: HashMap<i64, i64> = HashMap::new();
    for row in count_rows {
        let (container_id, child_count) =
            row.map_err(|e| format!("failed to map child-container count row: {e}"))?;
        child_count_by_id.insert(container_id, child_count);
    }

    let out = base_rows
        .into_iter()
        .map(
            |(id, container_type, display_name, source_path, updated_at, include_children)| {
                ContainerChildRecord {
                    id,
                    container_type,
                    display_name,
                    source_path,
                    updated_at,
                    child_count: child_count_by_id.get(&id).copied().unwrap_or(0),
                    include_children_in_search: include_children.map(|v| v != 0),
                }
            },
        )
        .collect();

    Ok(out)
}

#[tauri::command]
fn list_container_thumbnails(
    app: tauri::AppHandle,
    container_id: i64,
    limit: Option<u32>,
) -> Result<Vec<ContainerThumbnailRecord>, String> {
    let conn = open_db(&app)?;
    let cap = limit.unwrap_or(16).min(64);

    let mut stmt = conn
        .prepare(
            "
            SELECT slot_index, thumbnail_path
            FROM container_thumbnails
            WHERE container_id = ?
            ORDER BY slot_index ASC
            LIMIT ?
            ",
        )
        .map_err(|e| format!("failed to prepare container thumbnails query: {e}"))?;

    let mut thumbnail_cache: HashMap<String, Option<String>> = HashMap::new();
    let rows = stmt
        .query_map(params![container_id, cap], |row| {
            let path: String = row.get(1)?;
            Ok(ContainerThumbnailRecord {
                slot_index: row.get(0)?,
                thumbnail_data_url: thumbnail_data_url_from_path_cached(
                    &path,
                    &mut thumbnail_cache,
                ),
                thumbnail_path: path,
            })
        })
        .map_err(|e| format!("failed to query container thumbnails: {e}"))?;

    let mut out = Vec::new();
    for row in rows {
        out.push(row.map_err(|e| format!("failed to map container thumbnail row: {e}"))?);
    }

    Ok(out)
}

#[tauri::command]
fn backfill_archive_container_thumbnails(
    app: tauri::AppHandle,
    container_id: i64,
) -> Result<ArchiveBackfillResult, String> {
    let conn = open_db(&app)?;

    let row = conn
        .query_row(
            "
            SELECT c.container_type, f.id, f.path, f.hash, f.size
            FROM containers c
            LEFT JOIN file_containers fc ON fc.container_id = c.id
            LEFT JOIN files f ON f.id = fc.file_id
            WHERE c.id = ?
            ",
            [container_id],
            |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, Option<i64>>(1)?,
                    r.get::<_, Option<String>>(2)?,
                    r.get::<_, Option<String>>(3)?,
                    r.get::<_, Option<i64>>(4)?,
                ))
            },
        )
        .map_err(|e| format!("failed to resolve archive container {container_id}: {e}"))?;

    let (container_type, file_id_opt, file_path_opt, file_hash_opt, file_size_opt) = row;
    if container_type != "archive" {
        return Ok(ArchiveBackfillResult {
            container_id,
            generated_slots: 0,
            updated_slots: 0,
            updated_file_thumbnail: false,
            skipped_reason: Some("container is not archive type".to_string()),
        });
    }

    let (file_id, file_path, file_hash, file_size) = match (file_id_opt, file_path_opt, file_hash_opt, file_size_opt) {
        (Some(id), Some(path), Some(hash), Some(size)) => (id, path, hash, size),
        _ => {
            return Ok(ArchiveBackfillResult {
                container_id,
                generated_slots: 0,
                updated_slots: 0,
                updated_file_thumbnail: false,
                skipped_reason: Some("linked file metadata is missing".to_string()),
            })
        }
    };

    if !Path::new(&file_path).exists() {
        return Ok(ArchiveBackfillResult {
            container_id,
            generated_slots: 0,
            updated_slots: 0,
            updated_file_thumbnail: false,
            skipped_reason: Some("archive source file does not exist".to_string()),
        });
    }

    let (slots, generation_reason) =
        generate_archive_thumbnail_set(&app, &file_path, &file_hash, file_size, 16)?;
    if slots.is_empty() {
        return Ok(ArchiveBackfillResult {
            container_id,
            generated_slots: 0,
            updated_slots: 0,
            updated_file_thumbnail: false,
            skipped_reason: Some(
                generation_reason.unwrap_or_else(|| "no thumbnails generated".to_string()),
            ),
        });
    }

    let mut updated_slots = 0usize;
    for (slot_index, thumb_path) in &slots {
        if upsert_container_thumbnail(&conn, container_id, *slot_index, thumb_path)? {
            updated_slots += 1;
        }
    }

    let mut updated_file_thumbnail = false;
    if let Some((_, first_thumb)) = slots.first() {
        updated_file_thumbnail = upsert_thumbnail(&conn, file_id, first_thumb)?;
    }

    if updated_slots > 0 {
        conn.execute(
            "UPDATE containers SET updated_at = datetime('now') WHERE id = ?",
            [container_id],
        )
        .map_err(|e| format!("failed to update archive container timestamp: {e}"))?;
    }

    Ok(ArchiveBackfillResult {
        container_id,
        generated_slots: slots.len(),
        updated_slots,
        updated_file_thumbnail,
        skipped_reason: None,
    })
}

#[tauri::command]
fn inspect_thumbnail_cache(app: tauri::AppHandle) -> Result<ThumbnailMaintenanceResult, String> {
    let conn = open_db(&app)?;
    let app_data = app
        .path()
        .app_data_dir()
        .map_err(|e| format!("failed to resolve app data dir: {e}"))?;
    let cache_files = list_thumbnail_cache_files(&app)?;
    let stale_archive_extract_dirs = list_stale_archive_extract_dirs_in_root(&app_data)?.len();
    build_thumbnail_maintenance_result(
        &conn,
        &cache_files,
        stale_archive_extract_dirs,
        true,
        0,
        0,
        0,
        0,
    )
}

#[tauri::command]
fn cleanup_thumbnail_cache(app: tauri::AppHandle) -> Result<ThumbnailMaintenanceResult, String> {
    let mut conn = open_db(&app)?;
    let app_data = app
        .path()
        .app_data_dir()
        .map_err(|e| format!("failed to resolve app data dir: {e}"))?;
    let cache_files = list_thumbnail_cache_files(&app)?;
    let missing_file_thumbnail_ids = collect_missing_file_thumbnail_record_ids(&conn)?;
    let missing_container_thumbnail_keys = collect_missing_container_thumbnail_keys(&conn)?;
    let referenced_paths = collect_referenced_thumbnail_paths(&conn)?;

    let orphaned_cache_files: Vec<PathBuf> = cache_files
        .iter()
        .filter(|path| !referenced_paths.contains(*path))
        .cloned()
        .collect();

    let tx = conn
        .transaction()
        .map_err(|e| format!("failed to start thumbnail maintenance transaction: {e}"))?;

    for file_id in &missing_file_thumbnail_ids {
        tx.execute("DELETE FROM thumbnails WHERE file_id = ?", [file_id])
            .map_err(|e| format!("failed to delete missing file thumbnail record {file_id}: {e}"))?;
    }

    for (container_id, slot_index) in &missing_container_thumbnail_keys {
        tx.execute(
            "DELETE FROM container_thumbnails WHERE container_id = ? AND slot_index = ?",
            params![container_id, slot_index],
        )
        .map_err(|e| {
            format!(
                "failed to delete missing container thumbnail record ({container_id}, {slot_index}): {e}"
            )
        })?;
    }

    tx.commit()
        .map_err(|e| format!("failed to commit thumbnail maintenance transaction: {e}"))?;

    let mut removed_orphaned_cache_files = 0usize;
    for path in &orphaned_cache_files {
        std::fs::remove_file(path)
            .map_err(|e| format!("failed to remove orphaned thumbnail {:?}: {e}", path))?;
        removed_orphaned_cache_files += 1;
    }

    let removed_archive_extract_dirs = cleanup_stale_archive_extract_dirs_in_root(&app_data)?;
    let remaining_stale_archive_extract_dirs = list_stale_archive_extract_dirs_in_root(&app_data)?.len();
    let refreshed_cache_files = list_thumbnail_cache_files(&app)?;
    build_thumbnail_maintenance_result(
        &conn,
        &refreshed_cache_files,
        remaining_stale_archive_extract_dirs,
        false,
        missing_file_thumbnail_ids.len(),
        missing_container_thumbnail_keys.len(),
        removed_orphaned_cache_files,
        removed_archive_extract_dirs,
    )
}

fn repair_stale_file_references_for_connection(
    conn: &mut Connection,
) -> Result<StaleReferenceRepairSummary, String> {
    let mut stale_file_ids = Vec::new();
    let mut stmt = conn
        .prepare("SELECT id, path FROM files")
        .map_err(|e| format!("failed to prepare stale file scan: {e}"))?;
    let rows = stmt
        .query_map([], |row| Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?)))
        .map_err(|e| format!("failed to query stale file scan: {e}"))?;

    for row in rows {
        let (file_id, path) = row.map_err(|e| format!("failed to map stale file scan row: {e}"))?;
        if !Path::new(&path).exists() {
            stale_file_ids.push(file_id);
        }
    }

    let stale_quarantine_rows: Vec<(i64, i64, String)> = {
        let mut quarantine_stmt = conn
            .prepare(
                "SELECT id, file_id, quarantine_path FROM duplicate_quarantine_history WHERE restored_at IS NULL AND purged_at IS NULL",
            )
            .map_err(|e| format!("failed to prepare stale quarantine scan: {e}"))?;
        let rows = quarantine_stmt
            .query_map([], |row| Ok((row.get::<_, i64>(0)?, row.get::<_, i64>(1)?, row.get::<_, String>(2)?)))
            .map_err(|e| format!("failed to query stale quarantine scan: {e}"))?;

        let mut collected = Vec::new();
        for row in rows {
            collected.push(row.map_err(|e| format!("failed to map stale quarantine scan row: {e}"))?);
        }
        collected
    };

    let mut stale_quarantine_history_ids = Vec::new();
    for (history_id, file_id, quarantine_path) in stale_quarantine_rows {
        let file_missing = conn
            .query_row(
                "SELECT 1 FROM files WHERE id = ? LIMIT 1",
                [file_id],
                |_| Ok(()),
            )
            .is_err();
        if file_missing || !Path::new(&quarantine_path).exists() {
            stale_quarantine_history_ids.push(history_id);
        }
    }
    drop(stmt);

    let tx = conn
        .transaction()
        .map_err(|e| format!("failed to start stale-reference repair transaction: {e}"))?;

    let mut stale_files_removed = 0usize;
    let mut stale_thumbnails_removed = 0usize;
    let mut orphaned_container_records_removed = 0usize;

    for file_id in &stale_file_ids {
        let removed_thumbnail_count = tx
            .execute("DELETE FROM thumbnails WHERE file_id = ?", [file_id])
            .map_err(|e| format!("failed to remove stale thumbnail rows for file {file_id}: {e}"))?;
        stale_thumbnails_removed += removed_thumbnail_count;

        let _ = tx.execute("DELETE FROM file_ratings WHERE file_id = ?", [file_id])
            .map_err(|e| format!("failed to remove stale rating rows for file {file_id}: {e}"))?;
        let _ = tx.execute("DELETE FROM file_tags WHERE file_id = ?", [file_id])
            .map_err(|e| format!("failed to remove stale tag rows for file {file_id}: {e}"))?;

        let linked_container_ids: Vec<i64> = {
            let mut container_stmt = tx
                .prepare("SELECT container_id FROM file_containers WHERE file_id = ?")
                .map_err(|e| format!("failed to prepare linked container scan for file {file_id}: {e}"))?;
            let rows = container_stmt
                .query_map([file_id], |row| row.get::<_, i64>(0))
                .map_err(|e| format!("failed to query linked containers for file {file_id}: {e}"))?;
            let mut ids = Vec::new();
            for row in rows {
                ids.push(row.map_err(|e| format!("failed to map linked container row for file {file_id}: {e}"))?);
            }
            ids
        };

        tx.execute("DELETE FROM file_containers WHERE file_id = ?", [file_id])
            .map_err(|e| format!("failed to delete file container links for file {file_id}: {e}"))?;

        let rows_deleted = tx.execute("DELETE FROM files WHERE id = ?", [file_id])
            .map_err(|e| format!("failed to delete stale file {file_id}: {e}"))?;
        if rows_deleted > 0 {
            stale_files_removed += 1;
        }

        for container_id in &linked_container_ids {
            let file_link_count = tx
                .query_row(
                    "SELECT COUNT(1) FROM file_containers WHERE container_id = ?",
                    [container_id],
                    |row| row.get::<_, i64>(0),
                )
                .map_err(|e| format!("failed to count remaining file links for container {container_id}: {e}"))?;
            let parent_link_count = tx
                .query_row(
                    "SELECT COUNT(1) FROM container_children WHERE child_container_id = ?",
                    [container_id],
                    |row| row.get::<_, i64>(0),
                )
                .map_err(|e| format!("failed to count remaining parent links for container {container_id}: {e}"))?;
            let child_link_count = tx
                .query_row(
                    "SELECT COUNT(1) FROM container_children WHERE parent_container_id = ?",
                    [container_id],
                    |row| row.get::<_, i64>(0),
                )
                .map_err(|e| format!("failed to count remaining child links for container {container_id}: {e}"))?;

            if file_link_count == 0 && parent_link_count == 0 && child_link_count == 0 {
                tx.execute("DELETE FROM containers WHERE id = ?", [container_id])
                    .map_err(|e| format!("failed to delete orphaned container {container_id}: {e}"))?;
                orphaned_container_records_removed += 1;
            }
        }
    }

    let mut stale_quarantine_entries_removed = 0usize;
    for history_id in &stale_quarantine_history_ids {
        let rows_deleted = tx.execute(
            "DELETE FROM duplicate_quarantine_history WHERE id = ?",
            [history_id],
        )
        .map_err(|e| format!("failed to delete stale quarantine history {history_id}: {e}"))?;
        if rows_deleted > 0 {
            stale_quarantine_entries_removed += 1;
        }
    }

    tx.commit()
        .map_err(|e| format!("failed to commit stale-reference repair transaction: {e}"))?;

    Ok(StaleReferenceRepairSummary {
        stale_files_removed,
        stale_quarantine_entries_removed,
        stale_thumbnails_removed,
        orphaned_container_records_removed,
    })
}

#[tauri::command]
fn repair_stale_file_references(app: tauri::AppHandle) -> Result<StaleReferenceRepairSummary, String> {
    let mut conn = open_db(&app)?;
    repair_stale_file_references_for_connection(&mut conn)
}

#[tauri::command]
fn list_registration_benchmarks(
    app: tauri::AppHandle,
    limit: Option<u32>,
) -> Result<Vec<RegistrationBenchmarkRecord>, String> {
    let conn = open_db(&app)?;
    list_registration_benchmarks_for_connection(&conn, limit.unwrap_or(50))
}

#[tauri::command]
async fn register_folder(
    app: tauri::AppHandle,
    register_control: tauri::State<'_, RegisterControl>,
    thumbnail_jobs: tauri::State<'_, ThumbnailJobQueue>,
    folder_path: String,
) -> Result<RegisterResult, String> {
    let cancel_flag = Arc::new(AtomicBool::new(false));
    {
        let mut guard = register_control
            .cancel_flag
            .lock()
            .map_err(|_| "failed to lock register control".to_string())?;
        *guard = Some(cancel_flag.clone());
    }

    let app_handle = app.clone();
    let folder_for_job = folder_path.clone();
    let perf_options = RegistrationPerfOptions::default();
    let join_result = tauri::async_runtime::spawn_blocking(move || {
        register_folder_blocking(&app_handle, &folder_path, cancel_flag, &perf_options)
    })
        .await
        .map_err(|e| format!("registration task failed to join: {e}"));

    {
        let mut guard = register_control
            .cancel_flag
            .lock()
            .map_err(|_| "failed to lock register control".to_string())?;
        *guard = None;
    }

    let mut outcome = join_result??;
    if !outcome.result.canceled && !outcome.thumbnail_tasks.is_empty() {
        let job_id = thumbnail_jobs.enqueue_job(folder_for_job, outcome.thumbnail_tasks)?;
        outcome.result.background_job_id = job_id;
        thumbnail_jobs.ensure_worker(app);
    }

    Ok(outcome.result)
}

#[tauri::command]
fn cancel_register(register_control: tauri::State<'_, RegisterControl>) -> Result<bool, String> {
    let guard = register_control
        .cancel_flag
        .lock()
        .map_err(|_| "failed to lock register control".to_string())?;

    if let Some(flag) = &*guard {
        flag.store(true, Ordering::Relaxed);
        return Ok(true);
    }

    Ok(false)
}

#[tauri::command]
fn list_recent_files(app: tauri::AppHandle, limit: Option<u32>) -> Result<Vec<FileRecord>, String> {
    let conn = open_db(&app)?;
    list_recent_files_for_connection(&conn, limit)
}

fn list_recent_files_for_connection(
    conn: &Connection,
    limit: Option<u32>,
) -> Result<Vec<FileRecord>, String> {
    let cap = limit.unwrap_or(20).min(200);

    let mut stmt = conn
        .prepare(
            "
            SELECT f.id, f.path, f.filename, f.hash, f.size, f.created_at, f.source_created_unix_ms
            FROM files f
            ORDER BY f.updated_at DESC, f.id DESC
            LIMIT ?
            ",
        )
        .map_err(|e| format!("failed to prepare list query: {e}"))?;

    let rows = stmt
        .query_map([cap], |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?,
                row.get::<_, i64>(4)?,
                row.get::<_, String>(5)?,
                row.get::<_, Option<i64>>(6)?,
            ))
        })
        .map_err(|e| format!("failed to query files: {e}"))?;

    let mut base_rows: Vec<(i64, String, String, String, i64, String, Option<i64>)> = Vec::new();
    for row in rows {
        base_rows.push(row.map_err(|e| format!("failed to map row: {e}"))?);
    }

    if base_rows.is_empty() {
        return Ok(Vec::new());
    }

    let placeholders = vec!["?"; base_rows.len()].join(",");
    let thumb_sql = format!(
        "
        SELECT file_id, thumbnail_path
        FROM thumbnails
        WHERE file_id IN ({placeholders})
        "
    );
    let thumb_params: Vec<Value> = base_rows.iter().map(|(id, ..)| Value::Integer(*id)).collect();
    let mut thumb_stmt = conn
        .prepare(&thumb_sql)
        .map_err(|e| format!("failed to prepare recent-file thumbnail lookup query: {e}"))?;
    let thumb_rows = thumb_stmt
        .query_map(params_from_iter(thumb_params.iter()), |row| {
            Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?))
        })
        .map_err(|e| format!("failed to query recent-file thumbnails: {e}"))?;

    let mut thumbnail_by_file_id: HashMap<i64, String> = HashMap::new();
    for row in thumb_rows {
        let (file_id, thumbnail_path) =
            row.map_err(|e| format!("failed to map recent-file thumbnail row: {e}"))?;
        thumbnail_by_file_id.insert(file_id, thumbnail_path);
    }

    let mut thumbnail_cache: HashMap<String, Option<String>> = HashMap::new();
    let out = base_rows
        .into_iter()
        .map(|(id, path, filename, hash, size, created_at, source_created_unix_ms)| {
            let thumbnail_path = thumbnail_by_file_id.get(&id).cloned();
            FileRecord {
                id,
                path,
                filename,
                hash,
                size,
                created_at,
                source_created_unix_ms,
                thumbnail_path: thumbnail_path.clone(),
                thumbnail_data_url: thumbnail_path.as_deref().and_then(|p| {
                    thumbnail_data_url_from_path_cached(p, &mut thumbnail_cache)
                }),
            }
        })
        .collect();

    Ok(out)
}

fn search_files_for_connection(
    conn: &Connection,
    path_query: Option<String>,
    filename_query: Option<String>,
    tag_query: Option<String>,
    min_rating: Option<i64>,
    created_after_unix_ms: Option<i64>,
    created_before_unix_ms: Option<i64>,
    limit: Option<u32>,
) -> Result<Vec<FileRecord>, String> {
    let cap = limit.unwrap_or(100).min(500);
    let use_rating_filter = min_rating.is_some();

    let path_pattern = path_query
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .map(|s| format!("%{s}%"));
    let filename_pattern = filename_query
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .map(|s| format!("%{s}%"));
    let tag_value = tag_query
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());

    let tag_id = match tag_value {
        Some(ref tag) => match conn.query_row("SELECT id FROM tags WHERE name = ?", [tag], |row| {
            row.get::<_, i64>(0)
        }) {
            Ok(id) => Some(id),
            Err(rusqlite::Error::QueryReturnedNoRows) => return Ok(Vec::new()),
            Err(e) => return Err(format!("failed to resolve tag id for search: {e}")),
        },
        None => None,
    };

    let tag_only_query = tag_id.is_some()
        && !use_rating_filter
        && path_pattern.is_none()
        && filename_pattern.is_none()
        && created_after_unix_ms.is_none()
        && created_before_unix_ms.is_none();
    let mut base_rows: Vec<(i64, String, String, String, i64, String, Option<i64>)> =
        if let Some(tag_id) = tag_id.filter(|_| tag_only_query) {
            let scan_limit = i64::from(cap) + i64::from(cap) / 6;
            let mut stmt = conn
                .prepare(
                    "
                    SELECT
                        f.id,
                        f.path,
                        f.filename,
                        f.hash,
                        f.size,
                        f.created_at,
                        f.source_created_unix_ms
                    FROM (
                        SELECT id, path, filename, hash, size, created_at, source_created_unix_ms, updated_at
                        FROM files INDEXED BY idx_files_updated_at
                        ORDER BY updated_at DESC, id DESC
                        LIMIT ?
                    ) f
                    WHERE EXISTS (
                        SELECT 1
                        FROM file_tags ft
                        WHERE ft.file_id = f.id AND ft.tag_id = ?
                    )
                    ORDER BY f.updated_at DESC, f.id DESC
                    LIMIT ?
                    ",
                )
                .map_err(|e| format!("failed to prepare ordered tag search query: {e}"))?;

            let rows = stmt
                .query_map(
                    params![scan_limit, tag_id, i64::from(cap)],
                    |row| {
                        Ok((
                            row.get::<_, i64>(0)?,
                            row.get::<_, String>(1)?,
                            row.get::<_, String>(2)?,
                            row.get::<_, String>(3)?,
                            row.get::<_, i64>(4)?,
                            row.get::<_, String>(5)?,
                            row.get::<_, Option<i64>>(6)?,
                        ))
                    },
                )
                .map_err(|e| format!("failed to query ordered tag search results: {e}"))?;
            let mut rows_out = Vec::new();
            for row in rows {
                rows_out.push(
                    row.map_err(|e| format!("failed to map ordered tag search row: {e}"))?,
                );
            }
            rows_out
        } else {
            Vec::new()
        };

    let mut sql = String::from(
        "
        SELECT f.id, f.path, f.filename, f.hash, f.size, f.created_at, f.source_created_unix_ms
        FROM files f
        ",
    );
    if use_rating_filter {
        sql.push_str(
            " INNER JOIN file_ratings fr_filter ON fr_filter.file_id = f.id AND fr_filter.rating >= ? ",
        );
    }
    if tag_id.is_some() {
        sql.push_str(
            " INNER JOIN file_tags ft_filter ON ft_filter.file_id = f.id AND ft_filter.tag_id = ? ",
        );
    }
    sql.push_str(" WHERE 1=1 ");
    let mut sql_params: Vec<Value> = Vec::new();

    if let Some(min_rating) = min_rating {
        sql_params.push(Value::Integer(min_rating));
    }
    if let Some(tag_id) = tag_id {
        sql_params.push(Value::Integer(tag_id));
    }
    if let Some(pattern) = path_pattern {
        sql.push_str(" AND f.path LIKE ?");
        sql_params.push(Value::Text(pattern));
    }
    if let Some(pattern) = filename_pattern {
        sql.push_str(" AND f.filename LIKE ?");
        sql_params.push(Value::Text(pattern));
    }
    if let Some(created_after) = created_after_unix_ms {
        sql.push_str(
            " AND COALESCE(f.source_created_unix_ms, CAST(strftime('%s', f.created_at) AS INTEGER) * 1000) >= ?",
        );
        sql_params.push(Value::Integer(created_after));
    }
    if let Some(created_before) = created_before_unix_ms {
        sql.push_str(
            " AND COALESCE(f.source_created_unix_ms, CAST(strftime('%s', f.created_at) AS INTEGER) * 1000) <= ?",
        );
        sql_params.push(Value::Integer(created_before));
    }

    sql.push_str(" ORDER BY f.updated_at DESC, f.id DESC LIMIT ?");
    sql_params.push(Value::Integer(i64::from(cap)));

    if base_rows.len() < cap as usize {
        let mut stmt = conn
            .prepare(&sql)
            .map_err(|e| format!("failed to prepare search query: {e}"))?;

        let rows = stmt
            .query_map(params_from_iter(sql_params.iter()), |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, String>(3)?,
                    row.get::<_, i64>(4)?,
                    row.get::<_, String>(5)?,
                    row.get::<_, Option<i64>>(6)?,
                ))
            })
            .map_err(|e| format!("failed to query search results: {e}"))?;

        base_rows.clear();
        for row in rows {
            base_rows.push(row.map_err(|e| format!("failed to map search row: {e}"))?);
        }
    }

    if base_rows.is_empty() {
        return Ok(Vec::new());
    }

    let placeholders = vec!["?"; base_rows.len()].join(",");
    let thumb_sql = format!(
        "
        SELECT file_id, thumbnail_path
        FROM thumbnails
        WHERE file_id IN ({placeholders})
        "
    );
    let thumb_params: Vec<Value> = base_rows.iter().map(|(id, ..)| Value::Integer(*id)).collect();
    let mut thumb_stmt = conn
        .prepare(&thumb_sql)
        .map_err(|e| format!("failed to prepare thumbnail lookup query: {e}"))?;
    let thumb_rows = thumb_stmt
        .query_map(params_from_iter(thumb_params.iter()), |row| {
            Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?))
        })
        .map_err(|e| format!("failed to query thumbnails for search rows: {e}"))?;

    let mut thumbnail_by_file_id: HashMap<i64, String> = HashMap::new();
    for row in thumb_rows {
        let (file_id, thumbnail_path) =
            row.map_err(|e| format!("failed to map thumbnail lookup row: {e}"))?;
        thumbnail_by_file_id.insert(file_id, thumbnail_path);
    }

    let mut thumbnail_cache: HashMap<String, Option<String>> = HashMap::new();
    let out = base_rows
        .into_iter()
        .map(|(id, path, filename, hash, size, created_at, source_created_unix_ms)| {
            let thumbnail_path = thumbnail_by_file_id.get(&id).cloned();
            FileRecord {
                id,
                path,
                filename,
                hash,
                size,
                created_at,
                source_created_unix_ms,
                thumbnail_data_url: thumbnail_path.as_deref().and_then(|p| {
                    thumbnail_data_url_from_path_cached(p, &mut thumbnail_cache)
                }),
                thumbnail_path,
            }
        })
        .collect();

    Ok(out)
}

#[tauri::command]
fn search_files(
    app: tauri::AppHandle,
    path_query: Option<String>,
    filename_query: Option<String>,
    tag_query: Option<String>,
    min_rating: Option<i64>,
    created_after_unix_ms: Option<i64>,
    created_before_unix_ms: Option<i64>,
    limit: Option<u32>,
) -> Result<Vec<FileRecord>, String> {
    let conn = open_db(&app)?;
    search_files_for_connection(
        &conn,
        path_query,
        filename_query,
        tag_query,
        min_rating,
        created_after_unix_ms,
        created_before_unix_ms,
        limit,
    )
}

fn list_duplicate_groups_for_connection(
    conn: &Connection,
    group_cap: u32,
    file_cap: u32,
) -> Result<Vec<DuplicateGroupRecord>, String> {
    let mut groups_and_files_stmt = conn
        .prepare(
            "
            WITH selected_groups AS (
                SELECT
                    hash,
                    size,
                    COUNT(1) AS file_count,
                    MAX(updated_at) AS latest_updated_at
                FROM files INDEXED BY idx_files_hash_size
                GROUP BY hash, size
                HAVING COUNT(1) > 1
                ORDER BY file_count DESC, latest_updated_at DESC, hash ASC
                LIMIT ?1
            ),
            ranked_files AS (
                SELECT
                    f.id,
                    f.path,
                    f.filename,
                    f.hash,
                    f.size,
                    f.created_at,
                    f.source_created_unix_ms,
                    ROW_NUMBER() OVER (
                        PARTITION BY f.hash, f.size
                        ORDER BY f.updated_at DESC, f.id DESC
                    ) AS file_rank
                FROM files f INDEXED BY idx_files_hash_size
                INNER JOIN selected_groups sg
                    ON sg.hash = f.hash
                   AND sg.size = f.size
            )
            SELECT
                sg.hash,
                sg.size,
                sg.file_count,
                rf.id,
                rf.path,
                rf.filename,
                rf.created_at,
                rf.source_created_unix_ms,
                t.thumbnail_path,
                fr.rating,
                COALESCE((
                    SELECT group_concat(tag_name, ',')
                    FROM (
                        SELECT tg.name AS tag_name
                        FROM file_tags ft
                        INNER JOIN tags tg ON tg.id = ft.tag_id
                        WHERE ft.file_id = rf.id
                        ORDER BY tg.name ASC
                    )
                ), '') AS tags_csv
            FROM selected_groups sg
            INNER JOIN ranked_files rf
                ON rf.hash = sg.hash
               AND rf.size = sg.size
               AND rf.file_rank <= ?2
            LEFT JOIN thumbnails t ON t.file_id = rf.id
            LEFT JOIN file_ratings fr ON fr.file_id = rf.id
            ORDER BY
                sg.file_count DESC,
                sg.latest_updated_at DESC,
                sg.hash ASC,
                rf.file_rank ASC
            ",
        )
        .map_err(|e| format!("failed to prepare duplicate groups-and-files query: {e}"))?;

    let mut thumbnail_cache: HashMap<String, Option<String>> = HashMap::new();
    let rows = groups_and_files_stmt
        .query_map(params![group_cap, file_cap], |row| {
            let thumbnail_path: Option<String> = row.get(8)?;
            let tags_csv: String = row.get(10)?;
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, i64>(1)?,
                row.get::<_, i64>(2)?,
                DuplicateFileRecord {
                    id: row.get(3)?,
                    path: row.get(4)?,
                    filename: row.get(5)?,
                    hash: row.get(0)?,
                    size: row.get(1)?,
                    created_at: row.get(6)?,
                    source_created_unix_ms: row.get(7)?,
                    thumbnail_path: thumbnail_path.clone(),
                    thumbnail_data_url: thumbnail_path
                        .as_deref()
                        .and_then(|p| thumbnail_data_url_from_path_cached(p, &mut thumbnail_cache)),
                    tags: split_tags_csv(&tags_csv),
                    rating: row.get(9)?,
                },
            ))
        })
        .map_err(|e| format!("failed to query duplicate groups and files: {e}"))?;

    let mut groups: Vec<DuplicateGroupRecord> = Vec::new();
    for row in rows {
        let (hash, size, file_count, file_record) =
            row.map_err(|e| format!("failed to map duplicate group file row: {e}"))?;

        if let Some(existing_group) = groups.last_mut() {
            if existing_group.hash == hash && existing_group.size == size {
                existing_group.files.push(file_record);
                continue;
            }
        }

        groups.push(DuplicateGroupRecord {
            hash,
            size,
            file_count,
            files: vec![file_record],
        });
    }

    Ok(groups)
}

#[tauri::command]
fn list_duplicate_groups(
    app: tauri::AppHandle,
    limit_groups: Option<u32>,
    per_group_limit: Option<u32>,
) -> Result<Vec<DuplicateGroupRecord>, String> {
    let conn = open_db(&app)?;
    let group_cap = limit_groups.unwrap_or(50).max(1).min(200);
    let file_cap = per_group_limit.unwrap_or(25).max(2).min(200);
    list_duplicate_groups_for_connection(&conn, group_cap, file_cap)
}

fn update_file_record_and_container_for_move(
    conn: &Connection,
    file_id: i64,
    target_path: &str,
) -> Result<(String, i64, String), String> {
    let filename = Path::new(target_path)
        .file_name()
        .and_then(|v| v.to_str())
        .ok_or_else(|| format!("failed to derive filename from destination path: {target_path}"))?
        .to_string();

    conn.execute(
        "UPDATE files SET path = ?, filename = ?, updated_at = datetime('now') WHERE id = ?",
        params![target_path, filename, file_id],
    )
    .map_err(|e| format!("failed to update moved file record {file_id}: {e}"))?;

    let upsert_outcome = upsert_file_container(conn, file_id, &filename, target_path)?;

    let container_type = conn
        .query_row(
            "SELECT container_type FROM containers WHERE id = ?",
            [upsert_outcome.container_id],
            |row| row.get::<_, String>(0),
        )
        .map_err(|e| {
            format!(
                "failed to resolve container type for moved file {file_id} container {}: {e}",
                upsert_outcome.container_id
            )
        })?;

    Ok((filename, upsert_outcome.container_id, container_type))
}

fn update_file_path_and_related_containers(
    app: &tauri::AppHandle,
    conn: &Connection,
    file_id: i64,
    hash: &str,
    size: i64,
    target_path: &str,
) -> Result<(), String> {
    let (_, container_id, container_type) =
        update_file_record_and_container_for_move(conn, file_id, target_path)?;

    if container_type == "archive" {
        rebuild_archive_virtual_hierarchy(app, conn, container_id, target_path, hash, size)?;
    }

    Ok(())
}

#[tauri::command]
fn move_duplicate_file_to_directory(
    app: tauri::AppHandle,
    file_id: i64,
    target_directory: String,
) -> Result<DuplicateActionResult, String> {
    let conn = open_db(&app)?;
    let (source_path, filename, hash, size) = duplicate_identity_for_file(&conn, file_id)?;

    if !file_has_duplicate_peer(&conn, &hash, size, file_id)? {
        return Err(format!(
            "file {file_id} no longer has duplicate peers; refresh duplicate candidates"
        ));
    }

    let source = PathBuf::from(&source_path);
    if !source.exists() {
        return Err(format!(
            "source file no longer exists on disk: {}",
            source.to_string_lossy()
        ));
    }

    let target_dir = PathBuf::from(target_directory.trim());
    if target_directory.trim().is_empty() {
        return Err("target directory is required".to_string());
    }

    let destination = unique_destination_path(&target_dir, &filename);
    move_file_path(&source, &destination)?;

    let destination_text = destination.to_string_lossy().to_string();
    update_file_path_and_related_containers(&app, &conn, file_id, &hash, size, &destination_text)?;

    Ok(DuplicateActionResult {
        file_id,
        previous_path: source_path,
        current_path: destination_text,
        action: "move".to_string(),
    })
}

#[tauri::command]
fn quarantine_duplicate_file(app: tauri::AppHandle, file_id: i64) -> Result<DuplicateActionResult, String> {
    let conn = open_db(&app)?;
    if active_quarantine_entry(&conn, file_id)?.is_some() {
        return Err(format!("file {file_id} is already quarantined; use Undo or Purge first"));
    }

    let (source_path, filename, hash, size) = duplicate_identity_for_file(&conn, file_id)?;

    if !file_has_duplicate_peer(&conn, &hash, size, file_id)? {
        return Err(format!(
            "file {file_id} no longer has duplicate peers; refresh duplicate candidates"
        ));
    }

    let source = PathBuf::from(&source_path);
    if !source.exists() {
        return Err(format!(
            "source file no longer exists on disk: {}",
            source.to_string_lossy()
        ));
    }

    if path_is_quarantine_path(&source) {
        return Err(format!("file {file_id} is already in a quarantine directory"));
    }

    let quarantine_dir = quarantine_directory_for_source(&app, &source)?;
    std::fs::create_dir_all(&quarantine_dir)
        .map_err(|e| format!("failed to create duplicate quarantine directory: {e}"))?;

    let quarantined_name = format!("{}_{}", file_id, filename);
    let destination = unique_destination_path(&quarantine_dir, &quarantined_name);
    move_file_path(&source, &destination)?;

    let destination_text = destination.to_string_lossy().to_string();
    update_file_path_and_related_containers(&app, &conn, file_id, &hash, size, &destination_text)?;
    mark_existing_active_quarantine_history_resolved(&conn, file_id)?;
    conn.execute(
        "
        INSERT INTO duplicate_quarantine_history(file_id, original_path, quarantine_path, quarantined_at)
        VALUES (?, ?, ?, datetime('now'))
        ",
        params![file_id, source_path, destination_text],
    )
    .map_err(|e| format!("failed to record quarantine history for file {file_id}: {e}"))?;

    Ok(DuplicateActionResult {
        file_id,
        previous_path: source_path,
        current_path: destination_text,
        action: "quarantine".to_string(),
    })
}

#[tauri::command]
fn list_quarantined_duplicates(app: tauri::AppHandle, limit: Option<u32>) -> Result<Vec<QuarantinedDuplicateRecord>, String> {
    let conn = open_db(&app)?;
    list_quarantined_duplicates_for_connection(&conn, limit)
}

fn list_quarantined_duplicates_for_connection(
    conn: &Connection,
    limit: Option<u32>,
) -> Result<Vec<QuarantinedDuplicateRecord>, String> {
    let cap = limit.unwrap_or(200).min(1000);

    let mut stmt = conn
        .prepare(
            "
            SELECT
                q.file_id,
                f.filename,
                f.hash,
                f.size,
                q.original_path,
                q.quarantine_path,
                q.quarantined_at
            FROM duplicate_quarantine_history q
            INNER JOIN files f ON f.id = q.file_id
            WHERE q.restored_at IS NULL AND q.purged_at IS NULL
            ORDER BY q.id DESC
            LIMIT ?
            ",
        )
        .map_err(|e| format!("failed to prepare quarantined duplicates query: {e}"))?;

    let rows = stmt
        .query_map([cap], |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, i64>(3)?,
                row.get::<_, String>(4)?,
                row.get::<_, String>(5)?,
                row.get::<_, String>(6)?,
            ))
        })
        .map_err(|e| format!("failed to query quarantined duplicates: {e}"))?;

    let mut base_rows: Vec<(i64, String, String, i64, String, String, String)> = Vec::new();
    for row in rows {
        base_rows.push(row.map_err(|e| format!("failed to map quarantined duplicate row: {e}"))?);
    }

    if base_rows.is_empty() {
        return Ok(Vec::new());
    }

    let placeholders = vec!["?"; base_rows.len()].join(",");
    let thumb_sql = format!(
        "
        SELECT file_id, thumbnail_path
        FROM thumbnails
        WHERE file_id IN ({placeholders})
        "
    );
    let thumb_params: Vec<Value> = base_rows.iter().map(|(file_id, ..)| Value::Integer(*file_id)).collect();
    let mut thumb_stmt = conn
        .prepare(&thumb_sql)
        .map_err(|e| format!("failed to prepare quarantined duplicate thumbnail query: {e}"))?;
    let thumb_rows = thumb_stmt
        .query_map(params_from_iter(thumb_params.iter()), |row| {
            Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?))
        })
        .map_err(|e| format!("failed to query quarantined duplicate thumbnails: {e}"))?;

    let mut thumbnail_by_file_id: HashMap<i64, String> = HashMap::new();
    for row in thumb_rows {
        let (file_id, thumbnail_path) = row
            .map_err(|e| format!("failed to map quarantined duplicate thumbnail row: {e}"))?;
        thumbnail_by_file_id.insert(file_id, thumbnail_path);
    }

    let mut thumbnail_cache: HashMap<String, Option<String>> = HashMap::new();
    let out = base_rows
        .into_iter()
        .map(
            |(file_id, filename, hash, size, original_path, quarantine_path, quarantined_at)| {
                let thumb_path = thumbnail_by_file_id.get(&file_id).cloned();
                QuarantinedDuplicateRecord {
                    file_id,
                    filename,
                    hash,
                    size,
                    original_path,
                    quarantine_path,
                    quarantined_at,
                    thumbnail_data_url: thumb_path.as_deref().and_then(|p| {
                        thumbnail_data_url_from_path_cached(p, &mut thumbnail_cache)
                    }),
                }
            },
        )
        .collect();

    Ok(out)
}

#[tauri::command]
fn undo_quarantined_duplicate(app: tauri::AppHandle, file_id: i64) -> Result<DuplicateActionResult, String> {
    let conn = open_db(&app)?;
    let Some((history_id, original_path, _, _)) = active_quarantine_entry(&conn, file_id)? else {
        return Err(format!("file {file_id} has no active quarantine history"));
    };

    let (current_path, filename, hash, size) = duplicate_identity_for_file(&conn, file_id)?;
    let source = PathBuf::from(&current_path);
    if !source.exists() {
        return Err(format!("quarantined file is missing on disk: {}", source.to_string_lossy()));
    }
    let restore_target = PathBuf::from(&original_path);
    if restore_target.exists() {
        return Err(format!("cannot undo quarantine because target already exists: {original_path}"));
    }

    move_file_path(&source, &restore_target)?;
    cleanup_quarantine_parent_if_empty(&source)?;
    update_file_path_and_related_containers(
        &app,
        &conn,
        file_id,
        &hash,
        size,
        &restore_target.to_string_lossy(),
    )?;
    conn.execute(
        "UPDATE duplicate_quarantine_history SET restored_at = datetime('now') WHERE id = ?",
        [history_id],
    )
    .map_err(|e| format!("failed to mark quarantine history restored for file {file_id}: {e}"))?;

    Ok(DuplicateActionResult {
        file_id,
        previous_path: current_path,
        current_path: restore_target.to_string_lossy().to_string(),
        action: format!("undo_quarantine:{filename}"),
    })
}

#[tauri::command]
fn purge_quarantined_duplicate(app: tauri::AppHandle, file_id: i64) -> Result<DuplicateActionResult, String> {
    let conn = open_db(&app)?;
    purge_quarantined_duplicate_for_connection(&conn, file_id)
}

fn purge_quarantined_duplicate_for_connection(
    conn: &Connection,
    file_id: i64,
) -> Result<DuplicateActionResult, String> {
    let Some((history_id, _, quarantine_path, _)) = active_quarantine_entry(&conn, file_id)? else {
        return Err(format!("file {file_id} has no active quarantine history"));
    };

    let (current_path, _, _, _) = duplicate_identity_for_file(&conn, file_id)?;
    purge_quarantined_duplicate_with_resolved_paths(
        conn,
        file_id,
        history_id,
        current_path,
        quarantine_path,
    )
}

fn purge_quarantined_duplicate_with_resolved_paths(
    conn: &Connection,
    file_id: i64,
    history_id: i64,
    current_path: String,
    quarantine_path: String,
) -> Result<DuplicateActionResult, String> {
    purge_quarantined_duplicate_with_resolved_paths_and_container(
        conn,
        file_id,
        history_id,
        current_path,
        quarantine_path,
        None,
        true,
    )
}

fn purge_quarantined_duplicate_with_resolved_paths_and_container(
    conn: &Connection,
    file_id: i64,
    history_id: i64,
    current_path: String,
    quarantine_path: String,
    linked_container_id: Option<i64>,
    cleanup_quarantine_parent: bool,
) -> Result<DuplicateActionResult, String> {
    if current_path != quarantine_path {
        return Err(format!(
            "file {file_id} is no longer at the active quarantine path; current path: {current_path}"
        ));
    }

    let current = PathBuf::from(&current_path);
    if let Err(err) = std::fs::remove_file(&current) {
        if err.kind() != ErrorKind::NotFound {
            return Err(format!(
                "failed to purge quarantined file {}: {err}",
                current.to_string_lossy()
            ));
        }
    }
    if cleanup_quarantine_parent {
        cleanup_quarantine_parent_if_empty(&current)?;
    }

    if let Some(container_id) = linked_container_id {
        remove_file_and_orphaned_container_with_linked_container(&conn, file_id, Some(container_id))?;
    } else {
        remove_file_and_orphaned_container(&conn, file_id)?;
    }
    conn.execute(
        "UPDATE duplicate_quarantine_history SET purged_at = datetime('now') WHERE id = ?",
        [history_id],
    )
    .map_err(|e| format!("failed to mark quarantine history purged for file {file_id}: {e}"))?;

    Ok(DuplicateActionResult {
        file_id,
        previous_path: current_path,
        current_path: "(purged)".to_string(),
        action: "purge".to_string(),
    })
}

#[tauri::command]
fn get_duplicate_overview(app: tauri::AppHandle) -> Result<DuplicateOverview, String> {
    let conn = open_db(&app)?;
    get_duplicate_overview_for_connection(&conn)
}

fn get_duplicate_overview_for_connection(conn: &Connection) -> Result<DuplicateOverview, String> {
    let mut stmt = conn
        .prepare(
            "
            WITH grouped AS (
                SELECT COUNT(1) AS group_count
                FROM files
                GROUP BY hash, size
            ),
            dupes AS (
                SELECT
                    COALESCE(SUM(group_count), 0) AS total_files,
                    COALESCE(SUM(CASE WHEN group_count > 1 THEN 1 ELSE 0 END), 0) AS duplicate_groups,
                    COALESCE(SUM(CASE WHEN group_count > 1 THEN group_count ELSE 0 END), 0) AS duplicate_files
                FROM grouped
            )
            SELECT
                d.total_files,
                d.duplicate_groups,
                d.duplicate_files,
                (
                    SELECT COUNT(1)
                    FROM duplicate_quarantine_history
                    WHERE restored_at IS NULL AND purged_at IS NULL
                ) AS quarantined_files
            FROM dupes d
            ",
        )
        .map_err(|e| format!("failed to prepare duplicate overview query: {e}"))?;

    let overview = stmt
        .query_row([], |row| {
            Ok(DuplicateOverview {
                total_files: row.get(0)?,
                duplicate_groups: row.get(1)?,
                duplicate_files: row.get(2)?,
                quarantined_files: row.get(3)?,
            })
        })
        .map_err(|e| format!("failed to query duplicate overview: {e}"))?;

    Ok(overview)
}

#[tauri::command]
fn purge_all_quarantined_duplicates(app: tauri::AppHandle) -> Result<BulkPurgeResult, String> {
    let conn = open_db(&app)?;
    purge_all_quarantined_duplicates_for_connection(&conn)
}

fn purge_all_quarantined_duplicates_for_connection(conn: &Connection) -> Result<BulkPurgeResult, String> {
    let mut stmt = conn
        .prepare(
            "
            SELECT q.file_id, q.id, q.quarantine_path, f.path, fc.container_id
            FROM duplicate_quarantine_history q
            LEFT JOIN files f ON f.id = q.file_id
            LEFT JOIN file_containers fc ON fc.file_id = q.file_id
            WHERE q.restored_at IS NULL AND q.purged_at IS NULL
            ORDER BY q.id DESC
            ",
        )
        .map_err(|e| format!("failed to prepare active quarantine query: {e}"))?;

    let rows = stmt
        .query_map([], |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, i64>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, Option<String>>(3)?,
                row.get::<_, Option<i64>>(4)?,
            ))
        })
        .map_err(|e| format!("failed to query active quarantine rows: {e}"))?;

    let mut entries: Vec<(i64, i64, String, Option<String>, Option<i64>)> = Vec::new();
    for row in rows {
        entries.push(row.map_err(|e| format!("failed to map active quarantine row: {e}"))?);
    }

    let requested = entries.len();
    let mut purged = 0usize;
    let mut failures: Vec<String> = Vec::new();
    let mut cleanup_dirs: HashSet<PathBuf> = HashSet::new();

    for (file_id, history_id, quarantine_path, current_path, linked_container_id) in entries {
        let Some(current_path) = current_path else {
            failures.push(format!(
                "file {file_id}: failed to resolve file {file_id}: Query returned no rows"
            ));
            continue;
        };

        let cleanup_dir = quarantine_parent_if_quarantine(Path::new(&current_path));
        match purge_quarantined_duplicate_with_resolved_paths_and_container(
            conn,
            file_id,
            history_id,
            current_path,
            quarantine_path,
            linked_container_id,
            false,
        ) {
            Ok(_) => {
                purged += 1;
                if let Some(dir) = cleanup_dir {
                    cleanup_dirs.insert(dir);
                }
            }
            Err(err) => failures.push(format!("file {file_id}: {err}")),
        }
    }

    for dir in cleanup_dirs {
        if let Err(err) = cleanup_quarantine_directory_if_empty(&dir) {
            failures.push(err);
        }
    }

    Ok(BulkPurgeResult {
        requested,
        purged,
        failed: failures.len(),
        failures,
    })
}

fn search_containers_for_connection(
    conn: &Connection,
    path_query: Option<String>,
    name_query: Option<String>,
    include_archive_virtual: Option<bool>,
    respect_combined_child_visibility: Option<bool>,
    created_after_unix_ms: Option<i64>,
    created_before_unix_ms: Option<i64>,
    limit: Option<u32>,
) -> Result<Vec<ContainerRecord>, String> {
    let cap = limit.unwrap_or(100).min(500);
    let include_virtual = include_archive_virtual.unwrap_or(true);
    let respect_child_visibility = respect_combined_child_visibility.unwrap_or(true);

    let path_pattern = path_query
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .map(|s| format!("%{s}%"));
    let name_pattern = name_query
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .map(|s| format!("%{s}%"));

    let mut sql = String::from(
        "
        SELECT
            c.id,
            c.container_type,
            c.display_name,
            c.source_path,
            c.updated_at,
            CASE
                WHEN c.container_type = 'combined' THEN COALESCE(ccm.include_children_in_search, 1)
                ELSE NULL
            END AS include_children_in_search
        FROM containers AS c
        LEFT JOIN combined_container_meta ccm ON ccm.container_id = c.id
        WHERE 1=1
        ",
    );
    let mut sql_params: Vec<Value> = Vec::new();

    if let Some(pattern) = path_pattern {
        sql.push_str(" AND c.source_path LIKE ?");
        sql_params.push(Value::Text(pattern));
    }
    if let Some(pattern) = name_pattern {
        sql.push_str(" AND c.display_name LIKE ?");
        sql_params.push(Value::Text(pattern));
    }
    if !include_virtual {
        sql.push_str(" AND c.container_type != 'archive_virtual'");
    }
    if let Some(created_after) = created_after_unix_ms {
        sql.push_str(
            " AND COALESCE(c.source_created_unix_ms, CAST(strftime('%s', c.created_at) AS INTEGER) * 1000) >= ?",
        );
        sql_params.push(Value::Integer(created_after));
    }
    if let Some(created_before) = created_before_unix_ms {
        sql.push_str(
            " AND COALESCE(c.source_created_unix_ms, CAST(strftime('%s', c.created_at) AS INTEGER) * 1000) <= ?",
        );
        sql_params.push(Value::Integer(created_before));
    }
    if respect_child_visibility {
        sql.push_str(
            "
            AND c.id NOT IN (
                SELECT cc_hidden.child_container_id
                FROM container_children cc_hidden
                INNER JOIN containers parent_c ON parent_c.id = cc_hidden.parent_container_id
                LEFT JOIN combined_container_meta hidden_meta ON hidden_meta.container_id = parent_c.id
                WHERE parent_c.container_type = 'combined'
                  AND COALESCE(hidden_meta.include_children_in_search, 1) = 0
            )
            ",
        );
    }

    sql.push_str(" ORDER BY c.updated_at DESC, c.id DESC LIMIT ?");
    sql_params.push(Value::Integer(i64::from(cap)));

    let mut stmt = conn
        .prepare(&sql)
        .map_err(|e| format!("failed to prepare container search query: {e}"))?;

    let rows = stmt
        .query_map(params_from_iter(sql_params.iter()), |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?,
                row.get::<_, String>(4)?,
                row.get::<_, Option<i64>>(5)?,
            ))
        })
        .map_err(|e| format!("failed to query container search results: {e}"))?;

    let mut base_rows: Vec<(i64, String, String, String, String, Option<i64>)> = Vec::new();
    for row in rows {
        base_rows.push(row.map_err(|e| format!("failed to map container search row: {e}"))?);
    }

    if base_rows.is_empty() {
        return Ok(Vec::new());
    }

    let placeholders = vec!["?"; base_rows.len()].join(",");
    let count_sql = format!(
        "
        SELECT parent_container_id, COUNT(*) AS child_count
        FROM container_children
        WHERE parent_container_id IN ({placeholders})
        GROUP BY parent_container_id
        "
    );
    let count_params: Vec<Value> = base_rows.iter().map(|(id, ..)| Value::Integer(*id)).collect();

    let mut count_stmt = conn
        .prepare(&count_sql)
        .map_err(|e| format!("failed to prepare container child-count query: {e}"))?;

    let count_rows = count_stmt
        .query_map(params_from_iter(count_params.iter()), |row| {
            Ok((row.get::<_, i64>(0)?, row.get::<_, i64>(1)?))
        })
        .map_err(|e| format!("failed to query container child counts: {e}"))?;

    let mut child_count_by_id: HashMap<i64, i64> = HashMap::new();
    for row in count_rows {
        let (container_id, child_count) =
            row.map_err(|e| format!("failed to map container child-count row: {e}"))?;
        child_count_by_id.insert(container_id, child_count);
    }

    let out = base_rows
        .into_iter()
        .map(
            |(id, container_type, display_name, source_path, updated_at, include_children)| {
                ContainerRecord {
                    id,
                    container_type,
                    display_name,
                    source_path,
                    updated_at,
                    child_count: child_count_by_id.get(&id).copied().unwrap_or(0),
                    include_children_in_search: include_children.map(|v| v != 0),
                }
            },
        )
        .collect();

    Ok(out)
}

#[tauri::command]
fn search_containers(
    app: tauri::AppHandle,
    path_query: Option<String>,
    name_query: Option<String>,
    include_archive_virtual: Option<bool>,
    respect_combined_child_visibility: Option<bool>,
    created_after_unix_ms: Option<i64>,
    created_before_unix_ms: Option<i64>,
    limit: Option<u32>,
) -> Result<Vec<ContainerRecord>, String> {
    let conn = open_db(&app)?;
    search_containers_for_connection(
        &conn,
        path_query,
        name_query,
        include_archive_virtual,
        respect_combined_child_visibility,
        created_after_unix_ms,
        created_before_unix_ms,
        limit,
    )
}

fn list_containers_for_combining_for_connection(
    conn: &Connection,
    query: Option<String>,
    include_archive_virtual: Option<bool>,
    limit: Option<u32>,
) -> Result<Vec<ContainerRecord>, String> {
    let cap = limit.unwrap_or(300).min(1000);
    let include_virtual = include_archive_virtual.unwrap_or(false);

    let pattern = query
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .map(|s| format!("%{s}%"));

    let mut sql = String::from(
        "
        SELECT
            c.id,
            c.container_type,
            c.display_name,
            c.source_path,
            c.updated_at,
            CASE
                WHEN c.container_type = 'combined' THEN COALESCE(ccm.include_children_in_search, 1)
                ELSE NULL
            END AS include_children_in_search
        FROM containers c
        LEFT JOIN combined_container_meta ccm ON ccm.container_id = c.id
        WHERE 1=1
        ",
    );
    let mut sql_params: Vec<Value> = Vec::new();

    if let Some(pattern) = pattern {
        sql.push_str(" AND (c.display_name LIKE ? OR c.source_path LIKE ?)");
        sql_params.push(Value::Text(pattern.clone()));
        sql_params.push(Value::Text(pattern));
    }
    if !include_virtual {
        sql.push_str(" AND c.container_type != 'archive_virtual'");
    }
    sql.push_str(" ORDER BY c.updated_at DESC, c.id DESC LIMIT ?");
    sql_params.push(Value::Integer(i64::from(cap)));

    let mut stmt = conn
        .prepare(&sql)
        .map_err(|e| format!("failed to prepare combine candidate query: {e}"))?;

    let rows = stmt
        .query_map(params_from_iter(sql_params.iter()), |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?,
                row.get::<_, String>(4)?,
                row.get::<_, Option<i64>>(5)?,
            ))
        })
        .map_err(|e| format!("failed to query combine candidates: {e}"))?;

    let mut base_rows: Vec<(i64, String, String, String, String, Option<i64>)> = Vec::new();
    for row in rows {
        base_rows.push(row.map_err(|e| format!("failed to map combine candidate row: {e}"))?);
    }

    if base_rows.is_empty() {
        return Ok(Vec::new());
    }

    let placeholders = vec!["?"; base_rows.len()].join(",");
    let count_sql = format!(
        "
        SELECT parent_container_id, COUNT(*) AS child_count
        FROM container_children
        WHERE parent_container_id IN ({placeholders})
        GROUP BY parent_container_id
        "
    );
    let count_params: Vec<Value> = base_rows.iter().map(|(id, ..)| Value::Integer(*id)).collect();

    let mut count_stmt = conn
        .prepare(&count_sql)
        .map_err(|e| format!("failed to prepare combine child-count query: {e}"))?;

    let count_rows = count_stmt
        .query_map(params_from_iter(count_params.iter()), |row| {
            Ok((row.get::<_, i64>(0)?, row.get::<_, i64>(1)?))
        })
        .map_err(|e| format!("failed to query combine child counts: {e}"))?;

    let mut child_count_by_id: HashMap<i64, i64> = HashMap::new();
    for row in count_rows {
        let (container_id, child_count) =
            row.map_err(|e| format!("failed to map combine child-count row: {e}"))?;
        child_count_by_id.insert(container_id, child_count);
    }

    let out = base_rows
        .into_iter()
        .map(
            |(id, container_type, display_name, source_path, updated_at, include_children)| {
                ContainerRecord {
                    id,
                    container_type,
                    display_name,
                    source_path,
                    updated_at,
                    child_count: child_count_by_id.get(&id).copied().unwrap_or(0),
                    include_children_in_search: include_children.map(|v| v != 0),
                }
            },
        )
        .collect();

    Ok(out)
}

#[tauri::command]
fn list_containers_for_combining(
    app: tauri::AppHandle,
    query: Option<String>,
    include_archive_virtual: Option<bool>,
    limit: Option<u32>,
) -> Result<Vec<ContainerRecord>, String> {
    let conn = open_db(&app)?;
    list_containers_for_combining_for_connection(&conn, query, include_archive_virtual, limit)
}

#[tauri::command]
fn create_combined_container(
    app: tauri::AppHandle,
    display_name: String,
    child_container_ids: Vec<i64>,
    include_children_in_search: Option<bool>,
) -> Result<ContainerRecord, String> {
    let mut conn = open_db(&app)?;
    let trimmed_name = display_name.trim();
    if trimmed_name.is_empty() {
        return Err("combined container name is required".to_string());
    }

    let include_children = include_children_in_search.unwrap_or(true);
    let source_path = format!(
        "combined://{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(|e| format!("failed to generate combined container source path: {e}"))?
            .as_nanos()
    );

    let tx = conn
        .transaction()
        .map_err(|e| format!("failed to start create combined transaction: {e}"))?;

    tx.execute(
        "
        INSERT INTO containers(container_type, display_name, source_path)
        VALUES ('combined', ?, ?)
        ",
        params![trimmed_name, source_path],
    )
    .map_err(|e| format!("failed to insert combined container: {e}"))?;

    let container_id = tx.last_insert_rowid();

    tx.execute(
        "
        INSERT INTO combined_container_meta(container_id, include_children_in_search, created_at, updated_at)
        VALUES (?, ?, datetime('now'), datetime('now'))
        ",
        params![container_id, if include_children { 1 } else { 0 }],
    )
    .map_err(|e| format!("failed to insert combined container metadata: {e}"))?;

    insert_combined_container_child_links(&tx, container_id, &child_container_ids)?;

    tx.commit()
        .map_err(|e| format!("failed to commit combined container creation: {e}"))?;

    rebuild_combined_container_thumbnail_slots(&conn, container_id, 16)?;

    conn.query_row(
        "
        SELECT
            c.id,
            c.container_type,
            c.display_name,
            c.source_path,
            c.updated_at,
            COALESCE(child_counts.child_count, 0) AS child_count,
            CASE
                WHEN c.container_type = 'combined' THEN COALESCE(ccm.include_children_in_search, 1)
                ELSE NULL
            END AS include_children_in_search
        FROM containers c
        LEFT JOIN (
            SELECT parent_container_id, COUNT(*) AS child_count
            FROM container_children
            GROUP BY parent_container_id
        ) AS child_counts ON child_counts.parent_container_id = c.id
        LEFT JOIN combined_container_meta ccm ON ccm.container_id = c.id
        WHERE c.id = ?
        ",
        [container_id],
        |row| {
            Ok(ContainerRecord {
                id: row.get(0)?,
                container_type: row.get(1)?,
                display_name: row.get(2)?,
                source_path: row.get(3)?,
                updated_at: row.get(4)?,
                child_count: row.get(5)?,
                include_children_in_search: row.get::<_, Option<i64>>(6)?.map(|v| v != 0),
            })
        },
    )
    .map_err(|e| format!("failed to load created combined container: {e}"))
}

#[tauri::command]
fn update_combined_container(
    app: tauri::AppHandle,
    container_id: i64,
    display_name: String,
    child_container_ids: Vec<i64>,
    include_children_in_search: Option<bool>,
) -> Result<ContainerRecord, String> {
    let mut conn = open_db(&app)?;
    let trimmed_name = display_name.trim();
    if trimmed_name.is_empty() {
        return Err("combined container name is required".to_string());
    }

    let container_type = conn
        .query_row(
            "SELECT container_type FROM containers WHERE id = ?",
            [container_id],
            |row| row.get::<_, String>(0),
        )
        .map_err(|e| format!("failed to resolve combined container {container_id}: {e}"))?;
    if container_type != "combined" {
        return Err(format!("container {container_id} is not a combined container"));
    }

    let include_children = include_children_in_search.unwrap_or(true);

    let tx = conn
        .transaction()
        .map_err(|e| format!("failed to start update combined transaction: {e}"))?;

    tx.execute(
        "
        UPDATE containers
        SET display_name = ?, updated_at = datetime('now')
        WHERE id = ?
        ",
        params![trimmed_name, container_id],
    )
    .map_err(|e| format!("failed to update combined container {container_id}: {e}"))?;

    tx.execute(
        "
        INSERT INTO combined_container_meta(container_id, include_children_in_search, created_at, updated_at)
        VALUES (?, ?, datetime('now'), datetime('now'))
        ON CONFLICT(container_id) DO UPDATE SET
            include_children_in_search = excluded.include_children_in_search,
            updated_at = datetime('now')
        ",
        params![container_id, if include_children { 1 } else { 0 }],
    )
    .map_err(|e| format!("failed to update combined container metadata for {container_id}: {e}"))?;

    tx.execute(
        "DELETE FROM container_children WHERE parent_container_id = ?",
        [container_id],
    )
    .map_err(|e| format!("failed to clear combined container child links for {container_id}: {e}"))?;

    insert_combined_container_child_links(&tx, container_id, &child_container_ids)?;

    tx.commit()
        .map_err(|e| format!("failed to commit combined container update for {container_id}: {e}"))?;

    rebuild_combined_container_thumbnail_slots(&conn, container_id, 16)?;

    conn.query_row(
        "
        SELECT
            c.id,
            c.container_type,
            c.display_name,
            c.source_path,
            c.updated_at,
            COALESCE(child_counts.child_count, 0) AS child_count,
            CASE
                WHEN c.container_type = 'combined' THEN COALESCE(ccm.include_children_in_search, 1)
                ELSE NULL
            END AS include_children_in_search
        FROM containers c
        LEFT JOIN (
            SELECT parent_container_id, COUNT(*) AS child_count
            FROM container_children
            GROUP BY parent_container_id
        ) AS child_counts ON child_counts.parent_container_id = c.id
        LEFT JOIN combined_container_meta ccm ON ccm.container_id = c.id
        WHERE c.id = ?
        ",
        [container_id],
        |row| {
            Ok(ContainerRecord {
                id: row.get(0)?,
                container_type: row.get(1)?,
                display_name: row.get(2)?,
                source_path: row.get(3)?,
                updated_at: row.get(4)?,
                child_count: row.get(5)?,
                include_children_in_search: row.get::<_, Option<i64>>(6)?.map(|v| v != 0),
            })
        },
    )
    .map_err(|e| format!("failed to load updated combined container {container_id}: {e}"))
}

#[tauri::command]
fn get_combined_container_detail(
    app: tauri::AppHandle,
    container_id: i64,
) -> Result<CombinedContainerDetail, String> {
    let conn = open_db(&app)?;

    let (display_name, container_type, include_children) = conn
        .query_row(
            "
            SELECT
                c.display_name,
                c.container_type,
                COALESCE(ccm.include_children_in_search, 1)
            FROM containers c
            LEFT JOIN combined_container_meta ccm ON ccm.container_id = c.id
            WHERE c.id = ?
            ",
            [container_id],
            |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, i64>(2)?,
                ))
            },
        )
        .map_err(|e| format!("failed to load combined container detail for {container_id}: {e}"))?;

    if container_type != "combined" {
        return Err(format!("container {container_id} is not a combined container"));
    }

    let mut child_stmt = conn
        .prepare(
            "
            SELECT child_container_id
            FROM container_children
            WHERE parent_container_id = ?
            ORDER BY child_container_id ASC
            ",
        )
        .map_err(|e| format!("failed to prepare combined container child query: {e}"))?;
    let child_rows = child_stmt
        .query_map([container_id], |row| row.get::<_, i64>(0))
        .map_err(|e| format!("failed to query combined container children: {e}"))?;

    let mut child_container_ids = Vec::new();
    for row in child_rows {
        child_container_ids
            .push(row.map_err(|e| format!("failed to map combined container child row: {e}"))?);
    }

    Ok(CombinedContainerDetail {
        container_id,
        display_name,
        include_children_in_search: include_children != 0,
        child_container_ids,
    })
}

#[tauri::command]
fn delete_combined_container(app: tauri::AppHandle, container_id: i64) -> Result<String, String> {
    let conn = open_db(&app)?;

    let container_type = conn
        .query_row(
            "SELECT container_type FROM containers WHERE id = ?",
            [container_id],
            |row| row.get::<_, String>(0),
        )
        .map_err(|e| format!("failed to resolve combined container {container_id}: {e}"))?;

    if container_type != "combined" {
        return Err(format!("container {container_id} is not a combined container"));
    }

    let deleted = conn
        .execute("DELETE FROM containers WHERE id = ?", [container_id])
        .map_err(|e| format!("failed to delete combined container {container_id}: {e}"))?;

    if deleted == 0 {
        return Err(format!("combined container {container_id} was not deleted"));
    }

    Ok(format!("combined container {container_id} deleted"))
}

#[tauri::command]
fn get_file_classification(
    app: tauri::AppHandle,
    file_id: i64,
) -> Result<FileClassification, String> {
    let conn = open_db(&app)?;

    let mut tags_stmt = conn
        .prepare(
            "
            SELECT t.name
            FROM file_tags ft
            INNER JOIN tags t ON t.id = ft.tag_id
            WHERE ft.file_id = ?
            ORDER BY t.name ASC
            ",
        )
        .map_err(|e| format!("failed to prepare tags query: {e}"))?;

    let tags_rows = tags_stmt
        .query_map([file_id], |row| row.get::<_, String>(0))
        .map_err(|e| format!("failed to query tags: {e}"))?;

    let mut tags = Vec::new();
    for row in tags_rows {
        tags.push(row.map_err(|e| format!("failed to map tag row: {e}"))?);
    }

    let rating = conn
        .query_row(
            "SELECT rating FROM file_ratings WHERE file_id = ?",
            [file_id],
            |row| row.get::<_, i64>(0),
        )
        .ok();

    Ok(FileClassification { tags, rating })
}

fn search_tags_for_connection(conn: &Connection, query: &str) -> Result<Vec<String>, String> {
    let escaped_query = query
        .trim()
        .replace('\\', "\\\\")
        .replace('%', "\\%")
        .replace('_', "\\_");
    let prefix = format!("{escaped_query}%");
    let mut stmt = conn
        .prepare(
            r"
            SELECT name
            FROM tags
            WHERE name COLLATE NOCASE LIKE ?1 ESCAPE '\'
            ORDER BY name COLLATE NOCASE ASC, name ASC
            LIMIT 50
            ",
        )
        .map_err(|e| format!("failed to prepare tag search: {e}"))?;

    let rows = stmt
        .query_map([prefix], |row| row.get::<_, String>(0))
        .map_err(|e| format!("failed to query tags: {e}"))?;

    let mut tags = Vec::new();
    for row in rows {
        tags.push(row.map_err(|e| format!("failed to map tag row: {e}"))?);
    }
    Ok(tags)
}

#[tauri::command]
fn search_tags(app: tauri::AppHandle, query: String) -> Result<Vec<String>, String> {
    let conn = open_db(&app)?;
    search_tags_for_connection(&conn, &query)
}

#[tauri::command]
fn save_file_classification(
    app: tauri::AppHandle,
    file_id: i64,
    tags: Vec<String>,
    rating: Option<i64>,
) -> Result<String, String> {
    if let Some(value) = rating {
        if !(1..=5).contains(&value) {
            return Err("rating must be in range 1..=5".to_string());
        }
    }

    let mut conn = open_db(&app)?;
    conn.execute("PRAGMA foreign_keys = ON", [])
        .map_err(|e| format!("failed to enable foreign keys: {e}"))?;

    let tx = conn
        .transaction()
        .map_err(|e| format!("failed to start transaction: {e}"))?;

    tx.execute("DELETE FROM file_tags WHERE file_id = ?", [file_id])
        .map_err(|e| format!("failed to clear existing tags: {e}"))?;

    let mut normalized_tags = Vec::new();
    for tag in tags {
        let trimmed = tag.trim();
        if trimmed.is_empty() {
            continue;
        }
        if !normalized_tags.iter().any(|existing: &String| existing == trimmed) {
            normalized_tags.push(trimmed.to_string());
        }
    }

    for tag in normalized_tags {
        tx.execute("INSERT OR IGNORE INTO tags(name) VALUES (?)", [tag.as_str()])
            .map_err(|e| format!("failed to insert tag '{tag}': {e}"))?;

        let tag_id = tx
            .query_row("SELECT id FROM tags WHERE name = ?", [tag.as_str()], |row| {
                row.get::<_, i64>(0)
            })
            .map_err(|e| format!("failed to resolve tag id for '{tag}': {e}"))?;

        tx.execute(
            "INSERT OR IGNORE INTO file_tags(file_id, tag_id) VALUES (?, ?)",
            params![file_id, tag_id],
        )
        .map_err(|e| format!("failed to link tag '{tag}' to file: {e}"))?;
    }

    match rating {
        Some(value) => {
            tx.execute(
                "
                INSERT INTO file_ratings(file_id, rating, updated_at)
                VALUES (?, ?, datetime('now'))
                ON CONFLICT(file_id) DO UPDATE SET
                  rating = excluded.rating,
                  updated_at = datetime('now')
                ",
                params![file_id, value],
            )
            .map_err(|e| format!("failed to upsert rating: {e}"))?;
        }
        None => {
            tx.execute("DELETE FROM file_ratings WHERE file_id = ?", [file_id])
                .map_err(|e| format!("failed to clear rating: {e}"))?;
        }
    }

    tx.commit()
        .map_err(|e| format!("failed to commit classification update: {e}"))?;

    Ok("classification saved".to_string())
}

fn execute_registration_benchmark_cli(
    app: &tauri::AppHandle,
    options: &RegistrationBenchmarkCliOptions,
) -> Result<RegistrationBenchmarkCliSummary, String> {
    if let Some(db_path) = &options.db_path {
        env::set_var(DB_PATH_OVERRIDE_ENV, db_path);
    }

    init_database(app.clone())?;

    if options.start_delay_seconds > 0 {
        thread::sleep(Duration::from_secs(options.start_delay_seconds));
    }

    let mut measurements = Vec::new();
    for folder_path in &options.paths {
        let resolved_folder = std::fs::canonicalize(folder_path)
            .unwrap_or_else(|_| PathBuf::from(folder_path))
            .to_string_lossy()
            .to_string();

        for run_index in 1..=options.runs {
            let run_started = Instant::now();
            let outcome = register_folder_blocking(
                app,
                &resolved_folder,
                Arc::new(AtomicBool::new(false)),
                &options.perf_options,
            )?;

            measurements.push(RegistrationBenchmarkCliRunResult {
                scenario: options.scenario.clone(),
                folder_path: resolved_folder.clone(),
                run_index,
                discovery_mode: options.perf_options.discovery_mode.as_str().to_string(),
                hash_chunk_kib: u64::try_from(options.perf_options.hash_chunk_bytes / 1024)
                    .unwrap_or(u64::MAX),
                unchanged_file_mode: options
                    .perf_options
                    .unchanged_file_mode
                    .as_str()
                    .to_string(),
                wall_elapsed_ms: elapsed_ms(run_started),
                result: outcome.result,
            });
        }
    }

    if options.db_path.is_some() {
        env::remove_var(DB_PATH_OVERRIDE_ENV);
    }

    Ok(RegistrationBenchmarkCliSummary {
        preset: options.preset.clone(),
        discovery_mode: options.perf_options.discovery_mode.as_str().to_string(),
        hash_chunk_kib: u64::try_from(options.perf_options.hash_chunk_bytes / 1024)
            .unwrap_or(u64::MAX),
        unchanged_file_mode: options
            .perf_options
            .unchanged_file_mode
            .as_str()
            .to_string(),
        runs_per_path: options.runs,
        start_delay_seconds: options.start_delay_seconds,
        db_path: options.db_path.clone(),
        measurements,
    })
}

fn run_registration_benchmark_cli(options: RegistrationBenchmarkCliOptions) -> Result<(), String> {
    let options_for_setup = Arc::new(options);

    tauri::Builder::default()
        .setup(move |app| {
            let outcome = execute_registration_benchmark_cli(app.handle(), options_for_setup.as_ref());

            match outcome {
                Ok(summary) => {
                    let output = serde_json::to_string_pretty(&summary)
                        .map_err(|e| e.to_string())
                        .unwrap_or_else(|e| format!("{{\"error\":\"{e}\"}}"));

                    println!("{output}");

                    if let Some(output_path) = &options_for_setup.output_path {
                        if let Some(parent) = Path::new(output_path).parent() {
                            let _ = std::fs::create_dir_all(parent);
                        }
                        if let Err(err) = std::fs::write(output_path, output.as_bytes()) {
                            eprintln!(
                                "failed to write benchmark output file {}: {}",
                                output_path, err
                            );
                            std::process::exit(1);
                        }
                    }

                    std::process::exit(0);
                }
                Err(err) => {
                    eprintln!("registration benchmark failed: {err}");
                    std::process::exit(1);
                }
            }
        })
        .run(tauri::generate_context!())
        .map_err(|e| format!("failed to launch benchmark mode: {e}"))?;

    Ok(())
}

fn run_tauri_app() {
    tauri::Builder::default()
        .manage(RegisterControl::default())
        .manage(ThumbnailJobQueue::default())
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_dialog::init())
        .invoke_handler(tauri::generate_handler![
            init_database,
            register_folder,
            cancel_register,
            list_recent_files,
            get_archive_traversal_depth,
            set_archive_traversal_depth,
            list_recent_containers,
            list_container_children,
            list_container_thumbnails,
            backfill_archive_container_thumbnails,
            inspect_thumbnail_cache,
            cleanup_thumbnail_cache,
            repair_stale_file_references,
            list_registration_benchmarks,
            search_files,
            list_duplicate_groups,
            get_duplicate_overview,
            list_quarantined_duplicates,
            move_duplicate_file_to_directory,
            quarantine_duplicate_file,
            undo_quarantined_duplicate,
            purge_quarantined_duplicate,
            purge_all_quarantined_duplicates,
            search_containers,
            list_containers_for_combining,
            create_combined_container,
            update_combined_container,
            get_combined_container_detail,
            delete_combined_container,
            get_file_classification,
            search_tags,
            save_file_classification
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}

pub fn run_with_cli_args(args: &[String]) -> Result<(), String> {
    match parse_registration_benchmark_cli_args(args)? {
        Some(options) => run_registration_benchmark_cli(options),
        None => {
            run_tauri_app();
            Ok(())
        }
    }
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    run_tauri_app();
}

#[cfg(test)]
mod tests {
    use super::{
        active_archive_extract_dirs, archive_traversal_depth_for_connection,
        build_non_leaf_aggregate_slots, cleanup_stale_archive_extract_dirs_in_root,
        collect_media_and_nested_archives_in_dir, configure_db_connection,
        detect_container_type, enqueue_thumbnail_task,
        existing_file_matches_unchanged_hint, file_has_duplicate_peer,
        get_duplicate_overview_for_connection, injected_background_task_error,
        is_archive_container_extension, is_image_extension, is_video_extension,
        list_container_children_for_connection, list_containers_for_combining_for_connection,
        list_duplicate_groups_for_connection, list_quarantined_duplicates_for_connection,
        list_recent_containers_for_connection, list_recent_files_for_connection,
        list_registration_benchmarks_for_connection, list_stale_archive_extract_dirs_in_root,
        normalize_extension_from_path, path_is_quarantine_path,
        purge_all_quarantined_duplicates_for_connection,
        purge_quarantined_duplicate_for_connection, rebuild_image_group_containers,
        record_registration_benchmark_run, remove_file_and_orphaned_container,
        repair_stale_file_references_for_connection, scan_archive_extracted_images,
        search_containers_for_connection, search_files_for_connection, search_tags_for_connection,
        set_archive_traversal_depth_for_connection, split_tags_csv,
        thumbnail_data_url_from_path_cached, unique_destination_path,
        update_file_record_and_container_for_move, upsert_file_container,
        BackgroundThumbnailTask, TempExtractDir, ThumbnailJobQueue, ThumbnailTaskKind,
        DB_BUSY_TIMEOUT_MS,
    };
    use rusqlite::{params, params_from_iter, Connection};
    use std::collections::HashMap;
    use std::fs;
    use std::path::{Path, PathBuf};
    use std::time::Instant;

    fn create_file(path: &Path) {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).expect("failed to create parent directory for test file");
        }
        fs::write(path, b"x").expect("failed to create test file");
    }

    fn create_duplicate_query_schema(conn: &Connection) {
        conn.execute_batch(
            "
            CREATE TABLE files (
              id INTEGER PRIMARY KEY,
              hash TEXT NOT NULL,
              size INTEGER NOT NULL,
              path TEXT NOT NULL UNIQUE,
              filename TEXT NOT NULL,
                            source_created_unix_ms INTEGER,
                            source_created_source TEXT NOT NULL DEFAULT 'unknown',
              created_at TEXT NOT NULL DEFAULT (datetime('now')),
              updated_at TEXT NOT NULL DEFAULT (datetime('now'))
            );
            CREATE INDEX idx_files_hash_size ON files(hash, size);
            CREATE TABLE thumbnails (
              file_id INTEGER PRIMARY KEY,
              thumbnail_path TEXT NOT NULL,
              created_at TEXT NOT NULL DEFAULT (datetime('now')),
              updated_at TEXT NOT NULL DEFAULT (datetime('now'))
            );
            CREATE TABLE file_ratings (
              file_id INTEGER PRIMARY KEY,
              rating INTEGER NOT NULL,
              updated_at TEXT NOT NULL DEFAULT (datetime('now'))
            );
            CREATE TABLE tags (
              id INTEGER PRIMARY KEY,
              name TEXT NOT NULL UNIQUE,
              created_at TEXT NOT NULL DEFAULT (datetime('now'))
            );
            CREATE INDEX idx_tags_name_nocase ON tags(name COLLATE NOCASE);
            CREATE TABLE file_tags (
              file_id INTEGER NOT NULL,
              tag_id INTEGER NOT NULL,
              created_at TEXT NOT NULL DEFAULT (datetime('now')),
              PRIMARY KEY (file_id, tag_id)
            );
            ",
        )
        .expect("duplicate query schema should be creatable");
    }

    fn create_file_and_container_schema(conn: &Connection) {
        conn.execute_batch(
            "
            CREATE TABLE files (
              id INTEGER PRIMARY KEY,
              hash TEXT NOT NULL,
              size INTEGER NOT NULL,
              path TEXT NOT NULL UNIQUE,
              filename TEXT NOT NULL,
                            source_created_unix_ms INTEGER,
                            source_created_source TEXT NOT NULL DEFAULT 'unknown',
              created_at TEXT NOT NULL DEFAULT (datetime('now')),
              updated_at TEXT NOT NULL DEFAULT (datetime('now'))
            );
            CREATE TABLE containers (
              id INTEGER PRIMARY KEY,
              container_type TEXT NOT NULL,
              display_name TEXT NOT NULL,
              source_path TEXT NOT NULL,
                            source_created_unix_ms INTEGER,
              created_at TEXT NOT NULL DEFAULT (datetime('now')),
              updated_at TEXT NOT NULL DEFAULT (datetime('now'))
            );
            CREATE TABLE file_containers (
              file_id INTEGER PRIMARY KEY,
              container_id INTEGER NOT NULL
            );
            ",
        )
        .expect("file and container schema should be creatable");
    }

    fn create_quarantine_query_schema(conn: &Connection) {
        conn.execute_batch(
            "
            CREATE TABLE files (
              id INTEGER PRIMARY KEY,
              hash TEXT NOT NULL,
              size INTEGER NOT NULL,
              path TEXT NOT NULL UNIQUE,
              filename TEXT NOT NULL,
              source_created_unix_ms INTEGER,
              source_created_source TEXT NOT NULL DEFAULT 'unknown',
              created_at TEXT NOT NULL DEFAULT (datetime('now')),
              updated_at TEXT NOT NULL DEFAULT (datetime('now'))
            );
            CREATE TABLE thumbnails (
              file_id INTEGER PRIMARY KEY,
              thumbnail_path TEXT NOT NULL,
              created_at TEXT NOT NULL DEFAULT (datetime('now')),
              updated_at TEXT NOT NULL DEFAULT (datetime('now'))
            );
            CREATE TABLE duplicate_quarantine_history (
              id INTEGER PRIMARY KEY,
              file_id INTEGER NOT NULL,
              original_path TEXT NOT NULL,
              quarantine_path TEXT NOT NULL,
              quarantined_at TEXT NOT NULL DEFAULT (datetime('now')),
              restored_at TEXT,
              purged_at TEXT
            );
            CREATE INDEX idx_duplicate_quarantine_history_file_id ON duplicate_quarantine_history(file_id);
            CREATE INDEX idx_duplicate_quarantine_history_active_id
                ON duplicate_quarantine_history(id DESC)
                WHERE restored_at IS NULL AND purged_at IS NULL;
            ",
        )
        .expect("quarantine query schema should be creatable");
    }

    fn create_duplicate_overview_schema(conn: &Connection) {
        conn.execute_batch(
            "
            CREATE TABLE files (
              id INTEGER PRIMARY KEY,
              hash TEXT NOT NULL,
              size INTEGER NOT NULL,
              path TEXT NOT NULL UNIQUE,
              filename TEXT NOT NULL,
              created_at TEXT NOT NULL DEFAULT (datetime('now')),
              updated_at TEXT NOT NULL DEFAULT (datetime('now'))
            );
            CREATE INDEX idx_files_hash_size ON files(hash, size);
            CREATE TABLE containers (
              id INTEGER PRIMARY KEY,
              container_type TEXT NOT NULL,
              display_name TEXT NOT NULL,
              source_path TEXT NOT NULL,
              created_at TEXT NOT NULL DEFAULT (datetime('now')),
              updated_at TEXT NOT NULL DEFAULT (datetime('now'))
            );
            CREATE TABLE file_containers (
              file_id INTEGER PRIMARY KEY,
              container_id INTEGER NOT NULL
            );
            CREATE TABLE container_children (
              parent_container_id INTEGER NOT NULL,
              child_container_id INTEGER NOT NULL,
              created_at TEXT NOT NULL DEFAULT (datetime('now')),
              PRIMARY KEY (parent_container_id, child_container_id)
            );
            CREATE TABLE duplicate_quarantine_history (
              id INTEGER PRIMARY KEY,
              file_id INTEGER NOT NULL,
              original_path TEXT NOT NULL,
              quarantine_path TEXT NOT NULL,
              quarantined_at TEXT NOT NULL DEFAULT (datetime('now')),
              restored_at TEXT,
              purged_at TEXT
            );
            CREATE INDEX idx_duplicate_quarantine_history_active_id
                ON duplicate_quarantine_history(id DESC)
                WHERE restored_at IS NULL AND purged_at IS NULL;
            ",
        )
        .expect("duplicate overview schema should be creatable");
    }

    fn create_search_schema(conn: &Connection) {
        conn.execute_batch(
            "
                        CREATE TABLE files (
                            id INTEGER PRIMARY KEY,
                            hash TEXT NOT NULL,
                            size INTEGER NOT NULL,
                            path TEXT NOT NULL UNIQUE,
                            filename TEXT NOT NULL,
                            source_created_unix_ms INTEGER,
                            source_created_source TEXT NOT NULL DEFAULT 'unknown',
                            created_at TEXT NOT NULL DEFAULT (datetime('now')),
                            updated_at TEXT NOT NULL DEFAULT (datetime('now'))
                        );
                        CREATE TABLE thumbnails (
                            file_id INTEGER PRIMARY KEY,
                            thumbnail_path TEXT NOT NULL,
                            created_at TEXT NOT NULL DEFAULT (datetime('now')),
                            updated_at TEXT NOT NULL DEFAULT (datetime('now'))
                        );
                        CREATE TABLE file_ratings (
                            file_id INTEGER PRIMARY KEY,
                            rating INTEGER NOT NULL,
                            updated_at TEXT NOT NULL DEFAULT (datetime('now'))
                        );
                        CREATE TABLE tags (
                            id INTEGER PRIMARY KEY,
                            name TEXT NOT NULL UNIQUE,
                            created_at TEXT NOT NULL DEFAULT (datetime('now'))
                        );
                        CREATE TABLE file_tags (
                            file_id INTEGER NOT NULL,
                            tag_id INTEGER NOT NULL,
                            created_at TEXT NOT NULL DEFAULT (datetime('now')),
                            PRIMARY KEY (file_id, tag_id)
                        );
                        CREATE TABLE containers (
                            id INTEGER PRIMARY KEY,
                            container_type TEXT NOT NULL,
                            display_name TEXT NOT NULL,
                            source_path TEXT NOT NULL,
                            source_created_unix_ms INTEGER,
                            created_at TEXT NOT NULL DEFAULT (datetime('now')),
                            updated_at TEXT NOT NULL DEFAULT (datetime('now'))
                        );
                        CREATE TABLE container_children (
                            parent_container_id INTEGER NOT NULL,
                            child_container_id INTEGER NOT NULL,
                            created_at TEXT NOT NULL DEFAULT (datetime('now')),
                            PRIMARY KEY (parent_container_id, child_container_id)
                        );
                        CREATE TABLE combined_container_meta (
                            container_id INTEGER PRIMARY KEY,
                            include_children_in_search INTEGER NOT NULL DEFAULT 1,
                            created_at TEXT NOT NULL DEFAULT (datetime('now')),
                            updated_at TEXT NOT NULL DEFAULT (datetime('now'))
                        );
                        CREATE TABLE container_thumbnails (
                            container_id INTEGER NOT NULL,
                            slot_index INTEGER NOT NULL,
                            thumbnail_path TEXT NOT NULL,
                            created_at TEXT NOT NULL DEFAULT (datetime('now')),
                            updated_at TEXT NOT NULL DEFAULT (datetime('now')),
                            PRIMARY KEY (container_id, slot_index)
                        );
                        CREATE INDEX idx_files_updated_at ON files(updated_at, id);
                        CREATE INDEX idx_containers_updated_at ON containers(updated_at);
                        CREATE INDEX idx_container_children_parent ON container_children(parent_container_id);
                        CREATE INDEX idx_container_children_child ON container_children(child_container_id);
                        CREATE INDEX idx_container_thumbnails_container_id ON container_thumbnails(container_id);
                        CREATE INDEX idx_file_tags_file_id ON file_tags(file_id);
                        CREATE INDEX idx_file_tags_tag_id ON file_tags(tag_id);
                        CREATE INDEX idx_file_tags_tag_id_file_id ON file_tags(tag_id, file_id);
                        CREATE INDEX idx_file_ratings_rating ON file_ratings(rating);
                        CREATE INDEX idx_file_ratings_rating_file_id ON file_ratings(rating, file_id);
                        ",
        )
        .expect("search schema should be creatable");
    }

    #[test]
    fn scan_archive_images_detects_nested_variants() {
        let base = std::env::temp_dir().join(format!(
            "thumbscontainer_test_nested_{}",
            std::process::id()
        ));
        if base.exists() {
            let _ = fs::remove_dir_all(&base);
        }
        fs::create_dir_all(&base).expect("failed to create test temp dir");

        let img_a = base.join("folder/subfolder1/image_a.JPG");
        let img_b = base.join("folder/subfolder2/image_b.jPeG");
        let img_c = base.join("folder/subfolder3/image_c.jfif");
        let txt = base.join("folder/readme.txt");
        let no_ext = base.join("folder/subfolder4/cover");

        create_file(&img_a);
        create_file(&img_b);
        create_file(&img_c);
        create_file(&txt);
        create_file(&no_ext);

        let scan = scan_archive_extracted_images(&base).expect("scan should succeed");

        assert_eq!(scan.extracted_file_count, 5);
        assert_eq!(scan.image_candidates.len(), 3);

        let mut found: Vec<PathBuf> = scan.image_candidates;
        found.sort();
        assert!(found.contains(&img_a));
        assert!(found.contains(&img_b));
        assert!(found.contains(&img_c));

        fs::remove_dir_all(&base).expect("failed to clean up test temp dir");
    }

    #[test]
    fn normalize_extension_trims_and_lowercases() {
        let path = Path::new("C:/tmp/FILE.JpEg ");
        assert_eq!(normalize_extension_from_path(path), "jpeg");
    }

    #[test]
    fn collect_media_and_nested_archives_orders_and_classifies_entries() {
        let base = std::env::temp_dir().join(format!(
            "thumbscontainer_test_virtual_nested_{}",
            std::process::id()
        ));
        if base.exists() {
            let _ = fs::remove_dir_all(&base);
        }
        fs::create_dir_all(&base).expect("failed to create test temp dir");

        let img = base.join("z_dir/frame01.JPG");
        let video = base.join("a_dir/clip01.MKV");
        let nested = base.join("m_dir/inner_pack.zip");
        let other = base.join("readme.txt");

        create_file(&img);
        create_file(&video);
        create_file(&nested);
        create_file(&other);

        let (media, nested_archives) = collect_media_and_nested_archives_in_dir(&base, Some("outer/archive.zip"));

        assert_eq!(media.len(), 2);
        assert_eq!(nested_archives.len(), 1);

        assert_eq!(media[0].relative_path, "outer/archive.zip/a_dir/clip01.MKV");
        assert_eq!(media[0].media_kind, "video");
        assert_eq!(media[1].relative_path, "outer/archive.zip/z_dir/frame01.JPG");
        assert_eq!(media[1].media_kind, "image");

        assert_eq!(
            nested_archives[0].archive_logical_path,
            "outer/archive.zip/m_dir/inner_pack.zip"
        );

        fs::remove_dir_all(&base).expect("failed to clean up test temp dir");
    }

    #[test]
    fn non_leaf_aggregate_distributes_slots_evenly_when_children_are_fewer_than_slots() {
        let child_slots = vec![
            vec!["a0".to_string(), "a1".to_string()],
            vec!["b0".to_string()],
            vec!["c0".to_string(), "c1".to_string(), "c2".to_string()],
        ];

        let slots = build_non_leaf_aggregate_slots(&child_slots, 8);
        assert_eq!(slots.len(), 8);

        // Deterministic round-robin distribution: 3,3,2 allocation across children.
        let a_count = slots.iter().filter(|v| v.starts_with('a')).count();
        let b_count = slots.iter().filter(|v| v.starts_with('b')).count();
        let c_count = slots.iter().filter(|v| v.starts_with('c')).count();
        assert_eq!(a_count, 3);
        assert_eq!(b_count, 3);
        assert_eq!(c_count, 2);
    }

    #[test]
    fn archive_traversal_depth_is_persisted_and_clamped() {
        let conn = Connection::open_in_memory().expect("in-memory db should open");
        conn.execute_batch(
            "CREATE TABLE app_settings (
                key TEXT PRIMARY KEY,
                value TEXT NOT NULL,
                updated_at TEXT NOT NULL DEFAULT (datetime('now'))
            );",
        )
        .expect("app_settings table should be creatable");

        assert_eq!(archive_traversal_depth_for_connection(&conn).unwrap(), 2);

        set_archive_traversal_depth_for_connection(&conn, 5).unwrap();
        assert_eq!(archive_traversal_depth_for_connection(&conn).unwrap(), 5);

        set_archive_traversal_depth_for_connection(&conn, 20).unwrap();
        assert_eq!(archive_traversal_depth_for_connection(&conn).unwrap(), 10);

        set_archive_traversal_depth_for_connection(&conn, 0).unwrap();
        assert_eq!(archive_traversal_depth_for_connection(&conn).unwrap(), 0);
    }

    #[test]
    fn search_files_applies_created_datetime_bounds_inclusive() {
        let conn = Connection::open_in_memory().expect("in-memory db should open");
        create_search_schema(&conn);

        conn.execute_batch(
            "
            INSERT INTO files(id, hash, size, path, filename, source_created_unix_ms, updated_at) VALUES
              (1, 'h1', 1, 'C:/media/a.jpg', 'a.jpg', 1_000, '2026-09-01 10:00:00'),
              (2, 'h2', 1, 'C:/media/b.jpg', 'b.jpg', 2_000, '2026-09-01 10:00:00'),
              (3, 'h3', 1, 'C:/media/c.jpg', 'c.jpg', 3_000, '2026-09-01 10:00:00');
            ",
        )
        .expect("file rows should insert");

        let after = search_files_for_connection(
            &conn,
            None,
            None,
            None,
            None,
            Some(2_000),
            None,
            Some(20),
        )
        .expect("after query should succeed");
        assert_eq!(after.len(), 2);
        assert!(after.iter().any(|f| f.id == 2));
        assert!(after.iter().any(|f| f.id == 3));

        let before = search_files_for_connection(
            &conn,
            None,
            None,
            None,
            None,
            None,
            Some(2_000),
            Some(20),
        )
        .expect("before query should succeed");
        assert_eq!(before.len(), 2);
        assert!(before.iter().any(|f| f.id == 1));
        assert!(before.iter().any(|f| f.id == 2));

        let between = search_files_for_connection(
            &conn,
            None,
            None,
            None,
            None,
            Some(2_000),
            Some(2_000),
            Some(20),
        )
        .expect("between query should succeed");
        assert_eq!(between.len(), 1);
        assert_eq!(between[0].id, 2);
    }

    #[test]
    fn search_containers_applies_created_datetime_bounds_inclusive() {
        let conn = Connection::open_in_memory().expect("in-memory db should open");
        create_search_schema(&conn);

        conn.execute_batch(
            "
            INSERT INTO containers(id, container_type, display_name, source_path, source_created_unix_ms, updated_at) VALUES
              (1, 'image', 'a.jpg', 'C:/media/a.jpg', 1_000, '2026-09-01 10:00:00'),
              (2, 'image', 'b.jpg', 'C:/media/b.jpg', 2_000, '2026-09-01 10:00:00'),
              (3, 'image', 'c.jpg', 'C:/media/c.jpg', 3_000, '2026-09-01 10:00:00');
            ",
        )
        .expect("container rows should insert");

        let after = search_containers_for_connection(
            &conn,
            None,
            None,
            Some(true),
            Some(true),
            Some(2_000),
            None,
            Some(20),
        )
        .expect("after container query should succeed");
        assert_eq!(after.len(), 2);
        assert!(after.iter().any(|c| c.id == 2));
        assert!(after.iter().any(|c| c.id == 3));

        let between = search_containers_for_connection(
            &conn,
            None,
            None,
            Some(true),
            Some(true),
            Some(2_000),
            Some(2_000),
            Some(20),
        )
        .expect("between container query should succeed");
        assert_eq!(between.len(), 1);
        assert_eq!(between[0].id, 2);
    }

    #[test]
    fn recent_files_query_plan_uses_updated_at_index() {
        let conn = Connection::open_in_memory().expect("in-memory db should open");
        create_search_schema(&conn);

        for idx in 0..200 {
            let updated_at = format!("2026-10-31 00:{:02}:00", idx % 60);
            let path = format!("C:/media/{idx}.jpg");
            let name = format!("{idx}.jpg");
            conn.execute(
                "
                INSERT INTO files(id, hash, size, path, filename, source_created_unix_ms, updated_at)
                VALUES (?, ?, 1, ?, ?, 1_000, ?)
                ",
                params![idx + 1, format!("h{idx}"), path, name, updated_at],
            )
            .expect("file row should insert");
        }

        let mut stmt = conn
            .prepare(
                "
                EXPLAIN QUERY PLAN
                SELECT f.id, f.path, f.filename, f.hash, f.size, f.created_at, f.source_created_unix_ms, t.thumbnail_path
                FROM files f
                LEFT JOIN thumbnails t ON t.file_id = f.id
                ORDER BY f.updated_at DESC, f.id DESC
                LIMIT 100
                ",
            )
            .expect("plan query should prepare");

        let rows = stmt
            .query_map([], |row| row.get::<_, String>(3))
            .expect("plan query should execute");
        let mut details: Vec<String> = Vec::new();
        for row in rows {
            details.push(row.expect("plan detail row should map"));
        }

        assert!(
            details.iter().any(|line| line.contains("idx_files_updated_at")),
            "expected query plan to use idx_files_updated_at, got: {:?}",
            details
        );
    }

    #[test]
    fn recent_containers_query_plan_uses_thumbnail_container_index() {
        let conn = Connection::open_in_memory().expect("in-memory db should open");
        create_search_schema(&conn);

        for idx in 0..120i64 {
            let container_type = if idx % 13 == 0 {
                "archive"
            } else if idx % 11 == 0 {
                "combined"
            } else {
                "image"
            };
            conn.execute(
                "
                INSERT INTO containers(id, container_type, display_name, source_path, updated_at)
                VALUES (?, ?, ?, ?, '2026-10-31 00:00:00')
                ",
                params![
                    idx + 1,
                    container_type,
                    format!("container-{idx}"),
                    format!("C:/media/{idx}"),
                ],
            )
            .expect("container row should insert");
            if container_type == "combined" {
                conn.execute(
                    "
                    INSERT INTO combined_container_meta(container_id, include_children_in_search)
                    VALUES (?, 1)
                    ",
                    [idx + 1],
                )
                .expect("combined meta row should insert");
            }
            if container_type == "archive" {
                let slot_cap = if idx % 2 == 0 { 16 } else { 8 };
                for slot in 0..slot_cap {
                    conn.execute(
                        "
                        INSERT INTO container_thumbnails(container_id, slot_index, thumbnail_path)
                        VALUES (?, ?, ?)
                        ",
                        params![idx + 1, slot, format!("thumb-{idx}-{slot}.jpg")],
                    )
                    .expect("container thumbnail row should insert");
                }
            }
        }

        let mut stmt = conn
            .prepare(
                "
                EXPLAIN QUERY PLAN
                SELECT
                    c.id,
                    c.container_type,
                    c.display_name,
                    c.source_path,
                    c.updated_at,
                    CASE
                        WHEN c.container_type = 'combined' THEN COALESCE(ccm.include_children_in_search, 1)
                        ELSE NULL
                    END AS include_children_in_search
                FROM containers AS c
                LEFT JOIN combined_container_meta ccm ON ccm.container_id = c.id
                WHERE c.container_type != 'archive_virtual'
                ORDER BY
                    CASE
                        WHEN c.container_type = 'archive'
                            AND NOT EXISTS (
                                SELECT 1
                                FROM container_thumbnails ct
                                WHERE ct.container_id = c.id
                                LIMIT 1 OFFSET 15
                            )
                        THEN 0
                        ELSE 1
                    END ASC,
                    c.updated_at DESC,
                    c.id DESC
                LIMIT 100
                ",
            )
            .expect("plan query should prepare");

        let rows = stmt
            .query_map([], |row| row.get::<_, String>(3))
            .expect("plan query should execute");
        let mut details: Vec<String> = Vec::new();
        for row in rows {
            details.push(row.expect("plan detail row should map"));
        }

        assert!(
            details.iter().any(|line| {
                line.contains("idx_container_thumbnails_container_id")
                    || line.contains("sqlite_autoindex_container_thumbnails_1")
            }),
            "expected query plan to use container_thumbnails container index, got: {:?}",
            details
        );
    }

    #[test]
    fn list_container_children_query_plan_uses_parent_index() {
        let conn = Connection::open_in_memory().expect("in-memory db should open");
        create_search_schema(&conn);

        for idx in 0..150i64 {
            let container_type = if idx % 9 == 0 { "combined" } else { "image" };
            conn.execute(
                "
                INSERT INTO containers(id, container_type, display_name, source_path, updated_at)
                VALUES (?, ?, ?, ?, '2026-10-31 00:00:00')
                ",
                params![
                    idx + 1,
                    container_type,
                    format!("container-{idx}"),
                    format!("C:/media/{idx}"),
                ],
            )
            .expect("container row should insert");
            if container_type == "combined" {
                conn.execute(
                    "
                    INSERT INTO combined_container_meta(container_id, include_children_in_search)
                    VALUES (?, 1)
                    ",
                    [idx + 1],
                )
                .expect("combined meta row should insert");
            }
        }
        for idx in 2..150i64 {
            conn.execute(
                "
                INSERT INTO container_children(parent_container_id, child_container_id)
                VALUES (?, ?)
                ",
                params![1, idx + 1],
            )
            .expect("child row should insert");
        }

        let mut stmt = conn
            .prepare(
                "
                EXPLAIN QUERY PLAN
                SELECT
                    c.id,
                    c.container_type,
                    c.display_name,
                    c.source_path,
                    c.updated_at,
                    CASE
                        WHEN c.container_type = 'combined' THEN COALESCE(ccm.include_children_in_search, 1)
                        ELSE NULL
                    END AS include_children_in_search
                FROM container_children cc
                INNER JOIN containers c ON c.id = cc.child_container_id
                LEFT JOIN combined_container_meta ccm ON ccm.container_id = c.id
                WHERE cc.parent_container_id = 1
                ORDER BY
                    CASE WHEN c.container_type = 'archive_virtual' THEN 0 ELSE 1 END ASC,
                    c.display_name ASC,
                    c.updated_at DESC,
                    c.id DESC
                ",
            )
            .expect("plan query should prepare");

        let rows = stmt
            .query_map([], |row| row.get::<_, String>(3))
            .expect("plan query should execute");
        let mut details: Vec<String> = Vec::new();
        for row in rows {
            details.push(row.expect("plan detail row should map"));
        }

        assert!(
            details.iter().any(|line| {
                line.contains("idx_container_children_parent")
                    || line.contains("sqlite_autoindex_container_children_1")
            }),
            "expected query plan to use container_children parent index, got: {:?}",
            details
        );
    }

    #[test]
    fn unchanged_file_hint_matches_when_path_size_and_modified_match() {
        let conn = Connection::open_in_memory().expect("in-memory db should open");
        conn.execute_batch(
            "
            CREATE TABLE files (
                id INTEGER PRIMARY KEY,
                hash TEXT NOT NULL,
                size INTEGER NOT NULL,
                path TEXT NOT NULL UNIQUE,
                filename TEXT NOT NULL,
                source_created_unix_ms INTEGER,
                source_created_source TEXT NOT NULL DEFAULT 'unknown',
                source_modified_unix_ms INTEGER,
                created_at TEXT NOT NULL DEFAULT (datetime('now')),
                updated_at TEXT NOT NULL DEFAULT (datetime('now'))
            );
            ",
        )
        .expect("files table should be creatable");
        conn.execute(
            "
            INSERT INTO files(id, hash, size, path, filename, source_modified_unix_ms)
            VALUES (1, 'h1', 123, 'C:/media/a.jpg', 'a.jpg', 10_000)
            ",
            [],
        )
        .expect("file row should insert");

        let matched = existing_file_matches_unchanged_hint(
            &conn,
            "C:/media/a.jpg",
            123,
            Some(10_000),
        )
        .expect("unchanged hint check should succeed");
        assert!(matched);
    }

    #[test]
    fn unchanged_file_hint_rejects_mismatch_or_missing_modified_time() {
        let conn = Connection::open_in_memory().expect("in-memory db should open");
        conn.execute_batch(
            "
            CREATE TABLE files (
                id INTEGER PRIMARY KEY,
                hash TEXT NOT NULL,
                size INTEGER NOT NULL,
                path TEXT NOT NULL UNIQUE,
                filename TEXT NOT NULL,
                source_created_unix_ms INTEGER,
                source_created_source TEXT NOT NULL DEFAULT 'unknown',
                source_modified_unix_ms INTEGER,
                created_at TEXT NOT NULL DEFAULT (datetime('now')),
                updated_at TEXT NOT NULL DEFAULT (datetime('now'))
            );
            ",
        )
        .expect("files table should be creatable");
        conn.execute(
            "
            INSERT INTO files(id, hash, size, path, filename, source_modified_unix_ms)
            VALUES (1, 'h1', 123, 'C:/media/a.jpg', 'a.jpg', 10_000)
            ",
            [],
        )
        .expect("file row should insert");

        let size_mismatch = existing_file_matches_unchanged_hint(
            &conn,
            "C:/media/a.jpg",
            456,
            Some(10_000),
        )
        .expect("unchanged hint check should succeed");
        assert!(!size_mismatch);

        let missing_modified = existing_file_matches_unchanged_hint(
            &conn,
            "C:/media/a.jpg",
            123,
            None,
        )
        .expect("unchanged hint check should succeed");
        assert!(!missing_modified);
    }

    #[test]
    fn list_containers_for_combining_excludes_archive_virtual_and_counts_children() {
        let conn = Connection::open_in_memory().expect("in-memory db should open");
        create_search_schema(&conn);

        conn.execute_batch(
            "
            INSERT INTO containers(id, container_type, display_name, source_path, updated_at) VALUES
              (1, 'combined', 'combined-a', 'combined://a', '2026-10-01 00:00:00'),
              (2, 'image', 'img-a', 'C:/media/a.jpg', '2026-10-01 00:00:01'),
              (3, 'archive_virtual', 'virt-a', 'archive://a', '2026-10-01 00:00:02'),
              (4, 'image', 'img-b', 'C:/media/b.jpg', '2026-10-01 00:00:03');
            INSERT INTO container_children(parent_container_id, child_container_id) VALUES
              (1, 2),
              (1, 4);
            INSERT INTO combined_container_meta(container_id, include_children_in_search) VALUES
              (1, 1);
            ",
        )
        .expect("container rows should insert");

        let results = list_containers_for_combining_for_connection(
            &conn,
            None,
            Some(false),
            Some(20),
        )
        .expect("combine candidate query should succeed");

        assert!(results.iter().all(|c| c.container_type != "archive_virtual"));
        let combined = results
            .iter()
            .find(|c| c.id == 1)
            .expect("combined container should be present");
        assert_eq!(combined.child_count, 2);
        assert_eq!(combined.include_children_in_search, Some(true));
    }

    #[test]
    fn search_containers_child_count_subquery_uses_parent_index() {
        let conn = Connection::open_in_memory().expect("in-memory db should open");
        create_search_schema(&conn);

        for idx in 0..50 {
            conn.execute(
                "
                INSERT INTO containers(id, container_type, display_name, source_path, updated_at)
                VALUES (?, 'image', ?, ?, '2026-10-31 00:00:00')
                ",
                params![
                    idx + 1,
                    format!("img-{idx}"),
                    format!("C:/media/{idx}.jpg"),
                ],
            )
            .expect("container row should insert");
        }
        for idx in 1..40 {
            conn.execute(
                "
                INSERT INTO container_children(parent_container_id, child_container_id)
                VALUES (?, ?)
                ",
                params![idx, idx + 1],
            )
            .expect("child link should insert");
        }

        let mut stmt = conn
            .prepare(
                "
                EXPLAIN QUERY PLAN
                SELECT
                    c.id,
                    c.container_type,
                    c.display_name,
                    c.source_path,
                    c.updated_at,
                    COALESCE((
                        SELECT COUNT(*)
                        FROM container_children cc_count
                        WHERE cc_count.parent_container_id = c.id
                    ), 0) AS child_count
                FROM containers c
                ORDER BY c.updated_at DESC, c.id DESC
                LIMIT 20
                ",
            )
            .expect("plan query should prepare");

        let rows = stmt
            .query_map([], |row| row.get::<_, String>(3))
            .expect("plan query should execute");
        let mut details: Vec<String> = Vec::new();
        for row in rows {
            details.push(row.expect("plan detail row should map"));
        }

        assert!(
            details
                .iter()
                .any(|line| line.contains("idx_container_children_parent")),
            "expected query plan to use idx_container_children_parent, got: {:?}",
            details
        );
    }

    #[test]
    fn search_containers_hidden_child_filter_uses_parent_child_pk_index() {
        let conn = Connection::open_in_memory().expect("in-memory db should open");
        create_search_schema(&conn);

        for idx in 0..30 {
            let container_type = if idx % 5 == 0 { "combined" } else { "image" };
            conn.execute(
                "
                INSERT INTO containers(id, container_type, display_name, source_path, updated_at)
                VALUES (?, ?, ?, ?, '2026-10-31 00:00:00')
                ",
                params![
                    idx + 1,
                    container_type,
                    format!("c-{idx}"),
                    format!("C:/media/{idx}"),
                ],
            )
            .expect("container row should insert");
            if container_type == "combined" {
                conn.execute(
                    "
                    INSERT INTO combined_container_meta(container_id, include_children_in_search)
                    VALUES (?, 0)
                    ",
                    [idx + 1],
                )
                .expect("combined meta row should insert");
            }
        }
        for idx in 2..30 {
            conn.execute(
                "
                INSERT INTO container_children(parent_container_id, child_container_id)
                VALUES (?, ?)
                ",
                params![1, idx],
            )
            .expect("child row should insert");
        }

        let mut stmt = conn
            .prepare(
                "
                EXPLAIN QUERY PLAN
                SELECT c.id
                FROM containers c
                WHERE c.id NOT IN (
                    SELECT cc_hidden.child_container_id
                    FROM container_children cc_hidden
                    INNER JOIN containers parent_c ON parent_c.id = cc_hidden.parent_container_id
                    LEFT JOIN combined_container_meta hidden_meta ON hidden_meta.container_id = parent_c.id
                    WHERE parent_c.container_type = 'combined'
                      AND COALESCE(hidden_meta.include_children_in_search, 1) = 0
                )
                ORDER BY c.updated_at DESC, c.id DESC
                LIMIT 50
                ",
            )
            .expect("plan query should prepare");

        let rows = stmt
            .query_map([], |row| row.get::<_, String>(3))
            .expect("plan query should execute");
        let mut details: Vec<String> = Vec::new();
        for row in rows {
            details.push(row.expect("plan detail row should map"));
        }

        assert!(
            details
                .iter()
                .any(|line| line.contains("sqlite_autoindex_container_children_1")),
            "expected query plan to use container_children parent-child PK index, got: {:?}",
            details
        );
    }

    #[test]
    fn search_files_rating_filter_uses_rating_index() {
        let conn = Connection::open_in_memory().expect("in-memory db should open");
        create_search_schema(&conn);

        for idx in 0..100i64 {
            conn.execute(
                "
                INSERT INTO files(id, hash, size, path, filename, updated_at)
                VALUES (?, ?, 1, ?, ?, '2026-10-31 00:00:00')
                ",
                params![
                    idx + 1,
                    format!("h{idx}"),
                    format!("C:/media/{idx}.jpg"),
                    format!("f{idx}.jpg"),
                ],
            )
            .expect("file row should insert");
            conn.execute(
                "INSERT INTO file_ratings(file_id, rating) VALUES (?, ?)",
                params![idx + 1, (idx % 5) + 1],
            )
            .expect("rating row should insert");
        }

        let mut stmt = conn
            .prepare(
                "
                EXPLAIN QUERY PLAN
                SELECT f.id
                FROM files f
                INNER JOIN file_ratings fr_filter
                    ON fr_filter.file_id = f.id
                   AND fr_filter.rating >= 3
                ORDER BY f.updated_at DESC, f.id DESC
                LIMIT 50
                ",
            )
            .expect("plan query should prepare");

        let rows = stmt
            .query_map([], |row| row.get::<_, String>(3))
            .expect("plan query should execute");
        let mut details: Vec<String> = Vec::new();
        for row in rows {
            details.push(row.expect("plan detail row should map"));
        }

        assert!(
            details
                .iter()
                .any(|line| line.contains("idx_file_ratings_rating")),
            "expected query plan to use idx_file_ratings_rating, got: {:?}",
            details
        );
    }

    #[test]
    fn search_tags_returns_case_insensitive_escaped_prefixes_with_limit() {
        let conn = Connection::open_in_memory().expect("in-memory db should open");
        create_duplicate_query_schema(&conn);

        for idx in 0..55 {
            conn.execute(
                "INSERT INTO tags(name) VALUES (?)",
                [format!("Item-{idx:02}")],
            )
            .expect("tag row should insert");
        }
        conn.execute(
            "INSERT INTO tags(name) VALUES ('favorite%'), ('favoriteX'), ('favorite_extra'), ('favoriteXextra')",
            [],
        )
        .expect("special-character tag rows should insert");

        let bounded = search_tags_for_connection(&conn, "ITEM-")
            .expect("case-insensitive prefix search should succeed");
        assert_eq!(bounded.len(), 50);
        assert_eq!(bounded.first().map(String::as_str), Some("Item-00"));
        assert_eq!(bounded.last().map(String::as_str), Some("Item-49"));

        assert_eq!(
            search_tags_for_connection(&conn, "FAVORITE%")
                .expect("percent prefix search should succeed"),
            vec!["favorite%".to_string()]
        );
        assert_eq!(
            search_tags_for_connection(&conn, "FAVORITE_")
                .expect("underscore prefix search should succeed"),
            vec!["favorite_extra".to_string()]
        );
    }

    #[test]
    fn search_tags_prefix_query_uses_name_index() {
        let conn = Connection::open_in_memory().expect("in-memory db should open");
        create_duplicate_query_schema(&conn);

        let mut stmt = conn
            .prepare(
                r"
                EXPLAIN QUERY PLAN
                SELECT name
                FROM tags
                WHERE name COLLATE NOCASE LIKE ?1 ESCAPE '\'
                ORDER BY name COLLATE NOCASE ASC, name ASC
                LIMIT 50
                ",
            )
            .expect("tag query plan should prepare");
        let rows = stmt
            .query_map(["favorite%"], |row| row.get::<_, String>(3))
            .expect("tag query plan should execute");
        let mut details = Vec::new();
        for row in rows {
            details.push(row.expect("tag query plan detail should map"));
        }

        assert!(
            details
                .iter()
                .any(|line| line.contains("idx_tags_name_nocase")),
            "expected tag query plan to use idx_tags_name_nocase, got: {:?}",
            details
        );
    }

    #[test]
    fn search_files_tag_filter_uses_tag_index() {
        let conn = Connection::open_in_memory().expect("in-memory db should open");
        create_search_schema(&conn);

        conn.execute("INSERT INTO tags(id, name) VALUES (1, 'focus')", [])
            .expect("tag row should insert");
        for idx in 0..100i64 {
            conn.execute(
                "
                INSERT INTO files(id, hash, size, path, filename, updated_at)
                VALUES (?, ?, 1, ?, ?, '2026-10-31 00:00:00')
                ",
                params![
                    idx + 1,
                    format!("h{idx}"),
                    format!("C:/media/{idx}.jpg"),
                    format!("f{idx}.jpg"),
                ],
            )
            .expect("file row should insert");
            if idx % 2 == 0 {
                conn.execute(
                    "INSERT INTO file_tags(file_id, tag_id) VALUES (?, 1)",
                    params![idx + 1],
                )
                .expect("file tag row should insert");
            }
        }

        let mut stmt = conn
            .prepare(
                "
                EXPLAIN QUERY PLAN
                SELECT f.id
                FROM files f
                INNER JOIN file_tags ft_filter
                    ON ft_filter.file_id = f.id
                   AND ft_filter.tag_id = 1
                ORDER BY f.updated_at DESC, f.id DESC
                LIMIT 50
                ",
            )
            .expect("plan query should prepare");

        let rows = stmt
            .query_map([], |row| row.get::<_, String>(3))
            .expect("plan query should execute");
        let mut details: Vec<String> = Vec::new();
        for row in rows {
            details.push(row.expect("plan detail row should map"));
        }

        assert!(
            details.iter().any(|line| line.contains("idx_file_tags_tag_id")),
            "expected query plan to use idx_file_tags_tag_id, got: {:?}",
            details
        );
    }

    #[test]
    fn search_files_tag_only_ordered_probe_preserves_complete_results() {
        let conn = Connection::open_in_memory().expect("in-memory db should open");
        create_search_schema(&conn);
        conn.execute(
            "INSERT INTO tags(id, name) VALUES (1, 'dense'), (2, 'sparse')",
            [],
        )
        .expect("tag rows should insert");

        for id in 1..=5i64 {
            conn.execute(
                "
                INSERT INTO files(id, hash, size, path, filename, updated_at)
                VALUES (?, ?, 1, ?, ?, ?)
                ",
                params![
                    id,
                    format!("h{id}"),
                    format!("C:/media/{id}.jpg"),
                    format!("{id}.jpg"),
                    format!("2026-11-{:02} 00:00:00", id),
                ],
            )
            .expect("file row should insert");
        }
        for id in [3i64, 4, 5] {
            conn.execute(
                "INSERT INTO file_tags(file_id, tag_id) VALUES (?, 1)",
                [id],
            )
            .expect("dense file tag should insert");
        }
        conn.execute(
            "INSERT INTO file_tags(file_id, tag_id) VALUES (2, 2)",
            [],
        )
        .expect("sparse file tag should insert");

        let dense = search_files_for_connection(
            &conn,
            None,
            None,
            Some("dense".into()),
            None,
            None,
            None,
            Some(3),
        )
        .expect("dense tag search should succeed");
        assert_eq!(
            dense.iter().map(|file| file.id).collect::<Vec<_>>(),
            vec![5, 4, 3]
        );

        let sparse = search_files_for_connection(
            &conn,
            None,
            None,
            Some("sparse".into()),
            None,
            None,
            None,
            Some(3),
        )
        .expect("sparse tag search should succeed");
        assert_eq!(
            sparse.iter().map(|file| file.id).collect::<Vec<_>>(),
            vec![2]
        );
    }

    #[test]
    fn search_files_tag_only_ordered_probe_uses_recent_index() {
        let conn = Connection::open_in_memory().expect("in-memory db should open");
        create_search_schema(&conn);
        let mut stmt = conn
            .prepare(
                "
                EXPLAIN QUERY PLAN
                SELECT f.id
                FROM (
                    SELECT id, updated_at
                    FROM files INDEXED BY idx_files_updated_at
                    ORDER BY updated_at DESC, id DESC
                    LIMIT 8000
                ) f
                WHERE EXISTS (
                    SELECT 1
                    FROM file_tags ft
                    WHERE ft.file_id = f.id AND ft.tag_id = 1
                )
                ORDER BY f.updated_at DESC, f.id DESC
                LIMIT 500
                ",
            )
            .expect("plan query should prepare");

        let rows = stmt
            .query_map([], |row| row.get::<_, String>(3))
            .expect("plan query should execute");
        let mut details = Vec::new();
        for row in rows {
            details.push(row.expect("plan detail row should map"));
        }

        assert!(
            details.iter().any(|line| line.contains("idx_files_updated_at")),
            "expected tag-only probe to use the recent-files index, got: {:?}",
            details
        );
    }

    #[test]
    fn quarantined_duplicates_query_plan_uses_active_history_index() {
        let conn = Connection::open_in_memory().expect("in-memory db should open");
        create_quarantine_query_schema(&conn);

        for idx in 0..200i64 {
            conn.execute(
                "
                INSERT INTO files(id, hash, size, path, filename, updated_at)
                VALUES (?, ?, 1, ?, ?, '2026-10-31 00:00:00')
                ",
                params![
                    idx + 1,
                    format!("h{idx}"),
                    format!("C:/media/{idx}.jpg"),
                    format!("f{idx}.jpg"),
                ],
            )
            .expect("file row should insert");

            let restored_at = if idx % 4 == 0 {
                Some("2026-11-01 00:00:00")
            } else {
                None
            };
            conn.execute(
                "
                INSERT INTO duplicate_quarantine_history(
                    id,
                    file_id,
                    original_path,
                    quarantine_path,
                    quarantined_at,
                    restored_at,
                    purged_at
                )
                VALUES (?, ?, ?, ?, '2026-10-31 00:00:00', ?, NULL)
                ",
                params![
                    idx + 1,
                    idx + 1,
                    format!("C:/media/{idx}.jpg"),
                    format!("C:/media/.thumbscontainer_quarantine/{idx}.jpg"),
                    restored_at
                ],
            )
            .expect("quarantine row should insert");
        }

        let mut stmt = conn
            .prepare(
                "
                EXPLAIN QUERY PLAN
                SELECT
                    q.file_id,
                    f.filename,
                    f.hash,
                    f.size,
                    q.original_path,
                    q.quarantine_path,
                    q.quarantined_at
                FROM duplicate_quarantine_history q
                INNER JOIN files f ON f.id = q.file_id
                WHERE q.restored_at IS NULL AND q.purged_at IS NULL
                ORDER BY q.id DESC
                LIMIT 100
                ",
            )
            .expect("plan query should prepare");

        let rows = stmt
            .query_map([], |row| row.get::<_, String>(3))
            .expect("plan query should execute");
        let mut details: Vec<String> = Vec::new();
        for row in rows {
            details.push(row.expect("plan detail row should map"));
        }

        assert!(
            details
                .iter()
                .any(|line| line.contains("idx_duplicate_quarantine_history_active_id")),
            "expected query plan to use idx_duplicate_quarantine_history_active_id, got: {:?}",
            details
        );
    }

    #[test]
    #[ignore]
    fn quarantined_duplicates_query_slice_benchmark_smoke() {
        let conn = Connection::open_in_memory().expect("in-memory db should open");
        create_quarantine_query_schema(&conn);

        for idx in 0..15_000i64 {
            conn.execute(
                "
                INSERT INTO files(id, hash, size, path, filename, updated_at)
                VALUES (?, ?, 1, ?, ?, datetime('now'))
                ",
                params![
                    idx + 1,
                    format!("h{idx}"),
                    format!("C:/media/library/item{idx}.jpg"),
                    format!("item{idx}.jpg"),
                ],
            )
            .expect("file row should insert");

            conn.execute(
                "
                INSERT INTO duplicate_quarantine_history(
                    id,
                    file_id,
                    original_path,
                    quarantine_path,
                    quarantined_at,
                    restored_at,
                    purged_at
                )
                VALUES (?, ?, ?, ?, datetime('now'), NULL, NULL)
                ",
                params![
                    idx + 1,
                    idx + 1,
                    format!("C:/media/library/item{idx}.jpg"),
                    format!("C:/media/library/.thumbscontainer_quarantine/{idx}_item.jpg"),
                ],
            )
            .expect("quarantine row should insert");
        }

        let started = Instant::now();
        let rows = list_quarantined_duplicates_for_connection(&conn, Some(600))
            .expect("list_quarantined_duplicates_for_connection should succeed");
        let elapsed = started.elapsed().as_millis();

        assert_eq!(rows.len(), 600);
        println!(
            "quarantined_duplicates_query_slice_benchmark_smoke: search_ms={elapsed} rows={}",
            rows.len()
        );
    }

    #[test]
    #[ignore]
    fn quarantined_duplicates_query_slice_benchmark_real_db_if_available() {
        let candidates = [
            "../scripts/t024-real-bench/t014-20261031-hintmap-r2/db/post/thumbscontainer.db",
            "../scripts/t024-real-bench/t014-20261031-r2/db/post/thumbscontainer.db",
        ];
        let db_path = candidates.iter().find(|p| Path::new(p).exists());
        let Some(db_path) = db_path else {
            println!(
                "quarantined_duplicates_query_slice_benchmark_real_db_if_available: skipped (no benchmark db found)"
            );
            return;
        };

        let conn = Connection::open(db_path).expect("benchmark db should open");

        let started = Instant::now();
        let rows = list_quarantined_duplicates_for_connection(&conn, Some(600))
            .expect("list_quarantined_duplicates_for_connection should succeed");
        let elapsed = started.elapsed().as_millis();

        println!(
            "quarantined_duplicates_query_slice_benchmark_real_db_if_available: db={} search_ms={} rows={}",
            db_path,
            elapsed,
            rows.len()
        );
    }

    #[test]
    #[ignore]
    fn recent_files_query_slice_benchmark_smoke() {
        let conn = Connection::open_in_memory().expect("in-memory db should open");
        create_search_schema(&conn);

        for idx in 0..12_000i64 {
            conn.execute(
                "
                INSERT INTO files(id, hash, size, path, filename, source_created_unix_ms, updated_at)
                VALUES (?, ?, ?, ?, ?, ?, datetime('now'))
                ",
                params![
                    idx + 1,
                    format!("h{idx}"),
                    (idx % 4096) + 1,
                    format!("C:/media/library/set{}/item{idx}.jpg", idx % 40),
                    format!("item{idx}.jpg"),
                    1_700_000_000_000i64 + idx,
                ],
            )
            .expect("file row should insert");

            if idx % 2 == 0 {
                conn.execute(
                    "INSERT INTO thumbnails(file_id, thumbnail_path) VALUES (?, ?)",
                    params![idx + 1, format!("thumb-{idx}.jpg")],
                )
                .expect("thumbnail row should insert");
            }
        }

        let started = Instant::now();
        let rows = list_recent_files_for_connection(&conn, Some(300))
            .expect("list_recent_files_for_connection should succeed");
        let elapsed = started.elapsed().as_millis();

        assert!(!rows.is_empty());
        println!(
            "recent_files_query_slice_benchmark_smoke: search_ms={elapsed} rows={}",
            rows.len()
        );
    }

    #[test]
    #[ignore]
    fn recent_containers_query_slice_benchmark_smoke() {
        let conn = Connection::open_in_memory().expect("in-memory db should open");
        create_search_schema(&conn);

        for idx in 0..10_000i64 {
            let container_type = if idx % 31 == 0 {
                "archive_virtual"
            } else if idx % 11 == 0 {
                "archive"
            } else if idx % 17 == 0 {
                "combined"
            } else {
                "image"
            };
            conn.execute(
                "
                INSERT INTO containers(id, container_type, display_name, source_path, updated_at)
                VALUES (?, ?, ?, ?, datetime('now'))
                ",
                params![
                    idx + 1,
                    container_type,
                    format!("container-{idx}"),
                    format!("C:/media/{idx}.dat"),
                ],
            )
            .expect("container row should insert");

            if container_type == "combined" {
                conn.execute(
                    "
                    INSERT INTO combined_container_meta(container_id, include_children_in_search)
                    VALUES (?, ?)
                    ",
                    params![idx + 1, if idx % 34 == 0 { 0 } else { 1 }],
                )
                .expect("combined meta row should insert");
            } else if container_type == "archive" {
                let slot_cap = if idx % 2 == 0 { 16 } else { 8 };
                for slot in 0..slot_cap {
                    conn.execute(
                        "
                        INSERT INTO container_thumbnails(container_id, slot_index, thumbnail_path)
                        VALUES (?, ?, ?)
                        ",
                        params![idx + 1, slot, format!("thumb-{idx}-{slot}.jpg")],
                    )
                    .expect("container thumbnail row should insert");
                }
            }
        }

        for idx in 3..2_000i64 {
            if idx % 3 == 0 {
                conn.execute(
                    "
                    INSERT INTO container_children(parent_container_id, child_container_id)
                    VALUES (?, ?)
                    ",
                    params![2, idx + 1],
                )
                .expect("container child row should insert");
            }
        }

        let started = Instant::now();
        let rows = list_recent_containers_for_connection(&conn, Some(300))
            .expect("list_recent_containers_for_connection should succeed");
        let elapsed = started.elapsed().as_millis();

        assert!(!rows.is_empty());
        println!(
            "recent_containers_query_slice_benchmark_smoke: search_ms={elapsed} rows={}",
            rows.len()
        );
    }

    #[test]
    #[ignore]
    fn container_children_query_slice_benchmark_smoke() {
        let conn = Connection::open_in_memory().expect("in-memory db should open");
        create_search_schema(&conn);

        for idx in 0..10_000i64 {
            let container_type = if idx % 17 == 0 { "combined" } else { "image" };
            conn.execute(
                "
                INSERT INTO containers(id, container_type, display_name, source_path, updated_at)
                VALUES (?, ?, ?, ?, datetime('now'))
                ",
                params![
                    idx + 1,
                    container_type,
                    format!("container-{idx}"),
                    format!("C:/media/{idx}.dat"),
                ],
            )
            .expect("container row should insert");

            if container_type == "combined" {
                conn.execute(
                    "
                    INSERT INTO combined_container_meta(container_id, include_children_in_search)
                    VALUES (?, ?)
                    ",
                    params![idx + 1, if idx % 34 == 0 { 0 } else { 1 }],
                )
                .expect("combined meta row should insert");
            }
        }

        for idx in 1..7_500i64 {
            conn.execute(
                "
                INSERT INTO container_children(parent_container_id, child_container_id)
                VALUES (?, ?)
                ",
                params![1, idx + 1],
            )
            .expect("container child row should insert");
        }

        let started = Instant::now();
        let rows = list_container_children_for_connection(&conn, 1)
            .expect("list_container_children_for_connection should succeed");
        let elapsed = started.elapsed().as_millis();

        assert!(!rows.is_empty());
        println!(
            "container_children_query_slice_benchmark_smoke: search_ms={elapsed} rows={}",
            rows.len()
        );
    }

    #[test]
    #[ignore]
    fn container_query_slice_benchmark_smoke() {
        let conn = Connection::open_in_memory().expect("in-memory db should open");
        create_search_schema(&conn);

        for idx in 0..10_000i64 {
            let container_type = if idx % 31 == 0 {
                "archive_virtual"
            } else if idx % 17 == 0 {
                "combined"
            } else {
                "image"
            };
            conn.execute(
                "
                INSERT INTO containers(id, container_type, display_name, source_path, updated_at)
                VALUES (?, ?, ?, ?, datetime('now'))
                ",
                params![
                    idx + 1,
                    container_type,
                    format!("container-{idx}"),
                    format!("C:/media/{idx}.dat"),
                ],
            )
            .expect("container row should insert");

            if container_type == "combined" {
                conn.execute(
                    "
                    INSERT INTO combined_container_meta(container_id, include_children_in_search)
                    VALUES (?, ?)
                    ",
                    params![idx + 1, if idx % 34 == 0 { 0 } else { 1 }],
                )
                .expect("combined meta row should insert");
            }
        }

        for idx in 2..10_000i64 {
            if idx % 5 == 0 {
                conn.execute(
                    "
                    INSERT INTO container_children(parent_container_id, child_container_id)
                    VALUES (?, ?)
                    ",
                    params![17, idx + 1],
                )
                .expect("container child row should insert");
            }
        }

        let combine_started = Instant::now();
        let combine_rows = list_containers_for_combining_for_connection(
            &conn,
            Some("container".to_string()),
            Some(false),
            Some(300),
        )
        .expect("list_containers_for_combining should succeed");
        let combine_elapsed = combine_started.elapsed().as_millis();

        let search_started = Instant::now();
        let search_rows = search_containers_for_connection(
            &conn,
            Some("C:/media".to_string()),
            Some("container".to_string()),
            Some(false),
            Some(true),
            None,
            None,
            Some(300),
        )
        .expect("search_containers should succeed");
        let search_elapsed = search_started.elapsed().as_millis();

        assert!(!combine_rows.is_empty());
        assert!(!search_rows.is_empty());
        println!(
            "container_query_slice_benchmark_smoke: combine_ms={combine_elapsed} search_ms={search_elapsed} combine_rows={} search_rows={}",
            combine_rows.len(),
            search_rows.len()
        );
    }

    #[test]
    #[ignore]
    fn container_query_slice_benchmark_real_db_if_available() {
        let candidates = [
            "../scripts/t024-real-bench/t014-20261031-hintmap-r2/db/post/thumbscontainer.db",
            "../scripts/t024-real-bench/t014-20261031-r2/db/post/thumbscontainer.db",
        ];
        let db_path = candidates.iter().find(|p| Path::new(p).exists());
        let Some(db_path) = db_path else {
            println!("container_query_slice_benchmark_real_db_if_available: skipped (no benchmark db found)");
            return;
        };

        let conn = Connection::open(db_path).expect("benchmark db should open");

        let combine_started = Instant::now();
        let combine_rows = list_containers_for_combining_for_connection(
            &conn,
            None,
            Some(false),
            Some(300),
        )
        .expect("list_containers_for_combining should succeed");
        let combine_elapsed = combine_started.elapsed().as_millis();

        let search_started = Instant::now();
        let search_rows = search_containers_for_connection(
            &conn,
            Some("archive".to_string()),
            Some("zip".to_string()),
            Some(false),
            Some(true),
            None,
            None,
            Some(300),
        )
        .expect("search_containers should succeed");
        let search_elapsed = search_started.elapsed().as_millis();

        println!(
            "container_query_slice_benchmark_real_db_if_available: db={} combine_ms={} search_ms={} combine_rows={} search_rows={}",
            db_path,
            combine_elapsed,
            search_elapsed,
            combine_rows.len(),
            search_rows.len()
        );
    }

    #[test]
    #[ignore]
    fn file_query_slice_benchmark_smoke() {
        let conn = Connection::open_in_memory().expect("in-memory db should open");
        create_search_schema(&conn);

        for idx in 0..12_000i64 {
            conn.execute(
                "
                INSERT INTO files(id, hash, size, path, filename, source_created_unix_ms, updated_at)
                VALUES (?, ?, ?, ?, ?, ?, datetime('now'))
                ",
                params![
                    idx + 1,
                    format!("h{idx}"),
                    (idx % 4096) + 1,
                    format!("C:/media/library/set{}/item{idx}.jpg", idx % 40),
                    format!("item{idx}.jpg"),
                    1_700_000_000_000i64 + idx,
                ],
            )
            .expect("file row should insert");

            if idx % 2 == 0 {
                conn.execute(
                    "INSERT INTO thumbnails(file_id, thumbnail_path) VALUES (?, ?)",
                    params![idx + 1, format!("thumb-{idx}.jpg")],
                )
                .expect("thumbnail row should insert");
            }
            if idx % 3 == 0 {
                conn.execute(
                    "INSERT INTO file_ratings(file_id, rating) VALUES (?, ?)",
                    params![idx + 1, (idx % 5) + 1],
                )
                .expect("rating row should insert");
            }
        }

        let started = Instant::now();
        let rows = search_files_for_connection(
            &conn,
            Some("library/set1".to_string()),
            Some("item".to_string()),
            None,
            Some(3),
            None,
            None,
            Some(300),
        )
        .expect("search_files should succeed");
        let elapsed = started.elapsed().as_millis();

        assert!(!rows.is_empty());
        println!(
            "file_query_slice_benchmark_smoke: search_ms={elapsed} rows={}",
            rows.len()
        );
    }

    #[test]
    #[ignore]
    fn file_query_slice_tag_filter_benchmark_smoke() {
        let conn = Connection::open_in_memory().expect("in-memory db should open");
        create_search_schema(&conn);
        conn.execute("INSERT INTO tags(id, name) VALUES (1, 'focus')", [])
            .expect("tag row should insert");

        for idx in 0..12_000i64 {
            conn.execute(
                "
                INSERT INTO files(id, hash, size, path, filename, source_created_unix_ms, updated_at)
                VALUES (?, ?, ?, ?, ?, ?, datetime('now'))
                ",
                params![
                    idx + 1,
                    format!("h{idx}"),
                    (idx % 4096) + 1,
                    format!("C:/media/library/set{}/item{idx}.jpg", idx % 40),
                    format!("item{idx}.jpg"),
                    1_700_000_000_000i64 + idx,
                ],
            )
            .expect("file row should insert");

            if idx % 2 == 0 {
                conn.execute(
                    "INSERT INTO file_tags(file_id, tag_id) VALUES (?, 1)",
                    params![idx + 1],
                )
                .expect("file tag row should insert");
            }
        }

        let started = Instant::now();
        let rows = search_files_for_connection(
            &conn,
            Some("library/set1".to_string()),
            Some("item".to_string()),
            Some("focus".to_string()),
            None,
            None,
            None,
            Some(300),
        )
        .expect("search_files should succeed");
        let elapsed = started.elapsed().as_millis();

        assert!(!rows.is_empty());
        println!(
            "file_query_slice_tag_filter_benchmark_smoke: search_ms={elapsed} rows={}",
            rows.len()
        );
    }

    #[test]
    #[ignore]
    fn file_query_tag_only_strategy_benchmark_smoke() {
        let conn = Connection::open_in_memory().expect("in-memory db should open");
        create_search_schema(&conn);
        conn.execute("INSERT INTO tags(id, name) VALUES (1, 'focus')", [])
            .expect("tag row should insert");
        conn.execute("INSERT INTO tags(id, name) VALUES (2, 'rare')", [])
            .expect("rare tag row should insert");

        for idx in 0..50_000i64 {
            conn.execute(
                "
                INSERT INTO files(id, hash, size, path, filename, updated_at)
                VALUES (?, ?, 1, ?, ?, datetime('now'))
                ",
                params![
                    idx + 1,
                    format!("h{idx}"),
                    format!("C:/media/{idx}.jpg"),
                    format!("{idx}.jpg"),
                ],
            )
            .expect("file row should insert");

            if idx % 10 != 0 {
                conn.execute(
                    "INSERT INTO file_tags(file_id, tag_id) VALUES (?, 1)",
                    [idx + 1],
                )
                .expect("file tag row should insert");
            }
            if idx % 100 == 0 {
                conn.execute(
                    "INSERT INTO file_tags(file_id, tag_id) VALUES (?, 2)",
                    [idx + 1],
                )
                .expect("rare file tag row should insert");
            }
        }

        for (tag_name, tag_id, density) in [("focus", 1, "90%"), ("rare", 2, "1%")] {
            let started = Instant::now();
            let adaptive_rows = search_files_for_connection(
                &conn,
                None,
                None,
                Some(tag_name.into()),
                None,
                None,
                None,
                Some(300),
            )
            .expect("tag search should succeed")
            .into_iter()
            .map(|file| file.id)
            .collect::<Vec<_>>();
            let adaptive_elapsed = started.elapsed().as_micros();

            let started = Instant::now();
            let mut stmt = conn
                .prepare(
                    "
                SELECT
                    f.id,
                    f.path,
                    f.filename,
                    f.hash,
                    f.size,
                    f.created_at,
                    f.source_created_unix_ms
                FROM files f
                INNER JOIN file_tags ft_filter
                    ON ft_filter.file_id = f.id AND ft_filter.tag_id = ?
                    ORDER BY f.updated_at DESC, f.id DESC
                    LIMIT 300
                    ",
                )
            .expect("tag-index join query should prepare");
            let rows = stmt
            .query_map([tag_id], |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, String>(3)?,
                    row.get::<_, i64>(4)?,
                    row.get::<_, String>(5)?,
                    row.get::<_, Option<i64>>(6)?,
                ))
            })
            .expect("tag-index join query should execute");
            let joined_base_rows = rows
            .collect::<Result<Vec<_>, _>>()
            .expect("tag-index join rows should map");
            if !joined_base_rows.is_empty() {
            let placeholders = vec!["?"; joined_base_rows.len()].join(",");
            let thumb_sql = format!(
                "SELECT file_id, thumbnail_path FROM thumbnails WHERE file_id IN ({placeholders})"
            );
            let thumb_params = joined_base_rows
                .iter()
                .map(|(id, ..)| *id)
                .collect::<Vec<_>>();
            let mut thumb_stmt = conn
                .prepare(&thumb_sql)
                .expect("baseline thumbnail lookup should prepare");
            let _thumbnails = thumb_stmt
                .query_map(params_from_iter(thumb_params.iter()), |row| {
                    Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?))
                })
                .expect("baseline thumbnail lookup should execute")
                .collect::<Result<Vec<_>, _>>()
                .expect("baseline thumbnail rows should map");
            }
            let joined_rows = joined_base_rows
            .iter()
            .map(|(id, ..)| *id)
            .collect::<Vec<_>>();
            let join_elapsed = started.elapsed().as_micros();

            assert_eq!(adaptive_rows, joined_rows);
            println!(
            "file_query_tag_only_strategy_benchmark_smoke: tag={tag_name} density={density} rows={} adaptive_us={adaptive_elapsed} join_us={join_elapsed}",
            adaptive_rows.len()
            );
        }
    }

    #[test]
    #[ignore]
    fn file_query_slice_benchmark_real_db_if_available() {
        let candidates = [
            "../scripts/t024-real-bench/t014-20261031-hintmap-r2/db/post/thumbscontainer.db",
            "../scripts/t024-real-bench/t014-20261031-r2/db/post/thumbscontainer.db",
        ];
        let db_path = candidates.iter().find(|p| Path::new(p).exists());
        let Some(db_path) = db_path else {
            println!("file_query_slice_benchmark_real_db_if_available: skipped (no benchmark db found)");
            return;
        };

        let conn = Connection::open(db_path).expect("benchmark db should open");
        let started = Instant::now();
        let rows = search_files_for_connection(
            &conn,
            Some("archive".to_string()),
            Some("zip".to_string()),
            None,
            Some(3),
            None,
            None,
            Some(300),
        )
        .expect("search_files should succeed");
        let elapsed = started.elapsed().as_millis();

        println!(
            "file_query_slice_benchmark_real_db_if_available: db={} search_ms={} rows={}",
            db_path,
            elapsed,
            rows.len()
        );
    }

    #[test]
    #[ignore]
    fn file_query_slice_benchmark_real_db_nonzero_if_available() {
        let candidates = [
            "../scripts/t024-real-bench/t014-20261031-hintmap-r2/db/post/thumbscontainer.db",
            "../scripts/t024-real-bench/t014-20261031-r2/db/post/thumbscontainer.db",
        ];
        let db_path = candidates.iter().find(|p| Path::new(p).exists());
        let Some(db_path) = db_path else {
            println!(
                "file_query_slice_benchmark_real_db_nonzero_if_available: skipped (no benchmark db found)"
            );
            return;
        };

        let conn = Connection::open(db_path).expect("benchmark db should open");
        let sample = conn.query_row(
            "SELECT path, filename FROM files ORDER BY updated_at DESC, id DESC LIMIT 1",
            [],
            |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)),
        );
        let (sample_path, sample_filename) = match sample {
            Ok(sample) => sample,
            Err(rusqlite::Error::QueryReturnedNoRows) => {
                println!(
                    "file_query_slice_benchmark_real_db_nonzero_if_available: skipped (files table is empty)"
                );
                return;
            }
            Err(err) => panic!("failed to load sample file row from benchmark db: {err}"),
        };

        let started = Instant::now();
        let narrow_rows = search_files_for_connection(
            &conn,
            Some(sample_path.clone()),
            Some(sample_filename.clone()),
            None,
            None,
            None,
            None,
            Some(300),
        )
        .expect("narrow search_files should succeed");
        let narrow_elapsed = started.elapsed().as_millis();

        let rating_floor: Option<i64> = conn
            .query_row("SELECT MIN(rating) FROM file_ratings", [], |row| row.get(0))
            .ok()
            .flatten();
        let rating_result = rating_floor.map(|min_rating| {
            let rating_started = Instant::now();
            let rows = search_files_for_connection(
                &conn,
                None,
                None,
                None,
                Some(min_rating),
                None,
                None,
                Some(300),
            )
            .expect("rating search_files should succeed");
            (min_rating, rating_started.elapsed().as_millis(), rows.len())
        });

        let tag_name: Option<String> = conn
            .query_row(
                "
                SELECT t.name
                FROM tags t
                INNER JOIN file_tags ft ON ft.tag_id = t.id
                ORDER BY ft.file_id DESC
                LIMIT 1
                ",
                [],
                |row| row.get(0),
            )
            .ok();
        let tag_result = tag_name.as_ref().map(|tag| {
            let tag_started = Instant::now();
            let rows = search_files_for_connection(
                &conn,
                None,
                None,
                Some(tag.clone()),
                None,
                None,
                None,
                Some(300),
            )
            .expect("tag search_files should succeed");
            (tag.clone(), tag_started.elapsed().as_millis(), rows.len())
        });

        println!(
            "file_query_slice_benchmark_real_db_nonzero_if_available: db={} narrow_ms={} narrow_rows={} sample_filename={}",
            db_path,
            narrow_elapsed,
            narrow_rows.len(),
            sample_filename
        );
        match rating_result {
            Some((min_rating, elapsed_ms, rows)) => println!(
                "file_query_slice_benchmark_real_db_nonzero_if_available: rating_min={} rating_ms={} rating_rows={}",
                min_rating, elapsed_ms, rows
            ),
            None => println!(
                "file_query_slice_benchmark_real_db_nonzero_if_available: rating search skipped (no ratings)"
            ),
        }
        match tag_result {
            Some((tag, elapsed_ms, rows)) => println!(
                "file_query_slice_benchmark_real_db_nonzero_if_available: tag={} tag_ms={} tag_rows={}",
                tag, elapsed_ms, rows
            ),
            None => println!(
                "file_query_slice_benchmark_real_db_nonzero_if_available: tag search skipped (no tagged files)"
            ),
        }
    }

    #[test]
    fn image_folder_container_uses_earliest_child_creation_datetime() {
        let conn = Connection::open_in_memory().expect("in-memory db should open");
        create_file_and_container_schema(&conn);
        conn.execute_batch(
            "
            CREATE TABLE container_children (
              parent_container_id INTEGER NOT NULL,
              child_container_id INTEGER NOT NULL,
              created_at TEXT NOT NULL DEFAULT (datetime('now')),
              PRIMARY KEY (parent_container_id, child_container_id)
            );
            ",
        )
        .expect("container_children table should be creatable");

        let base = std::env::temp_dir().join(format!(
            "thumbscontainer_group_created_at_{}",
            std::process::id()
        ));
        if base.exists() {
            let _ = fs::remove_dir_all(&base);
        }
        fs::create_dir_all(&base).expect("failed to create test temp dir");

        let first = base.join("a.jpg");
        let second = base.join("b.jpg");
        create_file(&first);
        create_file(&second);

        conn.execute(
            "INSERT INTO files(id, hash, size, path, filename, source_created_unix_ms) VALUES (1, 'h1', 1, ?, 'a.jpg', 5_000)",
            [first.to_string_lossy().as_ref()],
        )
        .expect("first file row should insert");
        conn.execute(
            "INSERT INTO files(id, hash, size, path, filename, source_created_unix_ms) VALUES (2, 'h2', 1, ?, 'b.jpg', 3_000)",
            [second.to_string_lossy().as_ref()],
        )
        .expect("second file row should insert");

        upsert_file_container(&conn, 1, "a.jpg", first.to_string_lossy().as_ref())
            .expect("first container upsert should succeed");
        upsert_file_container(&conn, 2, "b.jpg", second.to_string_lossy().as_ref())
            .expect("second container upsert should succeed");

        let rebuilt = rebuild_image_group_containers(&conn, base.to_string_lossy().as_ref())
            .expect("group rebuild should succeed");
        assert_eq!(rebuilt.created, 1);

        let group_source_created: Option<i64> = conn
            .query_row(
                "SELECT source_created_unix_ms FROM containers WHERE container_type = 'image_folder' LIMIT 1",
                [],
                |row| row.get(0),
            )
            .expect("image folder container should be queryable");
        assert_eq!(group_source_created, Some(3_000));

        fs::remove_dir_all(&base).expect("failed to clean up test temp dir");
    }

    #[test]
    fn unique_destination_path_keeps_original_extension_when_suffixing() {
        let dir = std::env::temp_dir().join(format!(
            "thumbscontainer_unique_destination_{}",
            std::process::id()
        ));
        if dir.exists() {
            let _ = fs::remove_dir_all(&dir);
        }
        fs::create_dir_all(&dir).expect("failed to create temp duplicate target dir");

        let existing = dir.join("movie.mp4");
        let existing_next = dir.join("movie_1.mp4");
        create_file(&existing);
        create_file(&existing_next);

        let first = unique_destination_path(&dir, "movie.mp4");
        let second = unique_destination_path(&dir, "movie_1.mp4");

        assert_eq!(first.file_name().unwrap().to_string_lossy(), "movie_2.mp4");
        assert_eq!(second.file_name().unwrap().to_string_lossy(), "movie_1_1.mp4");

        fs::remove_dir_all(&dir).expect("failed to clean up test temp dir");
    }

    #[test]
    fn repair_stale_file_and_quarantine_records_removes_missing_paths() {
        let mut conn = Connection::open_in_memory().expect("in-memory db should open");
        conn.execute_batch(
            "
            CREATE TABLE files (
              id INTEGER PRIMARY KEY,
              hash TEXT NOT NULL,
              size INTEGER NOT NULL,
              path TEXT NOT NULL UNIQUE,
              filename TEXT NOT NULL,
              created_at TEXT NOT NULL DEFAULT (datetime('now')),
              updated_at TEXT NOT NULL DEFAULT (datetime('now'))
            );
            CREATE TABLE thumbnails (
              file_id INTEGER PRIMARY KEY,
              thumbnail_path TEXT NOT NULL,
              created_at TEXT NOT NULL DEFAULT (datetime('now')),
              updated_at TEXT NOT NULL DEFAULT (datetime('now')),
              FOREIGN KEY (file_id) REFERENCES files(id) ON DELETE CASCADE
            );
            CREATE TABLE containers (
              id INTEGER PRIMARY KEY,
              container_type TEXT NOT NULL,
              display_name TEXT NOT NULL,
              source_path TEXT NOT NULL,
              created_at TEXT NOT NULL DEFAULT (datetime('now')),
              updated_at TEXT NOT NULL DEFAULT (datetime('now'))
            );
            CREATE TABLE file_containers (
              file_id INTEGER PRIMARY KEY,
              container_id INTEGER NOT NULL,
              FOREIGN KEY (file_id) REFERENCES files(id) ON DELETE CASCADE,
              FOREIGN KEY (container_id) REFERENCES containers(id) ON DELETE CASCADE
            );
            CREATE TABLE container_children (
              parent_container_id INTEGER NOT NULL,
              child_container_id INTEGER NOT NULL,
              created_at TEXT NOT NULL DEFAULT (datetime('now')),
              PRIMARY KEY (parent_container_id, child_container_id)
            );
            CREATE TABLE file_ratings (
              file_id INTEGER PRIMARY KEY,
              rating INTEGER NOT NULL,
              updated_at TEXT NOT NULL DEFAULT (datetime('now'))
            );
            CREATE TABLE tags (
              id INTEGER PRIMARY KEY,
              name TEXT NOT NULL UNIQUE,
              created_at TEXT NOT NULL DEFAULT (datetime('now'))
            );
            CREATE TABLE file_tags (
              file_id INTEGER NOT NULL,
              tag_id INTEGER NOT NULL,
              created_at TEXT NOT NULL DEFAULT (datetime('now')),
              PRIMARY KEY (file_id, tag_id)
            );
            CREATE TABLE duplicate_quarantine_history (
              id INTEGER PRIMARY KEY,
              file_id INTEGER NOT NULL,
              original_path TEXT NOT NULL,
              quarantine_path TEXT NOT NULL,
              quarantined_at TEXT NOT NULL DEFAULT (datetime('now')),
              restored_at TEXT,
              purged_at TEXT
            );
            ",
        )
        .expect("stale cleanup schema should be creatable");

        let missing_file = std::env::temp_dir().join(format!(
            "thumbscontainer_stale_missing_{}_media.jpg",
            std::process::id()
        ));
        let stale_quarantine = std::env::temp_dir().join(format!(
            "thumbscontainer_stale_quarantine_{}_missing",
            std::process::id()
        ));
        let stale_container = std::env::temp_dir().join(format!(
            "thumbscontainer_stale_container_{}_missing",
            std::process::id()
        ));

        conn.execute(
            "INSERT INTO files(id, hash, size, path, filename) VALUES (1, 'h_missing', 10, ?, 'missing.jpg')",
            [missing_file.to_string_lossy().as_ref()],
        )
        .expect("missing file record should insert");
        conn.execute(
            "INSERT INTO thumbnails(file_id, thumbnail_path) VALUES (1, ?)",
            [stale_quarantine.to_string_lossy().as_ref()],
        )
        .expect("thumbnail row should insert");
        conn.execute(
            "INSERT INTO containers(id, container_type, display_name, source_path) VALUES (10, 'image', 'missing.jpg', ?)",
            [missing_file.to_string_lossy().as_ref()],
        )
        .expect("stale container should insert");
        conn.execute(
            "INSERT INTO file_containers(file_id, container_id) VALUES (1, 10)",
            [],
        )
        .expect("container link should insert");
        conn.execute(
            "INSERT INTO duplicate_quarantine_history(file_id, original_path, quarantine_path, quarantined_at) VALUES (1, ?, ?, '2026-09-01 00:00:00')",
            [missing_file.to_string_lossy().as_ref(), stale_quarantine.to_string_lossy().as_ref()],
        )
        .expect("stale quarantine history should insert");
        conn.execute(
            "INSERT INTO duplicate_quarantine_history(file_id, original_path, quarantine_path, quarantined_at) VALUES (99, 'C:/external/original.jpg', ?, '2026-09-01 00:00:01')",
            [stale_container.to_string_lossy().as_ref()],
        )
        .expect("orphan quarantine history should insert");

        let summary = repair_stale_file_references_for_connection(&mut conn)
            .expect("repair should succeed");

        assert_eq!(summary.stale_files_removed, 1);
        assert_eq!(summary.stale_quarantine_entries_removed, 2);
        assert_eq!(summary.orphaned_container_records_removed, 1);
        assert_eq!(conn.query_row("SELECT COUNT(1) FROM files", [], |row| row.get::<_, i64>(0)).unwrap(), 0);
        assert_eq!(conn.query_row("SELECT COUNT(1) FROM duplicate_quarantine_history", [], |row| row.get::<_, i64>(0)).unwrap(), 0);
        assert_eq!(conn.query_row("SELECT COUNT(1) FROM containers", [], |row| row.get::<_, i64>(0)).unwrap(), 0);
    }

    #[test]
    fn thumbnail_data_url_cache_returns_consistent_value() {
        let image_path = std::env::temp_dir().join(format!(
            "thumbscontainer_thumb_cache_{}.png",
            std::process::id()
        ));
        fs::write(&image_path, b"thumb-bytes").expect("thumbnail fixture should be written");

        let mut cache: HashMap<String, Option<String>> = HashMap::new();
        let path = image_path.to_string_lossy().to_string();
        let first = thumbnail_data_url_from_path_cached(&path, &mut cache);
        let second = thumbnail_data_url_from_path_cached(&path, &mut cache);

        assert_eq!(first, second);
        assert_eq!(cache.len(), 1);
        assert!(
            first
                .as_deref()
                .map(|value| value.starts_with("data:image/png;base64,"))
                .unwrap_or(false)
        );

        fs::remove_file(&image_path).expect("thumbnail fixture should be removed");
    }

    #[test]
    fn split_tags_csv_ignores_empty_entries() {
        let tags = split_tags_csv("alpha, beta ,, ,gamma");
        assert_eq!(tags, vec!["alpha", "beta", "gamma"]);
    }

    #[test]
    fn duplicate_peer_detection_requires_another_file() {
        let conn = Connection::open_in_memory().expect("in-memory db should open");
        conn.execute_batch(
            "
            CREATE TABLE files (
              id INTEGER PRIMARY KEY,
              hash TEXT NOT NULL,
              size INTEGER NOT NULL,
              path TEXT NOT NULL UNIQUE,
              filename TEXT NOT NULL,
              created_at TEXT NOT NULL DEFAULT (datetime('now')),
              updated_at TEXT NOT NULL DEFAULT (datetime('now'))
            );
            ",
        )
        .expect("files table should be creatable");

        conn.execute(
            "INSERT INTO files(id, hash, size, path, filename) VALUES (1, 'h', 10, 'a', 'a')",
            [],
        )
        .expect("insert should succeed");
        assert!(!file_has_duplicate_peer(&conn, "h", 10, 1).unwrap());

        conn.execute(
            "INSERT INTO files(id, hash, size, path, filename) VALUES (2, 'h', 10, 'b', 'b')",
            [],
        )
        .expect("second insert should succeed");
        assert!(file_has_duplicate_peer(&conn, "h", 10, 1).unwrap());
    }

    #[test]
    fn duplicate_overview_aggregates_counts_in_one_pass() {
        let conn = Connection::open_in_memory().expect("in-memory db should open");
        create_duplicate_overview_schema(&conn);

        conn.execute_batch(
            "
            INSERT INTO files(id, hash, size, path, filename, updated_at) VALUES
              (1, 'dup_a', 10, 'C:/media/a1.jpg', 'a1.jpg', '2026-11-01 00:00:00'),
              (2, 'dup_a', 10, 'C:/media/a2.jpg', 'a2.jpg', '2026-11-01 00:00:01'),
              (3, 'dup_b', 20, 'C:/media/b1.jpg', 'b1.jpg', '2026-11-01 00:00:02'),
              (4, 'dup_b', 20, 'C:/media/b2.jpg', 'b2.jpg', '2026-11-01 00:00:03'),
              (5, 'solo', 30, 'C:/media/c1.jpg', 'c1.jpg', '2026-11-01 00:00:04');
            INSERT INTO duplicate_quarantine_history(id, file_id, original_path, quarantine_path, quarantined_at) VALUES
              (1, 1, 'C:/media/a1.jpg', 'C:/media/.thumbscontainer_quarantine/1_a1.jpg', '2026-11-01 00:01:00'),
              (2, 2, 'C:/media/a2.jpg', 'C:/media/.thumbscontainer_quarantine/2_a2.jpg', '2026-11-01 00:01:01');
            INSERT INTO duplicate_quarantine_history(id, file_id, original_path, quarantine_path, quarantined_at, restored_at) VALUES
              (3, 3, 'C:/media/b1.jpg', 'C:/media/.thumbscontainer_quarantine/3_b1.jpg', '2026-11-01 00:01:02', '2026-11-01 00:02:00');
            ",
        )
        .expect("seed rows should insert");

        let overview =
            get_duplicate_overview_for_connection(&conn).expect("duplicate overview should succeed");
        assert_eq!(overview.total_files, 5);
        assert_eq!(overview.duplicate_groups, 2);
        assert_eq!(overview.duplicate_files, 4);
        assert_eq!(overview.quarantined_files, 2);
    }

    #[test]
    fn duplicate_overview_query_plan_uses_hash_size_index() {
        let conn = Connection::open_in_memory().expect("in-memory db should open");
        create_duplicate_overview_schema(&conn);

        for idx in 0..300i64 {
            let hash = format!("h{}", idx / 3);
            conn.execute(
                "
                INSERT INTO files(id, hash, size, path, filename, updated_at)
                VALUES (?, ?, ?, ?, ?, '2026-11-01 00:00:00')
                ",
                params![
                    idx + 1,
                    hash,
                    (idx / 3) + 1,
                    format!("C:/media/{idx}.jpg"),
                    format!("{idx}.jpg"),
                ],
            )
            .expect("file row should insert");
        }

        let mut stmt = conn
            .prepare(
                "
                EXPLAIN QUERY PLAN
                WITH grouped AS (
                    SELECT COUNT(1) AS group_count
                    FROM files
                    GROUP BY hash, size
                ),
                dupes AS (
                    SELECT
                        COALESCE(SUM(group_count), 0) AS total_files,
                        COALESCE(SUM(CASE WHEN group_count > 1 THEN 1 ELSE 0 END), 0) AS duplicate_groups,
                        COALESCE(SUM(CASE WHEN group_count > 1 THEN group_count ELSE 0 END), 0) AS duplicate_files
                    FROM grouped
                )
                SELECT
                    d.total_files,
                    d.duplicate_groups,
                    d.duplicate_files,
                    (
                        SELECT COUNT(1)
                        FROM duplicate_quarantine_history
                        WHERE restored_at IS NULL AND purged_at IS NULL
                    ) AS quarantined_files
                FROM dupes d
                ",
            )
            .expect("plan query should prepare");

        let rows = stmt
            .query_map([], |row| row.get::<_, String>(3))
            .expect("plan query should execute");
        let mut details: Vec<String> = Vec::new();
        for row in rows {
            details.push(row.expect("plan detail row should map"));
        }

        assert!(
            details.iter().any(|line| line.contains("idx_files_hash_size")),
            "expected query plan to use idx_files_hash_size, got: {:?}",
            details
        );
    }

    #[test]
    #[ignore]
    fn duplicate_overview_query_slice_benchmark_smoke() {
        let conn = Connection::open_in_memory().expect("in-memory db should open");
        create_duplicate_overview_schema(&conn);

        for idx in 0..18_000i64 {
            let hash_group = idx / 3;
            conn.execute(
                "
                INSERT INTO files(id, hash, size, path, filename, updated_at)
                VALUES (?, ?, ?, ?, ?, datetime('now'))
                ",
                params![
                    idx + 1,
                    format!("dup_{hash_group}"),
                    2048 + (hash_group % 64),
                    format!("C:/media/library/item{idx}.jpg"),
                    format!("item{idx}.jpg"),
                ],
            )
            .expect("file row should insert");
        }
        for idx in 0..1_500i64 {
            conn.execute(
                "
                INSERT INTO duplicate_quarantine_history(
                    id,
                    file_id,
                    original_path,
                    quarantine_path,
                    quarantined_at,
                    restored_at,
                    purged_at
                )
                VALUES (?, ?, ?, ?, datetime('now'), NULL, NULL)
                ",
                params![
                    idx + 1,
                    idx + 1,
                    format!("C:/media/library/item{idx}.jpg"),
                    format!("C:/media/library/.thumbscontainer_quarantine/{idx}_item.jpg"),
                ],
            )
            .expect("quarantine row should insert");
        }

        let started = Instant::now();
        let overview =
            get_duplicate_overview_for_connection(&conn).expect("duplicate overview should succeed");
        let elapsed = started.elapsed().as_millis();

        assert_eq!(overview.total_files, 18_000);
        assert_eq!(overview.duplicate_groups, 6_000);
        assert_eq!(overview.duplicate_files, 18_000);
        assert_eq!(overview.quarantined_files, 1_500);
        println!(
            "duplicate_overview_query_slice_benchmark_smoke: search_ms={elapsed} total_files={} duplicate_groups={} duplicate_files={} quarantined_files={}",
            overview.total_files,
            overview.duplicate_groups,
            overview.duplicate_files,
            overview.quarantined_files
        );
    }

    #[test]
    fn purge_quarantined_duplicate_helper_reuses_connection_and_marks_purged() {
        let conn = Connection::open_in_memory().expect("in-memory db should open");
        create_duplicate_overview_schema(&conn);

        let base = std::env::temp_dir().join(format!(
            "thumbscontainer_quarantine_purge_helper_{}",
            std::process::id()
        ));
        if base.exists() {
            let _ = fs::remove_dir_all(&base);
        }
        let quarantine_dir = base.join(".thumbscontainer_quarantine");
        fs::create_dir_all(&quarantine_dir).expect("quarantine dir should be creatable");
        let quarantined_file = quarantine_dir.join("1_sample.jpg");
        create_file(&quarantined_file);

        conn.execute(
            "
            INSERT INTO files(id, hash, size, path, filename, updated_at)
            VALUES (1, 'h1', 42, ?, 'sample.jpg', datetime('now'))
            ",
            [quarantined_file.to_string_lossy().as_ref()],
        )
        .expect("file row should insert");
        conn.execute(
            "
            INSERT INTO duplicate_quarantine_history(
                id,
                file_id,
                original_path,
                quarantine_path,
                quarantined_at
            )
            VALUES (1, 1, 'C:/media/sample.jpg', ?, datetime('now'))
            ",
            [quarantined_file.to_string_lossy().as_ref()],
        )
        .expect("quarantine history row should insert");

        let result = purge_quarantined_duplicate_for_connection(&conn, 1)
            .expect("purge helper should succeed");
        assert_eq!(result.action, "purge");
        assert_eq!(result.current_path, "(purged)");
        assert!(!quarantined_file.exists(), "quarantined file should be removed");

        let remaining_files = conn
            .query_row("SELECT COUNT(1) FROM files WHERE id = 1", [], |row| row.get::<_, i64>(0))
            .expect("files count should query");
        assert_eq!(remaining_files, 0);

        let purged_at = conn
            .query_row(
                "SELECT purged_at FROM duplicate_quarantine_history WHERE id = 1",
                [],
                |row| row.get::<_, Option<String>>(0),
            )
            .expect("purged_at should query");
        assert!(purged_at.is_some(), "purged_at should be recorded");

        if base.exists() {
            fs::remove_dir_all(&base).expect("temp purge helper directory should be removable");
        }
    }

    #[test]
    #[ignore]
    fn purge_quarantined_duplicate_connection_reuse_benchmark_smoke() {
        let conn = Connection::open_in_memory().expect("in-memory db should open");
        create_duplicate_overview_schema(&conn);

        let base = std::env::temp_dir().join(format!(
            "thumbscontainer_quarantine_purge_bench_{}",
            std::process::id()
        ));
        if base.exists() {
            let _ = fs::remove_dir_all(&base);
        }
        let quarantine_dir = base.join(".thumbscontainer_quarantine");
        fs::create_dir_all(&quarantine_dir).expect("quarantine dir should be creatable");

        let entry_count = 1_200i64;
        for idx in 1..=entry_count {
            let quarantined_file = quarantine_dir.join(format!("{idx}_sample.jpg"));
            create_file(&quarantined_file);
            conn.execute(
                "
                INSERT INTO files(id, hash, size, path, filename, updated_at)
                VALUES (?, ?, 42, ?, ?, datetime('now'))
                ",
                params![
                    idx,
                    format!("h{idx}"),
                    quarantined_file.to_string_lossy(),
                    format!("sample_{idx}.jpg"),
                ],
            )
            .expect("file row should insert");
            conn.execute(
                "
                INSERT INTO duplicate_quarantine_history(
                    id,
                    file_id,
                    original_path,
                    quarantine_path,
                    quarantined_at
                )
                VALUES (?, ?, ?, ?, datetime('now'))
                ",
                params![
                    idx,
                    idx,
                    format!("C:/media/sample_{idx}.jpg"),
                    quarantined_file.to_string_lossy(),
                ],
            )
            .expect("history row should insert");
        }

        let started = Instant::now();
        let summary = purge_all_quarantined_duplicates_for_connection(&conn)
            .expect("bulk purge helper should succeed");
        let elapsed = started.elapsed().as_millis();
        assert_eq!(summary.requested, entry_count as usize);
        assert_eq!(summary.purged, entry_count as usize);
        assert_eq!(summary.failed, 0);
        assert!(summary.failures.is_empty());

        let remaining_active = conn
            .query_row(
                "
                SELECT COUNT(1)
                FROM duplicate_quarantine_history
                WHERE restored_at IS NULL AND purged_at IS NULL
                ",
                [],
                |row| row.get::<_, i64>(0),
            )
            .expect("remaining active count should query");
        assert_eq!(remaining_active, 0);

        println!(
            "purge_quarantined_duplicate_connection_reuse_benchmark_smoke: purge_ms={elapsed} entries={entry_count}"
        );

        if base.exists() {
            fs::remove_dir_all(&base).expect("temp purge benchmark directory should be removable");
        }
    }

    #[test]
    fn bulk_purge_quarantined_duplicates_removes_empty_quarantine_directory() {
        let conn = Connection::open_in_memory().expect("in-memory db should open");
        create_duplicate_overview_schema(&conn);

        let base = std::env::temp_dir().join(format!(
            "thumbscontainer_quarantine_bulk_cleanup_{}",
            std::process::id()
        ));
        if base.exists() {
            let _ = fs::remove_dir_all(&base);
        }
        let quarantine_dir = base.join(".thumbscontainer_quarantine");
        fs::create_dir_all(&quarantine_dir).expect("quarantine dir should be creatable");

        for idx in 1..=2i64 {
            let quarantined_file = quarantine_dir.join(format!("{idx}_sample.jpg"));
            create_file(&quarantined_file);
            conn.execute(
                "
                INSERT INTO files(id, hash, size, path, filename, updated_at)
                VALUES (?, ?, 42, ?, ?, datetime('now'))
                ",
                params![
                    idx,
                    format!("h{idx}"),
                    quarantined_file.to_string_lossy(),
                    format!("sample_{idx}.jpg"),
                ],
            )
            .expect("file row should insert");
            conn.execute(
                "
                INSERT INTO duplicate_quarantine_history(
                    id,
                    file_id,
                    original_path,
                    quarantine_path,
                    quarantined_at
                )
                VALUES (?, ?, ?, ?, datetime('now'))
                ",
                params![
                    idx,
                    idx,
                    format!("C:/media/sample_{idx}.jpg"),
                    quarantined_file.to_string_lossy(),
                ],
            )
            .expect("history row should insert");
        }

        let summary = purge_all_quarantined_duplicates_for_connection(&conn)
            .expect("bulk purge helper should succeed");
        assert_eq!(summary.requested, 2);
        assert_eq!(summary.purged, 2);
        assert_eq!(summary.failed, 0);
        assert!(summary.failures.is_empty());
        assert!(
            !quarantine_dir.exists(),
            "empty quarantine directory should be removed after bulk purge"
        );

        if base.exists() {
            fs::remove_dir_all(&base).expect("temp bulk cleanup directory should be removable");
        }
    }

    #[test]
    fn bulk_purge_quarantined_duplicates_reports_missing_file_rows() {
        let conn = Connection::open_in_memory().expect("in-memory db should open");
        create_duplicate_overview_schema(&conn);

        conn.execute(
            "
            INSERT INTO duplicate_quarantine_history(
                id,
                file_id,
                original_path,
                quarantine_path,
                quarantined_at
            )
            VALUES (1, 99, 'C:/media/missing.jpg', 'C:/media/.thumbscontainer_quarantine/99_missing.jpg', datetime('now'))
            ",
            [],
        )
        .expect("history row should insert");

        let summary = purge_all_quarantined_duplicates_for_connection(&conn)
            .expect("bulk purge helper should succeed");
        assert_eq!(summary.requested, 1);
        assert_eq!(summary.purged, 0);
        assert_eq!(summary.failed, 1);
        assert!(
            summary.failures[0].contains("failed to resolve file 99: Query returned no rows"),
            "unexpected failure payload: {:?}",
            summary.failures
        );

        let active_count = conn
            .query_row(
                "
                SELECT COUNT(1)
                FROM duplicate_quarantine_history
                WHERE restored_at IS NULL AND purged_at IS NULL
                ",
                [],
                |row| row.get::<_, i64>(0),
            )
            .expect("active history count should query");
        assert_eq!(active_count, 1);
    }

    #[test]
    fn remove_file_and_orphaned_container_preserves_referenced_parent_and_removes_orphan() {
        let conn = Connection::open_in_memory().expect("in-memory db should open");
        create_file_and_container_schema(&conn);
        conn.execute_batch(
            "
            CREATE TABLE container_children (
                parent_container_id INTEGER NOT NULL,
                child_container_id INTEGER NOT NULL,
                created_at TEXT NOT NULL DEFAULT (datetime('now')),
                PRIMARY KEY (parent_container_id, child_container_id)
            );
            ",
        )
        .expect("container_children table should be creatable");

        conn.execute_batch(
            "
            INSERT INTO containers(id, container_type, display_name, source_path) VALUES
              (1, 'image', 'parent-a', 'C:/media/a.jpg'),
              (2, 'image', 'child-a', 'C:/media/child.jpg'),
              (3, 'image', 'orphan-b', 'C:/media/b.jpg');
            INSERT INTO files(id, hash, size, path, filename, updated_at) VALUES
              (11, 'h11', 100, 'C:/media/a.jpg', 'a.jpg', datetime('now')),
              (33, 'h33', 100, 'C:/media/b.jpg', 'b.jpg', datetime('now'));
            INSERT INTO file_containers(file_id, container_id) VALUES
              (11, 1),
              (33, 3);
            INSERT INTO container_children(parent_container_id, child_container_id) VALUES
              (1, 2);
            ",
        )
        .expect("seed rows should insert");

        remove_file_and_orphaned_container(&conn, 11)
            .expect("removing parent-linked file should succeed");
        let remaining_parent = conn
            .query_row("SELECT COUNT(1) FROM containers WHERE id = 1", [], |row| {
                row.get::<_, i64>(0)
            })
            .expect("container query should succeed");
        assert_eq!(
            remaining_parent, 1,
            "parent container should remain because it still has child links"
        );

        remove_file_and_orphaned_container(&conn, 33)
            .expect("removing orphan-linked file should succeed");
        let remaining_orphan = conn
            .query_row("SELECT COUNT(1) FROM containers WHERE id = 3", [], |row| {
                row.get::<_, i64>(0)
            })
            .expect("container query should succeed");
        assert_eq!(remaining_orphan, 0, "orphan container should be removed");
    }

    #[test]
    fn duplicate_group_query_orders_by_size_recency_and_hash() {
        let conn = Connection::open_in_memory().expect("in-memory db should open");
        create_duplicate_query_schema(&conn);

        conn.execute_batch(
            "
            INSERT INTO files(id, hash, size, path, filename, updated_at) VALUES
              (1, 'group_a', 100, 'C:/media/a1.jpg', 'a1.jpg', '2026-09-01 09:00:00'),
              (2, 'group_a', 100, 'C:/media/a2.jpg', 'a2.jpg', '2026-09-01 09:00:00'),
              (3, 'group_a', 100, 'C:/media/a3.jpg', 'a3.jpg', '2026-09-01 08:00:00'),
              (4, 'group_b', 100, 'C:/media/b1.jpg', 'b1.jpg', '2026-09-01 11:00:00'),
              (5, 'group_b', 100, 'C:/media/b2.jpg', 'b2.jpg', '2026-09-01 10:00:00'),
              (6, 'group_c', 100, 'C:/media/c1.jpg', 'c1.jpg', '2026-09-01 07:00:00'),
              (7, 'group_c', 100, 'C:/media/c2.jpg', 'c2.jpg', '2026-09-01 06:00:00');
            ",
        )
        .expect("duplicate group seed data should insert");

        let groups = list_duplicate_groups_for_connection(&conn, 10, 10)
            .expect("duplicate groups should load");

        assert_eq!(groups.len(), 3);
        assert_eq!(groups[0].hash, "group_a");
        assert_eq!(groups[0].file_count, 3);
        assert_eq!(groups[1].hash, "group_b");
        assert_eq!(groups[2].hash, "group_c");

        let top_group_file_ids: Vec<i64> = groups[0].files.iter().map(|file| file.id).collect();
        assert_eq!(top_group_file_ids, vec![2, 1, 3]);
    }

    #[test]
    fn duplicate_group_query_includes_sorted_tags_and_rating() {
        let conn = Connection::open_in_memory().expect("in-memory db should open");
        create_duplicate_query_schema(&conn);

        conn.execute_batch(
            "
            INSERT INTO files(id, hash, size, path, filename, updated_at) VALUES
              (1, 'group_a', 100, 'C:/media/a1.jpg', 'a1.jpg', '2026-09-01 09:00:00'),
              (2, 'group_a', 100, 'C:/media/a2.jpg', 'a2.jpg', '2026-09-01 09:00:01');
            INSERT INTO tags(id, name) VALUES
              (1, 'beta'),
              (2, 'alpha');
            INSERT INTO file_tags(file_id, tag_id) VALUES
              (1, 1),
              (1, 2);
            INSERT INTO file_ratings(file_id, rating) VALUES (1, 4);
            ",
        )
        .expect("duplicate group seed should insert");

        let groups = list_duplicate_groups_for_connection(&conn, 10, 10)
            .expect("duplicate groups should load");
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].files.len(), 2);

        let tagged = groups[0]
            .files
            .iter()
            .find(|file| file.id == 1)
            .expect("tagged file should be present");
        assert_eq!(tagged.tags, vec!["alpha".to_string(), "beta".to_string()]);
        assert_eq!(tagged.rating, Some(4));
    }

    #[test]
    fn duplicate_groups_query_plan_uses_hash_size_index() {
        let conn = Connection::open_in_memory().expect("in-memory db should open");
        create_duplicate_query_schema(&conn);

        for idx in 0..900i64 {
            let hash = format!("dup_{}", idx / 3);
            conn.execute(
                "
                INSERT INTO files(id, hash, size, path, filename, updated_at)
                VALUES (?, ?, ?, ?, ?, datetime('now'))
                ",
                params![
                    idx + 1,
                    hash,
                    100 + (idx / 3),
                    format!("C:/media/{idx}.jpg"),
                    format!("{idx}.jpg"),
                ],
            )
            .expect("file row should insert");
        }

        let mut stmt = conn
            .prepare(
                "
                EXPLAIN QUERY PLAN
                WITH selected_groups AS (
                    SELECT
                        hash,
                        size,
                        COUNT(1) AS file_count,
                        MAX(updated_at) AS latest_updated_at
                    FROM files INDEXED BY idx_files_hash_size
                    GROUP BY hash, size
                    HAVING COUNT(1) > 1
                    ORDER BY file_count DESC, latest_updated_at DESC, hash ASC
                    LIMIT ?1
                ),
                ranked_files AS (
                    SELECT
                        f.id,
                        f.hash,
                        f.size,
                        ROW_NUMBER() OVER (
                            PARTITION BY f.hash, f.size
                            ORDER BY f.updated_at DESC, f.id DESC
                        ) AS file_rank
                    FROM files f INDEXED BY idx_files_hash_size
                    INNER JOIN selected_groups sg
                        ON sg.hash = f.hash
                       AND sg.size = f.size
                )
                SELECT
                    sg.hash,
                    sg.size,
                    rf.id
                FROM selected_groups sg
                INNER JOIN ranked_files rf
                    ON rf.hash = sg.hash
                   AND rf.size = sg.size
                   AND rf.file_rank <= ?2
                ORDER BY
                    sg.file_count DESC,
                    sg.latest_updated_at DESC,
                    sg.hash ASC,
                    rf.file_rank ASC
                ",
            )
            .expect("plan query should prepare");

        let rows = stmt
            .query_map(params![200i64, 100i64], |row| row.get::<_, String>(3))
            .expect("plan query should execute");
        let mut details: Vec<String> = Vec::new();
        for row in rows {
            details.push(row.expect("plan detail row should map"));
        }

        assert!(
            details.iter().any(|line| line.contains("idx_files_hash_size")),
            "expected query plan to use idx_files_hash_size, got: {:?}",
            details
        );
    }

    #[test]
    #[ignore]
    fn duplicate_groups_query_slice_benchmark_smoke() {
        let conn = Connection::open_in_memory().expect("in-memory db should open");
        create_duplicate_query_schema(&conn);

        conn.execute("INSERT INTO tags(id, name) VALUES (1, 'focus')", [])
            .expect("tag row should insert");

        let mut file_id = 1i64;
        for group_idx in 0..2_500i64 {
            let hash = format!("dup_group_{group_idx}");
            for variant in 0..3i64 {
                let path = format!("C:/media/group{group_idx}/item{variant}.jpg");
                let filename = format!("item{variant}.jpg");
                conn.execute(
                    "
                    INSERT INTO files(id, hash, size, path, filename, updated_at)
                    VALUES (?, ?, 1000, ?, ?, datetime('now'))
                    ",
                    params![file_id, hash, path, filename],
                )
                .expect("file row should insert");

                if variant % 2 == 0 {
                    conn.execute(
                        "INSERT INTO thumbnails(file_id, thumbnail_path) VALUES (?, ?)",
                        params![file_id, format!("thumb-{file_id}.jpg")],
                    )
                    .expect("thumbnail row should insert");
                }
                if variant % 3 == 0 {
                    conn.execute(
                        "INSERT INTO file_ratings(file_id, rating) VALUES (?, ?)",
                        params![file_id, 4],
                    )
                    .expect("rating row should insert");
                }
                if variant % 2 == 0 {
                    conn.execute(
                        "INSERT INTO file_tags(file_id, tag_id) VALUES (?, 1)",
                        params![file_id],
                    )
                    .expect("file tag row should insert");
                }
                file_id += 1;
            }
        }

        let started = Instant::now();
        let groups = list_duplicate_groups_for_connection(&conn, 200, 100)
            .expect("list_duplicate_groups_for_connection should succeed");
        let elapsed = started.elapsed().as_millis();

        assert!(!groups.is_empty());
        println!(
            "duplicate_groups_query_slice_benchmark_smoke: search_ms={elapsed} groups={} first_group_files={}",
            groups.len(),
            groups[0].files.len()
        );
    }

    #[test]
    #[ignore]
    fn duplicate_groups_query_slice_benchmark_real_db_if_available() {
        let candidates = [
            "../scripts/t024-real-bench/t014-20261031-hintmap-r2/db/post/thumbscontainer.db",
            "../scripts/t024-real-bench/t014-20261031-r2/db/post/thumbscontainer.db",
        ];
        let db_path = candidates.iter().find(|p| Path::new(p).exists());
        let Some(db_path) = db_path else {
            println!(
                "duplicate_groups_query_slice_benchmark_real_db_if_available: skipped (no benchmark db found)"
            );
            return;
        };

        let conn = Connection::open(db_path).expect("benchmark db should open");

        let started = Instant::now();
        let groups = list_duplicate_groups_for_connection(&conn, 200, 100)
            .expect("list_duplicate_groups_for_connection should succeed");
        let elapsed = started.elapsed().as_millis();
        let first_group_files = groups.first().map(|group| group.files.len()).unwrap_or(0);

        println!(
            "duplicate_groups_query_slice_benchmark_real_db_if_available: db={} search_ms={} groups={} first_group_files={}",
            db_path,
            elapsed,
            groups.len(),
            first_group_files
        );
    }

    #[test]
    fn move_path_update_keeps_container_link_and_updates_metadata() {
        let conn = Connection::open_in_memory().expect("in-memory db should open");
        create_file_and_container_schema(&conn);

        conn.execute(
            "INSERT INTO files(id, hash, size, path, filename) VALUES (1, 'h1', 42, 'C:/source/original.jpg', 'original.jpg')",
            [],
        )
        .expect("file seed should insert");

        let initial_container = upsert_file_container(&conn, 1, "original.jpg", "C:/source/original.jpg")
            .expect("initial container upsert should succeed")
            .container_id;

        let (_, updated_container, container_type) = update_file_record_and_container_for_move(
            &conn,
            1,
            "D:/target/renamed.jpg",
        )
        .expect("path update helper should succeed");

        assert_eq!(updated_container, initial_container);
        assert_eq!(container_type, "image");

        let (path, filename): (String, String) = conn
            .query_row(
                "SELECT path, filename FROM files WHERE id = 1",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .expect("updated file should be queryable");
        assert_eq!(path, "D:/target/renamed.jpg");
        assert_eq!(filename, "renamed.jpg");

        let (display_name, source_path): (String, String) = conn
            .query_row(
                "SELECT display_name, source_path FROM containers WHERE id = ?",
                [updated_container],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .expect("updated container should be queryable");
        assert_eq!(display_name, "renamed.jpg");
        assert_eq!(source_path, "D:/target/renamed.jpg");

        let linked_container_id: i64 = conn
            .query_row(
                "SELECT container_id FROM file_containers WHERE file_id = 1",
                [],
                |row| row.get(0),
            )
            .expect("file should still be linked to a container");
        assert_eq!(linked_container_id, updated_container);
    }

    #[test]
    fn registration_benchmark_runs_are_recorded_and_ordered() {
        let conn = Connection::open_in_memory().expect("in-memory db should open");
        conn.execute_batch(
            "
            CREATE TABLE registration_benchmark_runs (
                id INTEGER PRIMARY KEY,
                folder_path TEXT NOT NULL,
                scanned_files INTEGER NOT NULL,
                inserted_files INTEGER NOT NULL,
                updated_paths INTEGER NOT NULL,
                skipped_files INTEGER NOT NULL,
                hashed_bytes INTEGER NOT NULL,
                discovery_elapsed_ms INTEGER NOT NULL,
                processing_elapsed_ms INTEGER NOT NULL,
                postprocess_elapsed_ms INTEGER NOT NULL,
                total_elapsed_ms INTEGER NOT NULL,
                created_at TEXT NOT NULL DEFAULT (datetime('now'))
            );
            ",
        )
        .expect("registration benchmark schema should be creatable");

        let first = super::RegisterResult {
            scanned_files: 10,
            inserted_files: 10,
            updated_paths: 0,
            skipped_files: 0,
            created_containers: 10,
            updated_containers: 0,
            created_group_containers: 1,
            updated_group_containers: 0,
            created_thumbnails: 10,
            updated_thumbnails: 0,
            queued_thumbnail_tasks: 0,
            background_job_id: None,
            canceled: false,
            hashed_bytes: 5_000,
            discovery_elapsed_ms: 30,
            processing_elapsed_ms: 120,
            postprocess_elapsed_ms: 20,
            total_elapsed_ms: 170,
        };
        record_registration_benchmark_run(&conn, "C:/dataset/a", &first)
            .expect("first benchmark run should be recorded");

        let second = super::RegisterResult {
            scanned_files: 12,
            inserted_files: 11,
            updated_paths: 1,
            skipped_files: 0,
            created_containers: 11,
            updated_containers: 1,
            created_group_containers: 1,
            updated_group_containers: 0,
            created_thumbnails: 11,
            updated_thumbnails: 1,
            queued_thumbnail_tasks: 0,
            background_job_id: None,
            canceled: false,
            hashed_bytes: 8_000,
            discovery_elapsed_ms: 25,
            processing_elapsed_ms: 100,
            postprocess_elapsed_ms: 15,
            total_elapsed_ms: 140,
        };
        record_registration_benchmark_run(&conn, "C:/dataset/b", &second)
            .expect("second benchmark run should be recorded");

        let runs = list_registration_benchmarks_for_connection(&conn, 10)
            .expect("benchmark list should load");
        assert_eq!(runs.len(), 2);
        assert_eq!(runs[0].folder_path, "C:/dataset/b");
        assert_eq!(runs[0].hashed_bytes, 8_000);
        assert_eq!(runs[1].folder_path, "C:/dataset/a");
        assert_eq!(runs[1].total_elapsed_ms, 170);
    }

    #[test]
    fn detect_container_type_covers_added_extensions() {
        for ext in [
            "3gp", "asf", "divx", "flv", "m2t", "m2ts", "m4v", "mov", "mpeg", "mpg",
            "ogm", "rm", "swf", "ts", "vg2", "wmv",
        ] {
            assert_eq!(detect_container_type(&format!("video.{ext}")), "video");
            assert!(is_video_extension(ext));
        }

        for ext in ["bmp", "jpe"] {
            assert_eq!(detect_container_type(&format!("image.{ext}")), "image");
            assert!(is_image_extension(ext));
        }

        for ext in ["pdf", "iso"] {
            assert_eq!(detect_container_type(&format!("file.{ext}")), "archive");
            assert!(is_archive_container_extension(ext));
        }
    }

    #[test]
    fn quarantine_path_detection_handles_known_folder_names() {
        assert!(path_is_quarantine_path(Path::new("C:/x/.thumbscontainer_quarantine/file.mp4")));
        assert!(path_is_quarantine_path(Path::new("C:/x/duplicate_quarantine/file.mp4")));
        assert!(!path_is_quarantine_path(Path::new("C:/x/media/file.mp4")));
    }

    #[test]
    fn configure_db_connection_enables_wal_busy_timeout_and_foreign_keys() {
        let base = std::env::temp_dir().join(format!(
            "thumbscontainer_wal_test_{}_{}",
            std::process::id(),
            Instant::now().elapsed().as_nanos()
        ));
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(&base).expect("failed to create temp db dir");
        let db_path = base.join("test.db");

        {
            let conn = Connection::open(&db_path).expect("failed to open temp db");
            configure_db_connection(&conn).expect("configure_db_connection should succeed");

            let journal_mode: String = conn
                .query_row("PRAGMA journal_mode", [], |row| row.get(0))
                .expect("failed to query journal_mode");
            assert_eq!(journal_mode.to_ascii_lowercase(), "wal");

            let busy_timeout: i64 = conn
                .query_row("PRAGMA busy_timeout", [], |row| row.get(0))
                .expect("failed to query busy_timeout");
            assert_eq!(busy_timeout, i64::try_from(DB_BUSY_TIMEOUT_MS).unwrap());

            let foreign_keys: i64 = conn
                .query_row("PRAGMA foreign_keys", [], |row| row.get(0))
                .expect("failed to query foreign_keys");
            assert_eq!(foreign_keys, 1);
        }

        fs::remove_dir_all(&base).expect("failed to clean up temp db dir");
    }

    #[test]
    fn temp_extract_dir_is_removed_and_untracked_on_drop() {
        let base = std::env::temp_dir().join(format!(
            "thumbscontainer_temp_extract_test_{}_{}",
            std::process::id(),
            Instant::now().elapsed().as_nanos()
        ));
        let _ = fs::remove_dir_all(&base);

        let created_path: PathBuf;
        {
            let guard = TempExtractDir::create_under(&base, "arc_hash_123")
                .expect("temp extract dir should be created");
            created_path = guard.path().to_path_buf();
            assert!(created_path.exists());
            create_file(&created_path.join("nested/page01.jpg"));

            let is_tracked = active_archive_extract_dirs()
                .lock()
                .expect("active extract lock")
                .contains(&created_path);
            assert!(is_tracked);
        }

        assert!(!created_path.exists());
        let is_tracked_after_drop = active_archive_extract_dirs()
            .lock()
            .expect("active extract lock")
            .contains(&created_path);
        assert!(!is_tracked_after_drop);

        fs::remove_dir_all(&base).expect("failed to clean up temp extract test base dir");
    }

    #[test]
    fn stale_archive_extract_cleanup_skips_active_and_removes_leaked_dirs() {
        let app_root = std::env::temp_dir().join(format!(
            "thumbscontainer_stale_extract_test_{}_{}",
            std::process::id(),
            Instant::now().elapsed().as_nanos()
        ));
        let _ = fs::remove_dir_all(&app_root);

        let extract_base = app_root.join("archive_extract");
        let leaked_one = extract_base.join("leaked_hash_1");
        let leaked_two = app_root.join("archive_extract_virtual").join("leaked_hash_2");
        create_file(&leaked_one.join("sub/img.png"));
        create_file(&leaked_two.join("nested/img.jpg"));

        let active_guard = TempExtractDir::create_under(&extract_base, "active_hash_3")
            .expect("active extract dir should be created");
        create_file(&active_guard.path().join("live.jpg"));

        let stale_before = list_stale_archive_extract_dirs_in_root(&app_root)
            .expect("stale listing should succeed");
        assert_eq!(stale_before.len(), 2);
        assert!(stale_before.contains(&leaked_one));
        assert!(stale_before.contains(&leaked_two));
        assert!(!stale_before.iter().any(|p| p == active_guard.path()));

        let removed = cleanup_stale_archive_extract_dirs_in_root(&app_root)
            .expect("stale cleanup should succeed");
        assert_eq!(removed, 2);
        assert!(!leaked_one.exists());
        assert!(!leaked_two.exists());
        assert!(!app_root.join("archive_extract_virtual").exists());
        assert!(active_guard.path().exists());

        let stale_after = list_stale_archive_extract_dirs_in_root(&app_root)
            .expect("stale listing after cleanup should succeed");
        assert!(stale_after.is_empty());

        drop(active_guard);
        fs::remove_dir_all(&app_root).expect("failed to clean up stale extract test root");
    }

    #[test]
    fn thumbnail_job_queue_enqueues_fifo_and_maps_media_kinds() {
        let queue = ThumbnailJobQueue::default();
        assert_eq!(
            queue
                .enqueue_job("C:/empty".to_string(), Vec::new())
                .expect("empty enqueue should succeed"),
            None
        );

        let mut tasks_one = Vec::new();
        enqueue_thumbnail_task(&mut tasks_one, 1, 10, "C:/m/a.mp4", "h1", 100, "a.mp4");
        enqueue_thumbnail_task(&mut tasks_one, 2, 11, "C:/m/b.jpg", "h2", 200, "b.jpg");
        enqueue_thumbnail_task(&mut tasks_one, 3, 12, "C:/m/c.zip", "h3", 300, "c.zip");
        enqueue_thumbnail_task(&mut tasks_one, 4, 13, "C:/m/readme.txt", "h4", 400, "readme.txt");
        assert_eq!(tasks_one.len(), 3);

        match &tasks_one[0] {
            BackgroundThumbnailTask::Generate(task) => {
                assert_eq!(task.kind, ThumbnailTaskKind::Video);
                assert_eq!(task.file_id, 1);
            }
            _ => panic!("expected video task"),
        }
        match &tasks_one[1] {
            BackgroundThumbnailTask::Generate(task) => {
                assert_eq!(task.kind, ThumbnailTaskKind::Image);
                assert_eq!(task.file_id, 2);
            }
            _ => panic!("expected image task"),
        }
        match &tasks_one[2] {
            BackgroundThumbnailTask::Generate(task) => {
                assert_eq!(task.kind, ThumbnailTaskKind::Archive);
                assert_eq!(task.file_id, 3);
            }
            _ => panic!("expected archive task"),
        }

        let id1 = queue
            .enqueue_job("C:/folder1".to_string(), tasks_one)
            .expect("job 1 enqueue")
            .expect("job 1 should have id");
        let id2 = queue
            .enqueue_job(
                "C:/folder2".to_string(),
                vec![BackgroundThumbnailTask::RebuildGroups {
                    folder_path: "C:/folder2".to_string(),
                    max_slots: 16,
                }],
            )
            .expect("job 2 enqueue")
            .expect("job 2 should have id");

        assert_eq!(id1, 1);
        assert_eq!(id2, 2);

        let first = queue.pop_job().expect("first job should pop");
        assert_eq!(first.id, 1);
        assert_eq!(first.folder_path, "C:/folder1");
        assert_eq!(first.tasks.len(), 3);

        let second = queue.pop_job().expect("second job should pop");
        assert_eq!(second.id, 2);
        assert_eq!(second.folder_path, "C:/folder2");
        assert_eq!(second.tasks.len(), 1);

        assert!(queue.pop_job().is_none());
    }

    #[test]
    fn injected_background_task_error_matches_default_marker_case_insensitively() {
        let matched = injected_background_task_error("C:/media/sample___FAIL_BG__/clip.mp4");
        assert!(matched.is_some());
        assert!(injected_background_task_error("C:/media/sample/clip.mp4").is_none());
    }
}
