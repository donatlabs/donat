//! Deploy-time subcommands that are NOT part of the serving request path:
//!
//! - `migrate` — apply versioned `.sql` schema migrations (DDL) via refinery,
//!   tracked in `refinery_schema_history` for an application's migrations
//!   and in `donat.engine_migration_history` for the engine's own. This is the only thing
//!   that mutates the database schema; the serving binary never runs DDL.
//! - `validate` — load the YAML metadata, introspect the (migrated) database,
//!   and report inconsistencies (tracked tables / relationship targets /
//!   computed-field functions missing from the DB, inherited-role permission
//!   conflicts). Non-zero exit on any inconsistency, so a deploy fails fast
//!   before the serving binary boots known-bad metadata.
//!
//! Together these replace the runtime `run_sql` / metadata-mutation API:
//! schema is migrated out-of-band, metadata is desired-state in YAML.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};

#[derive(Debug, Clone)]
struct SqlMigration {
    version: i64,
    name: String,
    path: PathBuf,
    sql: String,
}

const BUILTIN_CATALOG_MIGRATIONS: &[&str] = &[
    include_str!("../../../migrations/V20260613222215__donat_cron.sql"),
    include_str!("../../../migrations/V20260613222216__donat_event_log.sql"),
];

// Do not add new deploy-time catalogs here. This legacy bootstrap runs while
// a serving snapshot stages its existing cron/event support. Command journals,
// process journals, and their helpers must be applied through the explicit
// `donat migrate --migrations-dir ...` path only.

include!(concat!(env!("OUT_DIR"), "/engine_migrations.rs"));

/// Where the engine keeps the history of its own migrations: apart from an
/// application's, so that an application migration may carry any version —
/// including one the engine's own migrations also carry — without either
/// being mistaken for the other.
const ENGINE_HISTORY: &str = "donat.engine_migration_history";
/// Where an application's migrations are recorded, as they always were.
const APPLICATION_HISTORY: &str = "refinery_schema_history";

/// Whose migrations a directory holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MigrationSet {
    /// The engine's own, shipped in the image at `/usr/share/donat/migrations`.
    Engine,
    /// An application's.
    Application,
}

impl MigrationSet {
    fn history(self) -> &'static str {
        match self {
            Self::Engine => ENGINE_HISTORY,
            Self::Application => APPLICATION_HISTORY,
        }
    }
}

fn is_engine_migration(version: i64, name: &str) -> bool {
    ENGINE_MIGRATIONS
        .binary_search_by(|(v, n)| (*v, *n).cmp(&(version, name)))
        .is_ok()
}

/// The set a directory's migrations belong to. A directory that holds some
/// of the engine's migrations and some of its own is refused: the engine's
/// are applied from the engine's directory, and a copy beside an
/// application's would be recorded as the application's.
fn classify(migrations: &[SqlMigration]) -> Result<MigrationSet> {
    let engine: Vec<&SqlMigration> = migrations
        .iter()
        .filter(|m| is_engine_migration(m.version, &m.name))
        .collect();
    if engine.is_empty() {
        return Ok(MigrationSet::Application);
    }
    if engine.len() == migrations.len() {
        return Ok(MigrationSet::Engine);
    }
    let example = engine[0];
    bail!(
        "this directory holds {} of the engine's own migrations (V{}__{} among them) beside {} of its own; \
         the engine's are applied from the engine's directory (/usr/share/donat/migrations in the image) — \
         remove the copies from this one",
        engine.len(),
        example.version,
        example.name,
        migrations.len() - engine.len()
    )
}

/// What one run would do: the migrations to apply, in order, and every
/// version already recorded under another name. Nothing is applied when the
/// second list is not empty.
#[derive(Debug, Default)]
pub struct MigrationPlan {
    pub pending: Vec<(i64, String)>,
    pub diverged: Vec<String>,
}

/// Apply all pending `.sql` migrations in `dir` to the database.
pub async fn run_migrate(database_url: &str, dir: &Path) -> Result<()> {
    migrate(database_url, dir, false).await.map(|_| ())
}

/// Say what `run_migrate` would apply, and why it would refuse, without
/// changing anything.
pub async fn check_migrate(database_url: &str, dir: &Path) -> Result<MigrationPlan> {
    migrate(database_url, dir, true).await
}

async fn migrate(database_url: &str, dir: &Path, check_only: bool) -> Result<MigrationPlan> {
    let migrations = load_sql_migrations(dir)
        .with_context(|| format!("loading migrations from {}", dir.display()))?;
    if migrations.is_empty() {
        tracing::warn!(dir = %dir.display(), "no .sql migrations found");
        return Ok(MigrationPlan::default());
    }
    let set = classify(&migrations)?;
    let (mut client, conn) = tokio_postgres::connect(database_url, crate::pgtls::connector())
        .await
        .context("connecting to database for migrate")?;
    let conn = tokio::spawn(conn);

    if !check_only {
        ensure_engine_catalog(&client)
            .await
            .context("ensuring engine catalog")?;
        ensure_history_tables(&client)
            .await
            .context("ensuring migration history tables")?;
        copy_engine_history(&client)
            .await
            .context("copying the engine's migrations into their own history")?;
    }
    let mut applied = applied_migrations(&client, set)
        .await
        .context("loading migration history")?;

    // What the history becomes before anything is applied: an existing
    // schema adopted, sequential versions carried onto timestamps. `--check`
    // works it out the same way and writes none of it.
    let adopt = set == MigrationSet::Application
        && applied.is_empty()
        && adopt_existing_schema_enabled()
        && existing_user_schema(&client).await?;
    if adopt {
        if check_only {
            for migration in &migrations {
                applied.insert(migration.version, migration.name.clone());
            }
        } else {
            adopt_existing_migrations(&mut client, &migrations)
                .await
                .context("adopting existing database schema")?;
            applied = applied_migrations(&client, set)
                .await
                .context("loading migration history after adoption")?;
        }
    }
    let moves = if set == MigrationSet::Application {
        timestamp_moves(&migrations, &applied)
    } else {
        Vec::new()
    };
    if !moves.is_empty() {
        if check_only {
            for (from, to, name) in &moves {
                applied.remove(from);
                applied.insert(*to, name.clone());
            }
        } else {
            renumber(&mut client, &moves).await?;
            applied = applied_migrations(&client, set)
                .await
                .context("loading migration history after renumbering")?;
        }
    }

    // The whole plan first: every version already recorded under another
    // name is named, and nothing is applied while there is one.
    let mut plan = MigrationPlan::default();
    for migration in &migrations {
        match applied.get(&migration.version) {
            Some(applied_name) if applied_name != &migration.name => {
                plan.diverged.push(format!(
                    "migration version {} was already applied as {:?}, but {} has {:?}",
                    migration.version,
                    applied_name,
                    migration.path.display(),
                    migration.name
                ));
            }
            Some(_) => {}
            None => plan
                .pending
                .push((migration.version, migration.name.clone())),
        }
    }
    if check_only {
        conn.abort();
        return Ok(plan);
    }
    if !plan.diverged.is_empty() {
        bail!(
            "nothing was applied: {} — a migration that already ran is never edited or renamed; \
             add a new one",
            plan.diverged.join("; ")
        );
    }

    let lock_timeout = lock_timeout_setting(std::env::var(LOCK_TIMEOUT_VARIABLE).ok().as_deref())
        .map_err(anyhow::Error::msg)?;
    if plan.pending.is_empty() {
        tracing::info!("migrations already up to date");
        conn.abort();
        return Ok(plan);
    }

    // Each migration commits on its own, as Postgres needs for some of them
    // (a value `ALTER TYPE … ADD VALUE` adds is usable only after it
    // commits). A run stops at the first that fails; what it committed
    // before stays, and running again resumes there.
    for migration in migrations
        .iter()
        .filter(|m| !applied.contains_key(&m.version))
    {
        let tx = client
            .transaction()
            .await
            .with_context(|| format!("starting transaction for {}", migration.path.display()))?;
        if let Some(setting) = &lock_timeout {
            tx.batch_execute(setting).await.with_context(|| {
                format!("bounding the lock wait for {}", migration.path.display())
            })?;
        }
        if set == MigrationSet::Application {
            // A database migrated before the histories were separated may
            // hold one of the engine's rows at this very version; the engine
            // keeps its copy in its own history, so the shared one makes room.
            tx.execute(
                "DELETE FROM refinery_schema_history WHERE version = $1",
                &[&migration.version],
            )
            .await
            .with_context(|| format!("making room for {}", migration.path.display()))?;
        }
        tx.batch_execute(&migration.sql)
            .await
            .with_context(|| format!("applying migration {}", migration.path.display()))?;
        tx.execute(
            &format!(
                "INSERT INTO {} (version, name, applied_on) VALUES ($1, $2, now())",
                set.history()
            ),
            &[&migration.version, &migration.name],
        )
        .await
        .with_context(|| format!("recording migration {}", migration.path.display()))?;
        tx.commit()
            .await
            .with_context(|| format!("committing migration {}", migration.path.display()))?;
        tracing::info!(
            version = migration.version,
            name = %migration.name,
            "applied migration"
        );
    }
    conn.abort();
    Ok(plan)
}

/// A database migrated before the engine kept its own history has the
/// engine's migrations in `refinery_schema_history`, beside the
/// application's. Copy them into the engine's history — recognised by
/// version and name together, so an application migration that shares a
/// version is never taken for one. The rows stay where they were, so an
/// older engine image rolled back to still finds its own history; one is
/// removed only when an application migration needs its version.
async fn copy_engine_history(client: &tokio_postgres::Client) -> Result<()> {
    let versions: Vec<i64> = ENGINE_MIGRATIONS.iter().map(|(v, _)| *v).collect();
    let names: Vec<String> = ENGINE_MIGRATIONS
        .iter()
        .map(|(_, n)| n.to_string())
        .collect();
    let copied = client
        .execute(
            "INSERT INTO donat.engine_migration_history (version, name, applied_on)
             SELECT r.version, r.name, r.applied_on
             FROM refinery_schema_history r
             JOIN unnest($1::bigint[], $2::text[]) AS e(version, name)
               ON r.version = e.version AND r.name = e.name
             ON CONFLICT (version) DO NOTHING",
            &[&versions, &names],
        )
        .await?;
    if copied > 0 {
        tracing::info!(
            copied,
            "copied the engine's migrations from refinery_schema_history into donat.engine_migration_history"
        );
    }
    Ok(())
}

fn load_sql_migrations(dir: &Path) -> Result<Vec<SqlMigration>> {
    let mut migrations = Vec::new();
    for entry in std::fs::read_dir(dir)
        .with_context(|| format!("reading migrations directory {}", dir.display()))?
    {
        let entry = entry?;
        let path = entry.path();
        if path.is_dir() {
            let Some(dir_name) = path.file_name().and_then(|s| s.to_str()) else {
                bail!("migration path is not valid UTF-8: {}", path.display());
            };
            let up_sql = path.join("up.sql");
            if !up_sql.is_file() {
                continue;
            }
            let (version, name) = parse_migration_stem(dir_name)?;
            let sql = read_migration_sql(&up_sql)?;
            migrations.push(SqlMigration {
                version,
                name,
                path: up_sql,
                sql,
            });
            continue;
        }
        if !path.is_file() || path.extension().and_then(|s| s.to_str()) != Some("sql") {
            continue;
        }
        let file_name = path.file_name().and_then(|s| s.to_str()).ok_or_else(|| {
            anyhow::anyhow!("migration path is not valid UTF-8: {}", path.display())
        })?;
        let stem = file_name
            .strip_suffix(".sql")
            .ok_or_else(|| anyhow::anyhow!("migration file must end with .sql: {file_name}"))?;
        let (version, name) = parse_migration_stem(stem)?;
        let sql = read_migration_sql(&path)?;
        migrations.push(SqlMigration {
            version,
            name,
            path,
            sql,
        });
    }
    migrations.sort_by(|a, b| a.version.cmp(&b.version).then_with(|| a.path.cmp(&b.path)));

    for pair in migrations.windows(2) {
        if pair[0].version == pair[1].version {
            bail!(
                "duplicate migration version {} in {} and {}",
                pair[0].version,
                pair[0].path.display(),
                pair[1].path.display()
            );
        }
    }

    Ok(migrations)
}

fn read_migration_sql(path: &Path) -> Result<String> {
    let bytes =
        std::fs::read(path).with_context(|| format!("reading migration {}", path.display()))?;
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

fn parse_migration_stem(stem: &str) -> Result<(i64, String)> {
    let stem = stem
        .strip_prefix('V')
        .or_else(|| stem.strip_prefix('v'))
        .unwrap_or(stem);
    let (version, name) = stem
        .split_once("__")
        .or_else(|| stem.split_once('_'))
        .ok_or_else(|| {
            anyhow::anyhow!(
                "migration must use V<version>__<name>.sql or <version>_<name>/up.sql format: {stem}"
            )
        })?;
    if version.is_empty() || !version.chars().all(|c| c.is_ascii_digit()) {
        bail!("migration version must be a valid integer: {stem}");
    }
    if name.trim().is_empty() {
        bail!("migration name must not be empty: {stem}");
    }
    let version = version
        .parse::<i64>()
        .with_context(|| format!("migration version must fit in BIGINT: {stem}"))?;
    Ok((version, name.to_string()))
}

async fn ensure_engine_catalog(client: &tokio_postgres::Client) -> Result<()> {
    client
        .batch_execute("CREATE EXTENSION IF NOT EXISTS pgcrypto SCHEMA public;")
        .await?;
    for sql in BUILTIN_CATALOG_MIGRATIONS {
        client.batch_execute(sql).await?;
    }
    Ok(())
}

async fn ensure_history_tables(client: &tokio_postgres::Client) -> Result<()> {
    client
        .batch_execute(
            "
            CREATE TABLE IF NOT EXISTS refinery_schema_history (
                version BIGINT PRIMARY KEY,
                name TEXT NOT NULL,
                applied_on TIMESTAMPTZ NOT NULL DEFAULT now()
            );
            ALTER TABLE refinery_schema_history
                ALTER COLUMN version TYPE BIGINT;
            ALTER TABLE refinery_schema_history
                ALTER COLUMN name TYPE TEXT;
            CREATE SCHEMA IF NOT EXISTS donat;
            CREATE TABLE IF NOT EXISTS donat.engine_migration_history (
                version BIGINT PRIMARY KEY,
                name TEXT NOT NULL,
                applied_on TIMESTAMPTZ NOT NULL DEFAULT now()
            );
            ",
        )
        .await?;
    Ok(())
}

/// What the set's history records, read without changing anything: its own
/// table, and — for a database migrated before the engine kept its own
/// history — the rows of `refinery_schema_history` that belong to the set.
async fn applied_migrations(
    client: &tokio_postgres::Client,
    set: MigrationSet,
) -> Result<HashMap<i64, String>> {
    let mut applied = HashMap::new();
    let engine_table: bool = client
        .query_one(
            "SELECT to_regclass('donat.engine_migration_history') IS NOT NULL",
            &[],
        )
        .await?
        .get(0);
    let shared_table: bool = client
        .query_one(
            "SELECT to_regclass('public.refinery_schema_history') IS NOT NULL",
            &[],
        )
        .await?
        .get(0);
    if set == MigrationSet::Engine && engine_table {
        for row in client
            .query(
                "SELECT version, name FROM donat.engine_migration_history",
                &[],
            )
            .await?
        {
            applied.insert(row.get::<_, i64>(0), row.get::<_, String>(1));
        }
    }
    if shared_table {
        for row in client
            .query("SELECT version, name FROM refinery_schema_history", &[])
            .await?
        {
            let (version, name): (i64, String) = (row.get(0), row.get(1));
            let engine = is_engine_migration(version, &name);
            if engine == (set == MigrationSet::Engine) {
                applied.entry(version).or_insert(name);
            }
        }
    }
    Ok(applied)
}

/// Below this a version is a legacy hand-numbered sequence rather than a
/// timestamp. The smallest timestamp form in use — epoch milliseconds — is
/// already thirteen digits, so nothing that means "a moment in time" lands
/// anywhere near a counter.
const LEGACY_SEQUENTIAL_VERSION_CEILING: i64 = 1_000_000;

/// Carry a history written under sequential versions onto the timestamp
/// versions the same migrations now carry.
///
/// A migration's identity is the change it made, not the number someone typed
/// in front of it. Renumbering the files would otherwise make every already
/// applied migration look new, and the next deploy would try to create tables
/// that exist. The join is the migration name, which is what survives the
/// rename.
///
/// This only ever moves a row from a legacy counter onto a timestamp, and only
/// when exactly one migration on each side carries that name; anything
/// ambiguous is left alone for the version check to report. An application's
/// history only: the engine's migrations have always been timestamped.
fn timestamp_moves(
    migrations: &[SqlMigration],
    applied: &HashMap<i64, String>,
) -> Vec<(i64, i64, String)> {
    let mut moves = Vec::new();
    for migration in migrations {
        if migration.version < LEGACY_SEQUENTIAL_VERSION_CEILING
            || applied.contains_key(&migration.version)
        {
            continue;
        }
        if migrations
            .iter()
            .filter(|other| other.name == migration.name)
            .count()
            != 1
        {
            continue;
        }
        let mut legacy = applied
            .iter()
            .filter(|(version, name)| {
                **version < LEGACY_SEQUENTIAL_VERSION_CEILING && *name == &migration.name
            })
            .map(|(version, _)| *version);
        let (Some(from), None) = (legacy.next(), legacy.next()) else {
            continue;
        };
        moves.push((from, migration.version, migration.name.clone()));
    }
    moves
}

async fn renumber(client: &mut tokio_postgres::Client, moves: &[(i64, i64, String)]) -> Result<()> {
    let tx = client.transaction().await?;
    for (from, to, name) in moves {
        tx.execute(
            "UPDATE refinery_schema_history SET version = $1 WHERE version = $2",
            &[to, from],
        )
        .await
        .with_context(|| format!("renumbering applied migration {name}"))?;
    }
    tx.commit().await?;
    tracing::warn!(
        renumbered = moves.len(),
        "carried applied migrations from sequential versions onto their timestamp versions"
    );
    Ok(())
}

fn adopt_existing_schema_enabled() -> bool {
    std::env::var("DONAT_ADOPT_EXISTING_SCHEMA")
        .map(|value| matches!(value.as_str(), "1" | "true" | "TRUE" | "yes" | "YES"))
        .unwrap_or(false)
}

async fn existing_user_schema(client: &tokio_postgres::Client) -> Result<bool> {
    let count: i64 = client
        .query_one(
            "
            SELECT count(*)
            FROM pg_class c
            JOIN pg_namespace n ON n.oid = c.relnamespace
            WHERE c.relkind IN ('r', 'p', 'v', 'm', 'f')
              AND n.nspname NOT IN ('pg_catalog', 'information_schema')
              -- The engine's own schemas: what its migrations made is not an
              -- application's existing schema to adopt.
              AND n.nspname NOT LIKE 'donat%'
              AND NOT (n.nspname = 'public' AND c.relname = 'refinery_schema_history')
            ",
            &[],
        )
        .await?
        .get(0);
    Ok(count > 0)
}

async fn adopt_existing_migrations(
    client: &mut tokio_postgres::Client,
    migrations: &[SqlMigration],
) -> Result<()> {
    let tx = client.transaction().await?;
    for migration in migrations {
        tx.execute(
            "INSERT INTO refinery_schema_history (version, name, applied_on) VALUES ($1, $2, now()) ON CONFLICT (version) DO NOTHING",
            &[&migration.version, &migration.name],
        )
        .await
        .with_context(|| format!("recording adopted migration {}", migration.path.display()))?;
    }
    tx.commit().await?;
    tracing::warn!(
        count = migrations.len(),
        "adopted existing database schema into migration history"
    );
    Ok(())
}

/// Load metadata + introspect the database and report inconsistencies.
/// Returns the list of human-readable inconsistencies (empty = consistent).
pub async fn check_consistency(database_url: &str, metadata_dir: &Path) -> Result<Vec<String>> {
    crate::validate::check_consistency(database_url, metadata_dir).await
}

/// How long one migration may wait for a lock before it is refused.
///
/// An `ALTER TABLE` queued behind one long read takes an `ACCESS EXCLUSIVE`
/// lock request that blocks every query arriving after it — on a serving
/// table, for as long as the read lasts, and the chart's Job deadline is
/// measured in minutes. Bounding the wait turns that into a refusal the
/// operator reruns, which is what a migration is for. `0` keeps Postgres'
/// default of waiting without limit.
pub const LOCK_TIMEOUT_VARIABLE: &str = "DONAT_MIGRATE_LOCK_TIMEOUT_SECONDS";
const DEFAULT_LOCK_TIMEOUT_SECONDS: u64 = 5;

/// The statement that bounds the wait inside each migration's transaction,
/// or `None` when the deployment asked for no bound. `SET LOCAL`, so the
/// setting ends with the transaction and never reaches the next one.
fn lock_timeout_setting(raw: Option<&str>) -> Result<Option<String>, String> {
    let seconds = match raw.map(str::trim) {
        None | Some("") => DEFAULT_LOCK_TIMEOUT_SECONDS,
        Some(value) => value.parse::<u64>().map_err(|_| {
            format!(
                "{LOCK_TIMEOUT_VARIABLE}={value:?} is not a whole number of seconds \
                 (0 waits without limit)"
            )
        })?,
    };
    // Postgres keeps the setting in milliseconds, in a 32-bit integer.
    const MAX_SECONDS: u64 = 2_147_483;
    if seconds > MAX_SECONDS {
        return Err(format!(
            "{LOCK_TIMEOUT_VARIABLE}={seconds} is more than Postgres can wait ({MAX_SECONDS} seconds); \
             0 waits without limit"
        ));
    }
    Ok((seconds > 0).then(|| format!("SET LOCAL lock_timeout = '{seconds}s'")))
}

#[cfg(test)]
mod lock_timeout_tests {
    use super::*;

    #[test]
    fn a_migration_waits_five_seconds_for_a_lock_unless_told_otherwise() {
        assert_eq!(
            lock_timeout_setting(None).unwrap().as_deref(),
            Some("SET LOCAL lock_timeout = '5s'")
        );
        assert_eq!(
            lock_timeout_setting(Some(" 30 ")).unwrap().as_deref(),
            Some("SET LOCAL lock_timeout = '30s'")
        );
        assert_eq!(lock_timeout_setting(Some("0")).unwrap(), None);
    }

    #[test]
    fn a_wait_that_is_not_a_number_of_seconds_is_refused() {
        let error = lock_timeout_setting(Some("5s")).unwrap_err();
        assert!(error.contains(LOCK_TIMEOUT_VARIABLE), "{error}");
        assert!(lock_timeout_setting(Some("-1")).is_err());
        assert!(lock_timeout_setting(Some("2147484")).is_err());
        assert!(lock_timeout_setting(Some("2147483")).is_ok());
    }
}
