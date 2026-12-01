//! Discover `*_test.yaml` files under a metadata directory and run them, one
//! stand per test case.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow};
use serde_json::Value as Json;

use crate::config::AppTestConfig;
use crate::fixture::load_fixture;
use crate::matching::{app_response_matches, strip_mcp_content, subset_matches};
use std::collections::BTreeMap;

use crate::model::{
    Actor, Await, Calls, Delivery, GraphqlStep, ProviderAnswer, SqlStep, Step, TestCase, TestFile,
    bind_captured, http_capture, substitute, substitute_http_step,
};
use crate::provider_stub::ScriptedResponse;
use crate::stand::{Stand, StandConfig};

pub const TEST_FILE_SUFFIX: &str = "_test.yaml";

/// The machine's side of a run; the application's side is `AppTestConfig`.
#[derive(Debug, Clone)]
pub struct RunConfig {
    pub engine_binary: PathBuf,
    pub engine_migrations_dir: PathBuf,
    pub admin_database_url: String,
    pub log_dir: PathBuf,
    /// Run only test cases whose `<file>::<name>` contains this.
    pub filter: Option<String>,
    /// Cases run at once; `None` means one per core.
    pub jobs: Option<usize>,
}

#[derive(Debug)]
pub struct CaseReport {
    pub file: PathBuf,
    pub name: String,
    pub elapsed: Duration,
    pub outcome: Outcome,
}

#[derive(Debug)]
pub enum Outcome {
    Ok,
    Failed(String),
}

#[derive(Debug, Default)]
pub struct Report {
    pub cases: Vec<CaseReport>,
}

impl Report {
    pub fn failed(&self) -> usize {
        self.cases
            .iter()
            .filter(|c| matches!(c.outcome, Outcome::Failed(_)))
            .count()
    }

    pub fn passed(&self) -> usize {
        self.cases.len() - self.failed()
    }

    /// One line per case, then a summary, in the shape `cargo test` prints.
    pub fn write(&self, out: &mut impl std::io::Write, relative_to: &Path) -> std::io::Result<()> {
        for case in &self.cases {
            let file = case
                .file
                .strip_prefix(relative_to)
                .unwrap_or(&case.file)
                .display();
            match &case.outcome {
                Outcome::Ok => writeln!(
                    out,
                    "test {file}::{} ... ok ({:.1}s)",
                    case.name,
                    case.elapsed.as_secs_f64()
                )?,
                Outcome::Failed(reason) => {
                    writeln!(out, "test {file}::{} ... FAILED ({reason})", case.name)?
                }
            }
        }
        writeln!(
            out,
            "\ntest result: {}. {} passed; {} failed",
            if self.failed() == 0 { "ok" } else { "FAILED" },
            self.passed(),
            self.failed()
        )
    }
}

impl Report {
    /// JUnit XML, one `<testsuite>` per file, for CI annotations.
    pub fn write_junit(
        &self,
        out: &mut impl std::io::Write,
        relative_to: &Path,
    ) -> std::io::Result<()> {
        fn escape(s: &str) -> String {
            s.replace('&', "&amp;")
                .replace('<', "&lt;")
                .replace('>', "&gt;")
                .replace('"', "&quot;")
        }
        writeln!(out, r#"<?xml version="1.0" encoding="UTF-8"?>"#)?;
        writeln!(
            out,
            r#"<testsuites tests="{}" failures="{}">"#,
            self.cases.len(),
            self.failed()
        )?;
        let mut by_file: Vec<(&Path, Vec<&CaseReport>)> = Vec::new();
        for case in &self.cases {
            match by_file.iter_mut().find(|(f, _)| *f == case.file.as_path()) {
                Some((_, cases)) => cases.push(case),
                None => by_file.push((case.file.as_path(), vec![case])),
            }
        }
        for (file, cases) in by_file {
            let name = file
                .strip_prefix(relative_to)
                .unwrap_or(file)
                .display()
                .to_string();
            let failures = cases
                .iter()
                .filter(|c| matches!(c.outcome, Outcome::Failed(_)))
                .count();
            writeln!(
                out,
                r#"  <testsuite name="{}" tests="{}" failures="{failures}">"#,
                escape(&name),
                cases.len()
            )?;
            for case in cases {
                write!(
                    out,
                    r#"    <testcase classname="{}" name="{}" time="{:.3}""#,
                    escape(&name),
                    escape(&case.name),
                    case.elapsed.as_secs_f64()
                )?;
                match &case.outcome {
                    Outcome::Ok => writeln!(out, "/>")?,
                    Outcome::Failed(reason) => writeln!(
                        out,
                        ">\n      <failure message=\"{}\"/>\n    </testcase>",
                        escape(reason)
                    )?,
                }
            }
            writeln!(out, "  </testsuite>")?;
        }
        writeln!(out, "</testsuites>")
    }
}

/// Every `*_test.yaml` under `metadata_dir`, sorted.
pub fn discover(metadata_dir: &Path) -> Result<Vec<PathBuf>> {
    let mut found = Vec::new();
    walk(metadata_dir, &mut found)?;
    found.sort();
    Ok(found)
}

fn walk(dir: &Path, found: &mut Vec<PathBuf>) -> Result<()> {
    for entry in std::fs::read_dir(dir).with_context(|| format!("reading {}", dir.display()))? {
        let path = entry?.path();
        if path.is_dir() {
            walk(&path, found)?;
        } else if path
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| n.ends_with(TEST_FILE_SUFFIX))
        {
            found.push(path);
        }
    }
    Ok(())
}

pub fn load_test_file(path: &Path) -> Result<TestFile> {
    let json = load_fixture(path)?;
    serde_json::from_value(json).with_context(|| format!("parsing {}", path.display()))
}

/// Run every test file under the application's metadata directory. Every
/// case is its own stand, so cases run in parallel across files and within
/// them, `jobs` at a time; the report keeps discovery order.
pub fn run_all(app: &AppTestConfig, run: &RunConfig) -> Result<Report> {
    // A package's tests beside its metadata run against the composition that
    // extends it, base first: what it promises must still hold on top.
    let mut files = Vec::new();
    // A base may contain the application (an overlay nested in its base's
    // directory): those files are the application's, found below, once.
    let own = app
        .metadata
        .canonicalize()
        .unwrap_or_else(|_| app.metadata.clone());
    for base in app.bases.iter().filter(|_| app.base_tests) {
        files.extend(discover(&base.metadata)?.into_iter().filter(|file| {
            !file
                .canonicalize()
                .unwrap_or_else(|_| file.clone())
                .starts_with(&own)
        }));
    }
    // A base vendored inside the application's own directory is a base, not
    // the application: its tests run (or not) with the bases, once.
    let bases: Vec<PathBuf> = app
        .bases
        .iter()
        .map(|base| {
            base.metadata
                .canonicalize()
                .unwrap_or_else(|_| base.metadata.clone())
        })
        .collect();
    files.extend(discover(&app.metadata)?.into_iter().filter(|file| {
        let file = file.canonicalize().unwrap_or_else(|_| file.clone());
        !bases
            .iter()
            .any(|base| file.starts_with(base) && !own.starts_with(base))
    }));
    files.dedup();
    let mut jobs = Vec::new();
    let mut report = Report::default();
    let mut parsed_files = Vec::new();
    for file in &files {
        match load_test_file(file) {
            Ok(parsed) => parsed_files.push((file.clone(), parsed)),
            // A file that does not load fails as one case of its own; the
            // other files' outcomes are still reported.
            Err(error) => report.cases.push(CaseReport {
                file: file.clone(),
                name: "(file)".to_string(),
                elapsed: Duration::ZERO,
                outcome: Outcome::Failed(format!("{error:#}")),
            }),
        }
    }
    for (file, parsed) in &parsed_files {
        for case in &parsed.tests {
            jobs.push(Job {
                file,
                vars: &parsed.vars,
                case,
            });
        }
    }
    report.cases.extend(run_jobs(app, run, jobs));
    report.cases.sort_by_key(|c| {
        files
            .iter()
            .position(|f| f == &c.file)
            .unwrap_or(usize::MAX)
    });
    Ok(report)
}

/// Run one test file, its cases in parallel.
pub fn run_file(app: &AppTestConfig, run: &RunConfig, file: &Path) -> Result<Report> {
    let parsed = load_test_file(file)?;
    let jobs = parsed
        .tests
        .iter()
        .map(|case| Job {
            file,
            vars: &parsed.vars,
            case,
        })
        .collect();
    Ok(Report {
        cases: run_jobs(app, run, jobs),
    })
}

struct Job<'a> {
    file: &'a Path,
    vars: &'a BTreeMap<String, Json>,
    case: &'a TestCase,
}

/// `jobs` at a time — `RunConfig::jobs`, else the core count — each on a
/// plain thread: a stand is a child process and blocking clients, not
/// anything a runtime needs to schedule. Results come back in job order.
fn run_jobs(app: &AppTestConfig, run: &RunConfig, jobs: Vec<Job<'_>>) -> Vec<CaseReport> {
    let jobs: Vec<Job<'_>> = jobs
        .into_iter()
        .filter(|job| {
            run.filter.as_ref().is_none_or(|filter| {
                format!("{}::{}", job.file.display(), job.case.name).contains(filter.as_str())
            })
        })
        .collect();
    let workers = run
        .jobs
        .or_else(|| std::thread::available_parallelism().ok().map(|n| n.get()))
        .unwrap_or(1)
        .clamp(1, jobs.len().max(1));
    let next = std::sync::atomic::AtomicUsize::new(0);
    let results = std::sync::Mutex::new(Vec::with_capacity(jobs.len()));
    std::thread::scope(|scope| {
        for _ in 0..workers {
            scope.spawn(|| {
                // One provider stub and one auth hook per worker, kept across
                // its cases. The stub prefers a port from a fixed pool so its
                // URL — which the deployed revisions bind to — is stable, and
                // every case of this worker shares one template database.
                let providers = crate::provider_stub::spawn_preferring(preferred_stub_ports());
                let auth = crate::auth_hook::spawn();
                loop {
                    let index = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    let Some(job) = jobs.get(index) else { break };
                    providers.reset();
                    let started = Instant::now();
                    let outcome = match run_case(
                        app,
                        run,
                        job.file,
                        job.vars,
                        job.case,
                        providers.clone(),
                        auth.clone(),
                    ) {
                        Ok(()) => Outcome::Ok,
                        Err(error) => Outcome::Failed(format!("{error:#}")),
                    };
                    let report = CaseReport {
                        file: job.file.to_path_buf(),
                        name: job.case.name.clone(),
                        elapsed: started.elapsed(),
                        outcome,
                    };
                    results
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner)
                        .push((index, report));
                }
            });
        }
    });
    let mut results = results
        .into_inner()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    results.sort_by_key(|(index, _)| *index);
    results.into_iter().map(|(_, report)| report).collect()
}

/// The pool the per-worker stubs draw their stable ports from. Falling back
/// to an ephemeral port only costs template reuse, never correctness.
fn preferred_stub_ports() -> impl Iterator<Item = u16> {
    static NEXT: std::sync::atomic::AtomicU16 = std::sync::atomic::AtomicU16::new(0);
    let start = NEXT.fetch_add(4, std::sync::atomic::Ordering::Relaxed);
    (start..start + 4).map(|offset| 19730 + (offset % 64))
}

fn run_case(
    app: &AppTestConfig,
    run: &RunConfig,
    file: &Path,
    vars: &BTreeMap<String, Json>,
    case: &TestCase,
    providers: crate::provider_stub::ProviderStub,
    auth: crate::auth_hook::AuthHook,
) -> Result<()> {
    let stem = file
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("test")
        .trim_end_matches(TEST_FILE_SUFFIX);
    let config = StandConfig {
        name: stem.to_string(),
        engine_binary: run.engine_binary.clone(),
        engine_migrations_dir: run.engine_migrations_dir.clone(),
        // Each directory once, in order: two bases (or a base and the
        // application) may share one, and its files are applied raw.
        app_migrations_dirs: {
            let mut seen = Vec::new();
            app.bases
                .iter()
                .filter_map(|base| base.migrations.clone())
                .chain(app.migrations.clone())
                .filter(|dir| {
                    let key = dir.canonicalize().unwrap_or_else(|_| dir.clone());
                    let fresh = !seen.contains(&key);
                    seen.push(key);
                    fresh
                })
                .collect()
        },
        metadata_dir: app.metadata.clone(),
        base_metadata_dirs: app.bases.iter().map(|base| base.metadata.clone()).collect(),
        source: app.source.clone(),
        admin_database_url: run.admin_database_url.clone(),
        log_dir: run.log_dir.clone(),
        // The bases' environment underneath the application's own: a base's
        // tests need what its `donat.test.yaml` gave it, and the overlay
        // decides where both say something.
        env: {
            let mut env = std::collections::BTreeMap::new();
            for base in &app.bases {
                env.extend(base.engine_env.clone());
            }
            env.extend(app.engine_env.clone());
            env.into_iter().collect()
        },
    };
    let stand = Stand::boot_with(&config, providers, auth).context("booting the stand")?;
    let mut cx = CaseContext {
        stand,
        env: config.env.iter().cloned().collect(),
        source: app.source.clone(),
        actor: None,
        vars: vars.clone(),
    };
    cx.run_steps(&case.steps, "step")
}

const AWAIT_DEADLINE: Duration = Duration::from_secs(60);
const AWAIT_POLL: Duration = Duration::from_millis(50);

struct CaseContext {
    stand: Stand,
    /// The engine's environment as `donat.test.yaml` gives it, for a step
    /// that signs as a provider with the secret the engine verifies with.
    env: BTreeMap<String, String>,
    source: String,
    actor: Option<Actor>,
    vars: BTreeMap<String, Json>,
}

impl CaseContext {
    fn run_steps(&mut self, steps: &[Json], label: &str) -> Result<()> {
        for (index, raw) in steps.iter().enumerate() {
            let kind = Step::kind_of(raw);
            self.run_step(raw).with_context(|| {
                format!(
                    "{label} {} {kind}; engine log: {}",
                    index + 1,
                    self.stand.log_path().display()
                )
            })?;
        }
        Ok(())
    }

    fn run_step(&mut self, raw: &Json) -> Result<()> {
        // A `for` binds its item before its steps are substituted, so the
        // wrapper itself is parsed raw.
        if raw.get("for").is_some() {
            let Step::For { items, steps } = Step::parse(raw.clone())? else {
                unreachable!("a step with `for` parses as For");
            };
            let previous = self.vars.remove("item");
            for (index, item) in items.into_iter().enumerate() {
                self.vars.insert("item".to_string(), item.clone());
                self.run_steps(&steps, &format!("item {} ({item}) step", index + 1))?;
            }
            self.vars.remove("item");
            if let Some(previous) = previous {
                self.vars.insert("item".to_string(), previous);
            }
            return Ok(());
        }
        // A step's `description` is words for the reader, never substituted:
        // `${x}` in it is not a reference to a value.
        let mut raw = raw.clone();
        if let Some(map) = raw.as_object_mut()
            && map.get("description").is_some_and(Json::is_string)
        {
            map.remove("description");
        }
        let raw = &raw;
        // An HTTP step may capture a value the engine chooses and match it
        // in its own response, so those references wait for the response.
        let substituted = if raw.get("url").is_some() {
            substitute_http_step(raw, &self.vars)?
        } else {
            substitute(raw, &self.vars)?
        };
        let step = Step::parse(substituted)?;
        match step {
            Step::For { .. } => unreachable!("handled above"),
            Step::Http(conf) => self.http(&conf),
            Step::Sql(sql) => self.sql(&sql),
            Step::As(step) => {
                self.actor = Some(step.actor);
                Ok(())
            }
            Step::Graphql(step) => self.graphql(&step),
            Step::Providers(answers) => {
                self.providers(answers);
                Ok(())
            }
            Step::Await(step) => match &step.what {
                Await::Terminal {
                    terminal,
                    expect,
                    capture,
                } => self.await_terminal(terminal, expect.as_ref(), capture),
                Await::Row { row, capture } => self.await_row(row, capture),
                Await::Failed { failed, expect } => self.await_failed(failed, expect.as_ref()),
                Await::Receptive { receptive, state } => self.await_receptive(receptive, state),
                Await::Held { held, count } => {
                    if self
                        .stand
                        .providers()
                        .await_held(held, *count, AWAIT_DEADLINE)
                    {
                        Ok(())
                    } else {
                        let mut client = self.stand.pg()?;
                        Err(anyhow!(
                            "fewer than {count} request(s) to {held} were held: {}",
                            process_diagnostics(&mut client, &self.source)
                        ))
                    }
                }
            },
            Step::Hold(path) => {
                self.stand.providers().hold(&path);
                Ok(())
            }
            Step::Release(path) => {
                self.stand.providers().release(&path);
                Ok(())
            }
            Step::Calls(step) => self.calls(&step.calls),
            Step::Deliver(step) => self.deliver(&step.deliver, step.status.unwrap_or(204)),
        }
    }

    fn deliver(&mut self, delivery: &Delivery, expected: u16) -> Result<()> {
        let secret = self.env.get(&delivery.secret_env).ok_or_else(|| {
            anyhow!(
                "deliver: `{}` is not in donat.test.yaml's engine_env, so there is no secret to sign with",
                delivery.secret_env
            )
        })?;
        let body = serde_json::to_vec(&delivery.body)?;
        let signature = match delivery.signed.as_str() {
            "stripe" => stripe_signature(secret, now_seconds(), &body),
            other => {
                return Err(anyhow!(
                    "deliver: `signed: {other}` is not a scheme this runner signs; use `stripe`"
                ));
            }
        };
        let url = format!("/v1/connectors/{}/webhooks", delivery.connector);
        let headers = vec![
            ("Content-Type".to_string(), "application/json".to_string()),
            ("Stripe-Signature".to_string(), signature),
        ];
        let (code, resp) = self.stand.request_raw("POST", &url, &headers, body)?;
        if code != expected {
            return Err(anyhow!(
                "deliver to {url}: status {code}, expected {expected}\nresponse:\n{}",
                pretty(&resp)
            ));
        }
        Ok(())
    }

    fn capture(
        &mut self,
        names: &BTreeMap<String, String>,
        value: &Json,
        what: &str,
    ) -> Result<()> {
        for (name, pointer) in names {
            let found = value.pointer(pointer).ok_or_else(|| {
                anyhow!(
                    "capture `{name}`: no value at {pointer} in {what}:\n{}",
                    pretty(value)
                )
            })?;
            self.vars.insert(name.clone(), found.clone());
        }
        Ok(())
    }

    fn sql(&mut self, step: &SqlStep) -> Result<()> {
        let mut client = self.stand.pg()?;
        if step.expect.is_some() && step.error.is_some() {
            return Err(anyhow!(
                "a sql step has either `expect` or `error`, not both"
            ));
        }
        if let Some(class) = step.error {
            return match client.batch_execute(&step.sql) {
                Ok(()) => Err(anyhow!(
                    "expected {class:?}, but the statement succeeded:\n{}",
                    step.sql
                )),
                Err(error) => {
                    let got = error.code().map(|c| c.code().to_string());
                    if got.as_deref() == Some(class.sqlstate()) {
                        Ok(())
                    } else {
                        Err(anyhow!(
                            "expected {class:?} (SQLSTATE {}), got {}: {}",
                            class.sqlstate(),
                            got.as_deref().unwrap_or("no SQLSTATE"),
                            describe_pg_error(&error)
                        ))
                    }
                }
            };
        }
        if step.expect.is_none() && step.capture.is_empty() {
            client
                .batch_execute(&step.sql)
                .with_context(|| format!("executing:\n{}", step.sql))?;
            return Ok(());
        }
        // Postgres renders each row as JSON, so a test compares values the
        // way the API would show them rather than through a type mapping here.
        // A CTE, not a subquery: `INSERT ... RETURNING` is a valid statement
        // to capture from, and only a CTE admits it.
        let wrapped = format!(
            "WITH donat_test_row AS ({}) SELECT to_jsonb(donat_test_row) FROM donat_test_row",
            step.sql.trim().trim_end_matches(';')
        );
        let rows = client
            .query(&wrapped, &[])
            .with_context(|| format!("executing:\n{}", step.sql))?
            .into_iter()
            .map(|row| row.get::<_, Json>(0))
            .collect::<Vec<_>>();
        let actual = Json::Array(rows);
        if let Some(expected) = &step.expect
            && !subset_matches(&Json::Array(expected.clone()), &actual)
        {
            return Err(anyhow!(
                "rows mismatch for:\n{}\nexpected:\n{}\nactual:\n{}",
                step.sql,
                pretty(&Json::Array(expected.clone())),
                pretty(&actual)
            ));
        }
        if !step.capture.is_empty() {
            let first = actual
                .get(0)
                .ok_or_else(|| {
                    anyhow!("capture from a query that returned no rows:\n{}", step.sql)
                })?
                .clone();
            let pointers = step
                .capture
                .iter()
                .map(|(name, column)| (name.clone(), format!("/{column}")))
                .collect();
            self.capture(&pointers, &first, "the first row")?;
        }
        Ok(())
    }

    fn actor_headers(&self) -> Vec<(String, String)> {
        let mut headers = Vec::new();
        if let Some(actor) = &self.actor {
            headers.push(("X-Donat-Role".to_string(), actor.role.clone()));
            if let Some(user) = &actor.user {
                headers.push(("X-Donat-User-Id".to_string(), user.clone()));
            }
        }
        headers
    }

    fn graphql(&mut self, step: &GraphqlStep) -> Result<()> {
        let mut body = serde_json::Map::new();
        body.insert("query".into(), Json::String(step.graphql.clone()));
        if let Some(variables) = &step.variables {
            body.insert("variables".into(), variables.clone());
        }
        let body = Json::Object(body);
        let (code, resp) =
            self.stand
                .request("POST", "/v1/graphql", &self.actor_headers(), Some(&body))?;
        if code != 200 {
            return Err(anyhow!(
                "status {code} for:\n{}\nresponse:\n{}",
                step.graphql,
                pretty(&resp)
            ));
        }
        match &step.expect {
            Some(expect) => {
                if !subset_matches(expect, &resp) {
                    return Err(anyhow!(
                        "response mismatch for:\n{}\nexpected:\n{}\nactual:\n{}",
                        step.graphql,
                        pretty(expect),
                        pretty(&resp)
                    ));
                }
            }
            None => {
                if resp.get("errors").is_some() {
                    return Err(anyhow!(
                        "errors for:\n{}\nresponse:\n{}",
                        step.graphql,
                        pretty(&resp)
                    ));
                }
            }
        }
        self.capture(&step.capture, &resp, "the response")
    }

    fn providers(&mut self, answers: BTreeMap<String, ProviderAnswer>) {
        let stub = self.stand.providers();
        for (path, answer) in answers {
            match answer {
                ProviderAnswer::Default(body) => {
                    stub.set_default(&path, ScriptedResponse::ok(body))
                }
                ProviderAnswer::Queue(queue) => stub.script(
                    &path,
                    queue
                        .into_iter()
                        .map(|a| ScriptedResponse {
                            status: a.status,
                            body: a.body,
                        })
                        .collect(),
                ),
            }
        }
    }

    fn await_row(&mut self, table: &str, capture: &BTreeMap<String, String>) -> Result<()> {
        let mut client = self.stand.pg()?;
        let deadline = Instant::now() + AWAIT_DEADLINE;
        let sql = format!("SELECT to_jsonb(donat_test_row) FROM {table} donat_test_row LIMIT 1");
        let row = loop {
            if let Some(row) = client
                .query_opt(&sql, &[])
                .with_context(|| format!("polling {table}"))?
            {
                break row.get::<_, Json>(0);
            }
            if Instant::now() >= deadline {
                return Err(anyhow!(
                    "{table} never received a row: {}",
                    process_diagnostics(&mut client, &self.source)
                ));
            }
            std::thread::sleep(AWAIT_POLL);
        };
        let pointers = capture
            .iter()
            .map(|(name, column)| (name.clone(), format!("/{column}")))
            .collect();
        self.capture(&pointers, &row, &format!("the first {table} row"))
    }

    fn await_failed(&mut self, process: &str, expect: Option<&Json>) -> Result<()> {
        let mut client = self.stand.pg()?;
        let deadline = Instant::now() + AWAIT_DEADLINE;
        let failure = loop {
            let row = client
                .query_opt(
                    "SELECT status, failure_json
                     FROM donat.process_instances
                     WHERE source_name = $1 AND process_name = $2",
                    &[&self.source, &process],
                )
                .context("polling donat.process_instances")?;
            if let Some(row) = row {
                let status: String = row.get(0);
                if status == "failed" {
                    break row.get::<_, Option<Json>>(1).unwrap_or(Json::Null);
                }
                if status != "running" {
                    return Err(anyhow!(
                        "process '{process}' ended with status {status}, expected failed: {}",
                        process_diagnostics(&mut client, &self.source)
                    ));
                }
            }
            if Instant::now() >= deadline {
                return Err(anyhow!(
                    "process '{process}' never failed: {}",
                    process_diagnostics(&mut client, &self.source)
                ));
            }
            std::thread::sleep(AWAIT_POLL);
        };
        if let Some(expect) = expect
            && !subset_matches(expect, &failure)
        {
            return Err(anyhow!(
                "failure of '{process}' mismatch\nexpected:\n{}\nactual:\n{}",
                pretty(expect),
                pretty(&failure)
            ));
        }
        Ok(())
    }

    fn await_receptive(&mut self, process: &str, state: &str) -> Result<()> {
        let mut client = self.stand.pg()?;
        let deadline = Instant::now() + AWAIT_DEADLINE;
        loop {
            let receptive: bool = client
                .query_one(
                    "SELECT EXISTS (
                         SELECT 1
                         FROM donat.process_events event
                         JOIN donat.process_instances instance
                           ON instance.source_name = event.source_name
                          AND instance.id = event.instance_id
                         WHERE event.source_name = $1
                           AND event.kind = 'timer'
                           AND event.status = 'pending'
                           AND event.payload_json ->> 'wait_state' = $3
                           AND instance.process_name = $2
                           AND instance.current_state = $3
                     )",
                    &[&self.source, &process, &state],
                )
                .context("polling donat.process_events")?
                .get(0);
            if receptive {
                return Ok(());
            }
            if Instant::now() >= deadline {
                return Err(anyhow!(
                    "process '{process}' never became receptive in '{state}': {}",
                    process_diagnostics(&mut client, &self.source)
                ));
            }
            std::thread::sleep(AWAIT_POLL);
        }
    }

    /// Waits until no instance of `process` is running and, with `expect`,
    /// until one of them has ended with an output it matches — an instance
    /// that starts late, from an event still on its way, is waited for. Every
    /// instance must have ended in the terminal state; `capture` reads the
    /// newest matching output. A process the case started more than once — a
    /// record changed twice — is awaited as a whole, not by guessing which
    /// instance is meant.
    fn await_terminal(
        &mut self,
        process: &str,
        expect: Option<&Json>,
        capture: &BTreeMap<String, String>,
    ) -> Result<()> {
        let mut client = self.stand.pg()?;
        let deadline = Instant::now() + AWAIT_DEADLINE;
        let output = loop {
            let rows = client
                .query(
                    "SELECT status, terminal_output_json
                     FROM donat.process_instances
                     WHERE source_name = $1 AND process_name = $2
                     ORDER BY created_at DESC, id DESC",
                    &[&self.source, &process],
                )
                .context("polling donat.process_instances")?;
            let ended =
                !rows.is_empty() && rows.iter().all(|row| row.get::<_, String>(0) != "running");
            if ended {
                if let Some(row) = rows
                    .iter()
                    .find(|row| row.get::<_, String>(0) != "terminal")
                {
                    let status: String = row.get(0);
                    return Err(anyhow!(
                        "process '{process}' ended with status {status}: {}",
                        process_diagnostics(&mut client, &self.source)
                    ));
                }
                let outputs: Vec<Json> = rows
                    .iter()
                    .map(|row| row.get::<_, Option<Json>>(1).unwrap_or(Json::Null))
                    .collect();
                let matching = match expect {
                    None => outputs.first().cloned(),
                    Some(expect) => outputs
                        .iter()
                        .find(|output| subset_matches(expect, output))
                        .cloned(),
                };
                if let Some(output) = matching {
                    break output;
                }
                if Instant::now() >= deadline {
                    return Err(anyhow!(
                        "terminal output of '{process}' mismatch\nexpected:\n{}\nactual:\n{}",
                        expect.map(pretty).unwrap_or_default(),
                        outputs.iter().map(pretty).collect::<Vec<_>>().join("\n")
                    ));
                }
            } else if Instant::now() >= deadline {
                return Err(anyhow!(
                    "process '{process}' never reached a terminal state: {}",
                    process_diagnostics(&mut client, &self.source)
                ));
            }
            std::thread::sleep(AWAIT_POLL);
        };
        self.capture(capture, &output, "the terminal output")
    }

    fn calls(&mut self, calls: &Calls) -> Result<()> {
        let recorded = self.stand.providers().calls_for(&calls.path);
        if let Some(count) = calls.count
            && recorded.len() != count
        {
            return Err(anyhow!(
                "{} call(s) to {}, expected {count}",
                recorded.len(),
                calls.path
            ));
        }
        if calls.body.is_none() && calls.headers.is_empty() {
            return Ok(());
        }
        let call = recorded.get(calls.index).ok_or_else(|| {
            anyhow!(
                "no call #{} to {} ({} recorded)",
                calls.index,
                calls.path,
                recorded.len()
            )
        })?;
        if let Some(body) = &calls.body
            && !subset_matches(body, &call.body)
        {
            return Err(anyhow!(
                "call #{} to {}: body mismatch\nexpected:\n{}\nactual:\n{}",
                calls.index,
                calls.path,
                pretty(body),
                pretty(&call.body)
            ));
        }
        for (name, value) in &calls.headers {
            let got = call
                .header(name)
                .map_or(Json::Null, |v| Json::String(v.to_string()));
            if !subset_matches(&Json::String(value.clone()), &got) {
                return Err(anyhow!(
                    "call #{} to {}: header {name} is {got}, expected {value:?}",
                    calls.index,
                    calls.path
                ));
            }
        }
        Ok(())
    }

    /// The conformance `http_case`, returning instead of panicking.
    fn http(&mut self, conf: &Json) -> Result<()> {
        let url = conf
            .get("url")
            .and_then(Json::as_str)
            .ok_or_else(|| anyhow!("`url` must be a string"))?;
        let headers = conf_headers(conf);
        let exp_status = conf.get("status").and_then(Json::as_u64).unwrap_or(200) as u16;
        let method = conf.get("method").and_then(Json::as_str).unwrap_or("POST");
        let body = match method {
            "GET" => None,
            "POST" => Some(
                conf.get("query")
                    .or_else(|| conf.get("body"))
                    .cloned()
                    .unwrap_or(Json::Null),
            ),
            _ => conf.get("body").cloned(),
        };
        let mut headers = headers;
        if url == "/mcp" {
            let has_accept = headers
                .iter()
                .any(|(k, _)| k.eq_ignore_ascii_case("accept"));
            let has_protocol = headers
                .iter()
                .any(|(k, _)| k.eq_ignore_ascii_case("MCP-Protocol-Version"));
            if !has_accept {
                headers.push((
                    "Accept".into(),
                    "application/json, text/event-stream".into(),
                ));
            }
            let initialize = body
                .as_ref()
                .and_then(|b| b.get("method"))
                .and_then(Json::as_str)
                == Some("initialize");
            if !has_protocol && !initialize {
                headers.push(("MCP-Protocol-Version".into(), "2025-06-18".into()));
            }
        }
        let capture = http_capture(conf)?;
        let (code, resp) = self.stand.request(method, url, &headers, body.as_ref())?;
        if code != exp_status {
            return Err(anyhow!(
                "{method} {url}: status {code}, expected {exp_status}\nresponse:\n{}",
                pretty(&resp)
            ));
        }
        // Bound from the whole response, before MCP comparison drops
        // `content`; then every `${name}` this step captures is the value
        // the engine chose, and the rest is compared exactly.
        let mut bound = |exp: &Json| bind_captured(exp, &resp, &capture, &mut self.vars);
        let response = conf.get("response").map(&mut bound).transpose()?;
        let allowed = conf.get("allowed_responses").map(&mut bound).transpose()?;
        if conf.get("response").is_none() && conf.get("allowed_responses").is_none() {
            bound(&Json::Null)?;
        }
        let resp = if url == "/mcp" {
            strip_mcp_content(&resp)
        } else {
            resp
        };
        let query_text = conf
            .get("query")
            .and_then(|q| q.get("query"))
            .and_then(Json::as_str);
        let normalize = |exp: &Json| {
            if url == "/mcp" {
                strip_mcp_content(exp)
            } else {
                exp.clone()
            }
        };
        if let Some(allowed) = allowed.as_ref().and_then(Json::as_array) {
            let ok = allowed.iter().any(|a| {
                a.get("response")
                    .map(normalize)
                    .is_some_and(|exp| app_response_matches(&exp, &resp, query_text))
            });
            if !ok {
                return Err(anyhow!(
                    "{method} {url}: response matched none of allowed_responses\nactual:\n{}",
                    pretty(&resp)
                ));
            }
        } else if let Some(exp) = &response {
            let exp = normalize(exp);
            if !app_response_matches(&exp, &resp, query_text) {
                return Err(anyhow!(
                    "{method} {url}: response mismatch\nexpected:\n{}\nactual:\n{}",
                    pretty(&exp),
                    pretty(&resp)
                ));
            }
        }
        Ok(())
    }
}

/// `headers:` or the singular `header:` some upstream fixtures spell.
fn conf_headers(conf: &Json) -> Vec<(String, String)> {
    conf.get("headers")
        .or_else(|| conf.get("header"))
        .and_then(Json::as_object)
        .map(|h| {
            h.iter()
                .map(|(k, v)| {
                    let val = match v {
                        Json::String(s) => s.clone(),
                        other => other.to_string(),
                    };
                    (k.clone(), val)
                })
                .collect()
        })
        .unwrap_or_default()
}

/// Durable evidence for a process that did not finish the way a test
/// expects: instances, activity jobs, signals, fan-out items, stuck events.
fn process_diagnostics(client: &mut postgres::Client, source: &str) -> String {
    let mut report = String::new();
    let mut section = |label: &str, sql: &str| {
        if let Ok(rows) = client.query(sql, &[&source]) {
            for row in rows {
                report.push_str(label);
                for (i, column) in row.columns().iter().enumerate() {
                    let value: Option<String> = row.try_get(i).ok().flatten();
                    report.push_str(&format!(
                        " {}={}",
                        column.name(),
                        value.unwrap_or_else(|| "null".into())
                    ));
                }
                report.push_str("; ");
            }
        }
    };
    section(
        "instance",
        "SELECT process_name::text, status::text, current_state::text,
                terminal_output_json::text AS output
         FROM donat.process_instances WHERE source_name = $1 ORDER BY created_at",
    );
    section(
        "job",
        "SELECT status::text, attempts::text, last_error_json::text AS error
         FROM donat.process_activity_jobs WHERE source_name = $1 ORDER BY id",
    );
    section(
        "signal",
        "SELECT process_name::text, signal_name::text, status::text,
                correlation_json::text AS correlate
         FROM donat.process_signal_requests WHERE source_name = $1 ORDER BY id",
    );
    section(
        "fanout",
        "SELECT state_name::text, ordinal::text, status::text, failure_json::text AS failure
         FROM donat.process_fanout_items WHERE source_name = $1 ORDER BY state_name, ordinal",
    );
    section(
        "event",
        "SELECT kind::text, status::text, attempts::text,
                left(payload_json::text, 400) AS payload
         FROM donat.process_events WHERE source_name = $1 AND status <> 'consumed' ORDER BY id",
    );
    if report.is_empty() {
        "no durable process state recorded".into()
    } else {
        report
    }
}

/// `postgres::Error` displays as "db error"; the message is in the payload.
fn describe_pg_error(error: &postgres::Error) -> String {
    match error.as_db_error() {
        Some(db) => match db.detail() {
            Some(detail) => format!("{} ({detail})", db.message()),
            None => db.message().to_string(),
        },
        None => error.to_string(),
    }
}

fn pretty(v: &Json) -> String {
    serde_json::to_string_pretty(v).unwrap_or_else(|_| v.to_string())
}

fn now_seconds() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_secs())
        .unwrap_or_default()
}

/// `Stripe-Signature` as Stripe sends it: the timestamp, and HMAC-SHA256 of
/// `<timestamp>.<body>` under the endpoint's secret, in hex.
pub(crate) fn stripe_signature(secret: &str, timestamp: u64, body: &[u8]) -> String {
    let key = ring::hmac::Key::new(ring::hmac::HMAC_SHA256, secret.as_bytes());
    let mut signed = timestamp.to_string().into_bytes();
    signed.push(b'.');
    signed.extend_from_slice(body);
    let tag = ring::hmac::sign(&key, &signed);
    let hex: String = tag
        .as_ref()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    format!("t={timestamp},v1={hex}")
}

#[cfg(test)]
mod deliver_tests {
    use super::stripe_signature;

    #[test]
    fn a_stripe_signature_is_the_timestamp_and_an_hmac_of_it_with_the_body() {
        // The value is `openssl dgst -sha256 -hmac whsec_test` of
        // `1700000000.{"id":"evt_1"}`, fixed so a change of algorithm shows.
        let header = stripe_signature("whsec_test", 1_700_000_000, br#"{"id":"evt_1"}"#);
        assert_eq!(
            header,
            "t=1700000000,v1=c89214b5b5da833daed6f0b8c5bb6bd58cea9022bd80ccc78230f3942d632925"
        );
        assert_ne!(
            header,
            stripe_signature("whsec_other", 1_700_000_000, br#"{"id":"evt_1"}"#)
        );
    }
}
