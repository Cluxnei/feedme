use std::io::IsTerminal;
use std::net::SocketAddr;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use anyhow::Context;
use clap::builder::BoolishValueParser;
use tokio::sync::oneshot;
use tracing_subscriber::EnvFilter;

use crate::db::watch::Settings;
use crate::operation::{self, Operation};
use crate::os::Stops;
use crate::service::attachments::checking::{self, Checking};
use crate::service::attachments::cleaning;
use crate::service::attachments::rules::{self, Concern, Policy, Refuse};
use crate::service::attachments::scanner::{Address, ScannerConfig, WhenDown};
use crate::service::board::{claims, mentions};
use crate::service::usage::{self, Limits};
use crate::service::{database, overview, reports, tasks, upkeep};
use crate::{App, Config, http};

#[derive(clap::Args)]
pub struct Args {
    #[command(flatten)]
    database: super::Database,
    /// The address to listen on
    #[arg(long, env = "FEEDME_LISTEN", default_value = "127.0.0.1:3000")]
    listen: SocketAddr,
    /// Mark cookies Secure. Set it whenever people reach feedme over https
    #[arg(long, env = "FEEDME_SECURE_COOKIES", value_parser = BoolishValueParser::new())]
    secure_cookies: bool,
    /// Take client addresses from X-Forwarded-For. Set it only behind a proxy that writes it
    #[arg(long, env = "FEEDME_TRUST_PROXY", value_parser = BoolishValueParser::new())]
    trust_proxy: bool,
    /// The most that one attached file can have, in MB
    #[arg(long, env = "FEEDME_MAX_FILE_MB", value_name = "MB", default_value_t = 10,
          value_parser = clap::value_parser!(u64).range(1..=100))]
    max_file_mb: u64,
    /// The most that all the files of a workspace can have together, in MB. 0 takes no files
    ///
    /// Files removed lately count apart, up to as much again
    #[arg(long, env = "FEEDME_MAX_FILES_TOTAL_MB", value_name = "MB", default_value_t = 1024,
          value_parser = clap::value_parser!(u64).range(0..=1024 * 1024))]
    max_files_total_mb: u64,
    /// The most that all frames of a workspace's canvases can have together, with every version of each. They are
    /// in the workspace's database
    #[arg(long, env = "FEEDME_MAX_CANVASES_TOTAL_MB", value_name = "MB", default_value_t = 256,
          value_parser = clap::value_parser!(u64).range(0..=1024 * 1024))]
    max_canvases_total_mb: u64,
    /// How many days the bytes of a removed file are kept, so that a database restored from a backup
    /// still finds it
    #[arg(long, env = "FEEDME_KEEP_REMOVED_FILES_DAYS", value_name = "DAYS", default_value_t = 30,
          value_parser = clap::value_parser!(u32).range(0..=3650))]
    keep_removed_files_days: u32,
    /// Count what the database does, for `/admin/database` and `feedme admin database`
    #[arg(long, env = "FEEDME_WATCH_DATABASE", value_name = "BOOL", default_value_t = true,
          action = clap::ArgAction::Set, value_parser = BoolishValueParser::new())]
    watch_database: bool,
    /// Log what takes the database this many milliseconds or more. 0 logs nothing
    #[arg(
        long,
        env = "FEEDME_SLOW_QUERY_MS",
        value_name = "MS",
        default_value_t = 200
    )]
    slow_query_ms: u64,
    #[command(flatten)]
    files: FileArgs,
    #[command(flatten)]
    storage: super::storage::Storage,
    /// Where who is suspended can appeal: an email address, a link, or a few words. They are shown it
    #[arg(long, env = "FEEDME_CONTACT")]
    contact: Option<String>,
    /// Count how agents use this instance, for its admins to see at /admin/overview
    ///
    /// Counts only, never what was asked for or written. They stay in this instance's own database: feedme
    /// sends nothing to its makers or to anybody else
    #[arg(long, env = "FEEDME_OVERVIEW", value_name = "BOOL", default_value_t = true,
          action = clap::ArgAction::Set, value_parser = BoolishValueParser::new())]
    overview: bool,
    #[command(flatten)]
    limits: LimitArgs,
}

/// Which files are taken. docs/configuration.md has the words, and what this does not protect from.
#[derive(clap::Args)]
#[command(next_help_heading = "Kinds of files")]
struct FileArgs {
    /// What is refused by default and is to be taken and marked, separated by commas: program, macros, …
    #[arg(long, env = "FEEDME_FILES_ALLOW", value_name = "KINDS", value_delimiter = ',',
          value_parser = filled(rules::parse_allow))]
    files_allow: Vec<Option<Concern>>,
    /// What is taken by default and is to be refused, separated by commas: archive, pdf_scripts, …
    #[arg(long, env = "FEEDME_FILES_REFUSE", value_name = "KINDS", value_delimiter = ',',
          value_parser = filled(str::parse::<Refuse>))]
    files_refuse: Vec<Option<Refuse>>,
    /// The antivirus that sees every file before anyone can read it: where a clamd listens, as HOST:PORT or
    /// the path of its socket
    #[arg(long, env = "FEEDME_CLAMAV", value_name = "ADDRESS", default_value = "", hide_default_value = true,
          value_parser = antivirus)]
    clamav: Antivirus,
    /// What to do with new files while the antivirus does not answer
    #[arg(
        long,
        env = "FEEDME_CLAMAV_DOWN",
        value_name = "WHAT",
        value_enum,
        default_value = "refuse"
    )]
    clamav_down: WhenDown,
}

/// Not an `Option` by itself, which clap would take for an option that may be left out.
#[derive(Clone)]
struct Antivirus(Option<Address>);

fn antivirus(text: &str) -> Result<Antivirus, String> {
    filled(str::parse)(text).map(Antivirus)
}

/// None for nothing at all, which is how a compose file leaves a variable out.
fn filled<T: Clone + Send + Sync + 'static>(
    parse: fn(&str) -> Result<T, String>,
) -> impl Fn(&str) -> Result<Option<T>, String> + Clone + Send + Sync + 'static {
    move |text| match text.trim() {
        "" => Ok(None),
        text => parse(text).map(Some),
    }
}

/// How many requests and changes a minute are far too many. Twice as many can come at once. 0 is no limit.
#[derive(clap::Args)]
#[command(next_help_heading = "Limits, a minute (0 for none)")]
struct LimitArgs {
    /// Requests of one person or agent
    #[arg(long, env = "FEEDME_LIMIT_REQUESTS", value_name = "N", default_value_t = Limits::default().requests)]
    limit_requests: u32,
    /// Changes by one person or agent
    #[arg(long, env = "FEEDME_LIMIT_WRITES", value_name = "N", default_value_t = Limits::default().writes)]
    limit_writes: u32,
    /// Requests of all the agents of a workspace
    #[arg(long, env = "FEEDME_LIMIT_WORKSPACE_REQUESTS", value_name = "N", default_value_t = Limits::default().workspace_requests)]
    limit_workspace_requests: u32,
    /// Changes by everyone in a workspace
    #[arg(long, env = "FEEDME_LIMIT_WORKSPACE_WRITES", value_name = "N", default_value_t = Limits::default().workspace_writes)]
    limit_workspace_writes: u32,
    /// Requests of one address whose token or session is not accepted
    #[arg(long, env = "FEEDME_LIMIT_REFUSED", value_name = "N", default_value_t = Limits::default().refused)]
    limit_refused: u32,
}

/// What is logged unless RUST_LOG says otherwise.
const QUIET: &str = "info,rmcp=warn";

pub fn run(args: Args) -> anyhow::Result<()> {
    let asked = std::env::var(EnvFilter::DEFAULT_ENV).unwrap_or_else(|_| "info".into());
    let filter = match asked.trim() {
        // The SDK tells of each call of MCP in three lines, and they would bury what is wrong.
        "info" => QUIET.into(),
        asked => EnvFilter::try_new(asked).unwrap_or_else(|_| QUIET.into()),
    };
    // Colours are for a terminal: in a file or a journal they are noise.
    let colours = std::io::stdout().is_terminal() && std::env::var_os("NO_COLOR").is_none();
    tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_ansi(colours)
        .init();
    let database = args.database.prepared()?;
    let app = App::open(Config {
        secure_cookies: args.secure_cookies,
        trust_proxy: args.trust_proxy,
        storage: args.storage.config(args.storage.storage, &database)?,
        keep_removed_days: args.keep_removed_files_days,
        max_file: args.max_file_mb * 1024 * 1024,
        max_files_total: args.max_files_total_mb * 1024 * 1024,
        max_canvases_total: args.max_canvases_total_mb * 1024 * 1024,
        watch: Settings {
            on: args.watch_database,
            slow: (args.slow_query_ms > 0).then(|| Duration::from_millis(args.slow_query_ms)),
        },
        contact: args.contact.filter(|contact| !contact.trim().is_empty()),
        files: Policy::new(
            args.files.files_allow.into_iter().flatten().collect(),
            args.files.files_refuse.into_iter().flatten().collect(),
        ),
        scanner: args.files.clamav.0.map(|address| ScannerConfig {
            address,
            when_down: args.files.clamav_down,
        }),
        limits: Limits {
            requests: args.limits.limit_requests,
            writes: args.limits.limit_writes,
            workspace_requests: args.limits.limit_workspace_requests,
            workspace_writes: args.limits.limit_workspace_writes,
            refused: args.limits.limit_refused,
        },
        overview: args.overview,
        ..Config::new(database)
    })
    .map_err(super::explain)?;
    let runtime = tokio::runtime::Runtime::new()?;
    let until = runtime.block_on(serve(app.clone(), args.listen))?;
    if !finish(app, runtime, until) {
        tracing::warn!(
            "stopped with work or files still open: what was answered is saved, and the next start reads it"
        );
    }
    Ok(())
}

/// How long the requests that are under way have for their answers, once the server is told to stop. It is as long as
/// one may wait for a workspace's writer.
const ANSWERING: Duration = Duration::from_secs(10);

/// How long all of a stop takes at most. Shorter than the `stop_grace_period` of deploy/compose.yaml, after which Docker
/// kills it.
const STOPPING: Duration = Duration::from_secs(12);

/// Waits for the server's own work, which ends at the next workspace, and closes the files. What is not done by `until`
/// is left as it is when the process ends, as if it had been killed: SQLite undoes a change that was not committed, and
/// finds the others in the `-wal`. Returns whether all was done.
fn finish(app: App, runtime: tokio::runtime::Runtime, until: Instant) -> bool {
    let left = || until.saturating_duration_since(Instant::now());
    runtime.shutdown_timeout(left());
    // On a thread of its own: closing writes to the disk, and one that is slow is not waited for either.
    let (tell, closed) = mpsc::channel();
    std::thread::spawn(move || {
        // The thread of the older texts is not the runtime's, and may be in one still.
        while {
            app.workspaces().close_all();
            app.workspaces().open_now() > 0
        } {
            std::thread::sleep(Duration::from_millis(10));
        }
        drop(app);
        let _ = tell.send(());
    });
    closed.recv_timeout(left()).is_ok()
}

/// Until it is told to stop, and has answered. Returns by when all has to be done.
async fn serve(app: App, address: SocketAddr) -> anyhow::Result<Instant> {
    let listener = tokio::net::TcpListener::bind(address)
        .await
        .with_context(|| format!("cannot listen on {address}"))?;
    upkeep::begin(&app);
    tracing::info!("listening on http://{}", listener.local_addr()?);
    tokio::spawn(keep_workspaces(app.clone()));
    tokio::spawn(clean_files(app.clone()));
    tokio::spawn(check_files(app.clone()));
    tokio::spawn(keep_usage(app.clone()));
    if app.watches().settings().on {
        tokio::spawn(watch_database(app.clone()));
    }
    tokio::spawn(keep_overview(app.clone()));
    // Its own thread, which a server that stops does not wait for.
    let old_texts = app.clone();
    std::thread::spawn(move || {
        let read = || mentions::catch_up(&old_texts);
        if let Err(error) = operation::during(job("mentions in older texts"), read) {
            tracing::warn!(
                "cannot find the cards that older texts mention, until the next start: {error}"
            );
        }
    });
    let counted = app.clone();
    let mut stops = Stops::listen()?;
    let service = http::router(app.clone()).into_make_service_with_connect_info::<SocketAddr>();
    let (tell, told) = oneshot::channel();
    let serving = axum::serve(listener, service).with_graceful_shutdown(async move {
        stops.next().await;
        tracing::info!("shutting down");
        app.shut_down();
        let _ = tell.send(Instant::now());
    });
    let told = answered(serving.into_future(), told).await?;
    let until = told + STOPPING;
    if tokio::time::timeout_at(until.into(), keep_counts(&counted))
        .await
        .is_err()
    {
        tracing::warn!("cannot keep the last counts: it takes too long");
    }
    Ok(until)
}

/// Until `serving` ends, or for as long as requests have once the server is told to stop. Returns when it was told.
async fn answered(
    serving: impl Future<Output = std::io::Result<()>>,
    mut told: oneshot::Receiver<Instant>,
) -> std::io::Result<Instant> {
    tokio::pin!(serving);
    let at = tokio::select! {
        // With nobody connected it ends in the same moment that it is told to.
        served = &mut serving => {
            served?;
            return Ok(told.try_recv().unwrap_or_else(|_| Instant::now()));
        }
        Ok(at) = &mut told => at,
    };
    match tokio::time::timeout_at((at + ANSWERING).into(), serving).await {
        Ok(served) => served?,
        Err(_) => tracing::warn!("some requests are not answered: they take too long"),
    }
    Ok(at)
}

/// What was counted in the last minute.
async fn keep_counts(counted: &App) {
    if let Err(error) = operation::scope(COUNTS, counted.call(usage::flush)).await {
        tracing::warn!("cannot keep the usage counts: {error}");
    }
    if let Err(error) = operation::scope(CALLS, counted.call(overview::flush)).await {
        tracing::warn!("cannot keep the counts of calls: {error}");
    }
    // The last one, since it looks at every file.
    if counted.watches().settings().on
        && let Err(error) = operation::scope(STATUS, counted.call(database::keep)).await
    {
        tracing::warn!("cannot keep the state of the database: {error}");
    }
}

/// Whether to count and measure in this minute since the start: every ten, and each of the first hour, when
/// a new instance has everything to show and little to go through.
fn is_time(minute: u64) -> bool {
    minute < 60 || minute.is_multiple_of(10)
}

/// Writes down the calls every minute, and counts what is new in the events when `is_time`.
async fn keep_overview(app: App) {
    let mut interval = tokio::time::interval(Duration::from_secs(60));
    interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let mut turn = 0u64;
    loop {
        interval.tick().await;
        if let Err(error) = operation::scope(CALLS, app.call(overview::flush)).await {
            tracing::warn!("cannot keep the counts of calls: {error}");
        }
        if is_time(turn) {
            let counted = app.call(|app| {
                let stop = app.shutdown_signal();
                overview::tally(app, || {
                    // The first time there may be years of events: the requests come first.
                    std::thread::sleep(Duration::from_millis(50));
                    !*stop.borrow()
                })?;
                overview::tidy(app)
            });
            if let Err(error) = operation::scope(job("overview"), counted).await {
                tracing::warn!("cannot count what the agents did: {error}");
            }
        }
        turn += 1;
    }
}

const COUNTS: Option<Operation> = job("usage counts");
const CALLS: Option<Operation> = job("counts of calls");

const fn job(name: &'static str) -> Option<Operation> {
    Some(Operation::job(name))
}

const STATUS: Option<Operation> = job("state of the database");

/// Keeps what is known of the database for `feedme admin database`, every minute, and sizes its tables
/// once a day: not at once, when everybody is coming back.
async fn watch_database(app: App) {
    let mut interval = tokio::time::interval(Duration::from_secs(60));
    interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let mut minute = 0u64;
    loop {
        interval.tick().await;
        minute += 1;
        app.watches().a_minute_later();
        if let Err(error) = operation::scope(STATUS, app.call(database::keep)).await {
            tracing::warn!("cannot keep the state of the database: {error}");
        }
        if minute % (24 * 60) == 10
            && let Err(error) = operation::scope(STATUS, app.call(database::size_tables)).await
        {
            tracing::warn!("cannot size the tables: {error}");
        }
    }
}

/// Writes the usage counts down every minute, and measures what grew when `is_time`.
async fn keep_usage(app: App) {
    let mut interval = tokio::time::interval(Duration::from_secs(60));
    interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let mut minute = 0u64;
    loop {
        interval.tick().await;
        if let Err(error) = operation::scope(COUNTS, app.call(usage::flush)).await {
            tracing::warn!("cannot keep the usage counts: {error}");
        }
        if is_time(minute)
            && let Err(error) =
                operation::scope(job("sizes of workspaces"), app.call(usage::measure)).await
        {
            tracing::warn!("cannot measure the workspaces: {error}");
        }
        if minute.is_multiple_of(60)
            && let Err(error) =
                operation::scope(job("old reports"), app.call(reports::forget)).await
        {
            tracing::warn!("cannot drop the copies of old reports: {error}");
        }
        minute += 1;
    }
}

/// Opens every workspace once, which brings its file to this version. Then, every few seconds, tells open pages and
/// streams when a claim runs out (`claims::log_expired`), does what still waits for a file (`tasks::run_due`), and
/// closes the files that nobody uses.
async fn keep_workspaces(app: App) {
    if let Err(error) = operation::scope(job("opening workspaces"), app.call(upkeep::start)).await {
        tracing::error!("cannot open the workspaces: {error}");
    }
    let mut interval = tokio::time::interval(Duration::from_secs(5));
    interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        interval.tick().await;
        if let Err(error) = operation::scope(job("late changes"), app.call(tasks::run_due)).await {
            tracing::warn!("cannot do what waits for a workspace: {error}");
        }
        if let Err(error) =
            operation::scope(job("expired claims"), app.call(claims::log_expired)).await
        {
            tracing::warn!("cannot log expired claims: {error}");
        }
        let closed = app.call(|app| {
            app.workspaces().close_idle();
            Ok(())
        });
        let _ = operation::scope(job("idle files"), closed).await;
    }
}

/// Looks at the files that are here already, with checks that are newer than they are and with the antivirus.
/// A file at a time and a pause after each, so that a small server has time for people. Asks the antivirus
/// whether it is there, first of all and while it is not.
async fn check_files(app: App) {
    const BETWEEN: Duration = Duration::from_millis(500);
    const NOTHING_LEFT: Duration = Duration::from_secs(60);
    let mut place = Checking::default();
    let mut tidied: Option<Instant> = None;
    loop {
        let old = tidied.is_none_or(|at| at.elapsed() >= Duration::from_secs(24 * 60 * 60));
        let mut now = std::mem::take(&mut place);
        let turn = app.call(move |app| {
            if old {
                checking::tidy(app)?;
            }
            if let Some(scanner) = app.scanner().filter(|scanner| scanner.is_to_be_asked()) {
                scanner.check();
            }
            let more = checking::check_next(app, &mut now);
            Ok((now, more))
        });
        let more = match operation::scope(job("checks of files"), turn).await {
            Ok((now, more)) => {
                place = now;
                if old {
                    tidied = Some(Instant::now());
                }
                more
            }
            Err(error) => Err(error),
        };
        let pause = match more {
            Ok(true) => BETWEEN,
            Ok(false) => NOTHING_LEFT,
            Err(error) => {
                tracing::warn!("cannot look at the files that are here: {error}");
                NOTHING_LEFT
            }
        };
        tokio::time::sleep(pause).await;
    }
}

/// Deletes the bytes of files that were removed long enough ago, and once a day looks for some that
/// nothing refers to.
async fn clean_files(app: App) {
    const MINUTES: u64 = 10;
    let mut interval = tokio::time::interval(Duration::from_secs(MINUTES * 60));
    interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let mut turn = 0u64;
    loop {
        interval.tick().await;
        if let Err(error) = operation::scope(
            job("removed files"),
            app.call(|app| cleaning::delete_due(app, false)),
        )
        .await
        {
            tracing::warn!("cannot delete removed files yet: {error}");
        }
        if turn.is_multiple_of(24 * 60 / MINUTES)
            && let Err(error) =
                operation::scope(job("orphan files"), app.call(cleaning::find_orphans)).await
        {
            tracing::warn!("cannot look for files that nothing refers to: {error}");
        }
        turn += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::service::board::cards::{self, CardFilter, NewCard};
    use crate::service::{Actor, users, workspaces};

    /// Its work is held until the test ends, so this is the same on any machine: without the deadline it hangs.
    #[test]
    fn a_stop_leaves_what_is_not_done_in_time_and_what_was_answered_stays() {
        let folder = tempfile::tempdir().unwrap();
        let config = Config::new(folder.path().join("a.db"));
        let app = App::open(config.clone()).unwrap();
        let new = users::NewUser {
            username: "ana".into(),
            display_name: None,
            password: "correct horse battery".into(),
            is_admin: true,
        };
        let ana = Actor::user(users::create(&app, &Actor::System, new).unwrap().id);
        let casa = workspaces::create(&app, &ana, "casa", "Casa", crate::Language::English);
        let casa = casa.unwrap().id;
        let card = |title: &str| NewCard {
            title: title.into(),
            ..NewCard::default()
        };
        cards::create(&app, &ana, "casa", card("answered")).unwrap();

        let runtime = tokio::runtime::Runtime::new().unwrap();
        let ((began, wait), (end, ended)) = (mpsc::channel(), mpsc::channel::<()>());
        let stuck = app.clone();
        runtime.spawn_blocking(move || {
            stuck.upkeep_write(&casa, |tx| {
                tx.execute("UPDATE cards SET title = 'half done'", [])?;
                began.send(()).unwrap();
                let _ = ended.recv();
                Err::<(), _>(crate::Error::WorkspaceBusy)
            })
        });
        wait.recv().unwrap();
        app.shut_down();
        assert!(!finish(app, runtime, Instant::now()), "nothing was left");

        let next = App::open(config).unwrap();
        let found = cards::list(
            &next,
            &ana,
            "casa",
            &CardFilter::default(),
            &Default::default(),
        );
        let titles: Vec<String> = found.unwrap().items.into_iter().map(|c| c.title).collect();
        assert_eq!(titles, ["answered"]);
        drop(end);
    }

    #[tokio::test]
    async fn when_it_was_told_is_known_also_if_it_ends_in_the_same_moment() {
        // Which of the two is heard first is chance.
        for _ in 0..100 {
            let at = Instant::now() - Duration::from_secs(1);
            let (tell, told) = oneshot::channel();
            tell.send(at).unwrap();
            assert_eq!(answered(async { Ok(()) }, told).await.unwrap(), at);
        }
    }

    #[test]
    fn a_stop_with_nothing_to_wait_for_closes_all() {
        let folder = tempfile::tempdir().unwrap();
        let app = App::open(Config::new(folder.path().join("a.db"))).unwrap();
        let runtime = tokio::runtime::Runtime::new().unwrap();
        assert!(finish(
            app,
            runtime,
            Instant::now() + Duration::from_secs(60)
        ));
    }
}
