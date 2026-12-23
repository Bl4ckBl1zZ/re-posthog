//! `analytics migrate <command>`.

use std::io::Write;
use std::path::PathBuf;
use std::sync::Arc;

use clap::{Parser, Subcommand, ValueEnum};
use tokio_util::sync::CancellationToken;

use crate::check::{self, CheckError};
use crate::config::{Config, ConfigError, HELP};
use crate::copy::{self, CopyError};
use crate::counts;
use crate::cutover;
use crate::history::{self, HistoryError, Step};
use crate::progress::{Finding, MemoryProgress, Progress, ProgressError, TargetProgress};
use crate::report::{Report, exit};
use crate::rollback;
use crate::source::{Gate, Source, SourceError};
use crate::verify;

#[derive(Parser)]
#[command(
    name = "analytics migrate",
    about = "Moves an existing PostHog to this instance. The old one is only read.",
    after_help = HELP
)]
struct Arguments {
    /// File with NAME=value lines. Secrets go here or into the environment.
    #[arg(long, global = true, value_name = "FILE")]
    config: Option<PathBuf>,
    /// A copy of PostHog's .env, for its keys and settings.
    #[arg(long, global = true, value_name = "FILE")]
    source_env: Option<PathBuf>,
    #[command(subcommand)]
    command: Command,
}

/// A later step (`mirror`) is added here.
#[derive(Subcommand)]
enum Command {
    /// Looks at the source and says what would be lost, change or stop the migration.
    ///
    /// Exit codes: 0 clean, 1 something could not be checked, 2 wrong usage or
    /// configuration, 3 warnings, 4 stop, 5 interrupted.
    Check {
        /// Start again instead of going on with a run that was interrupted.
        #[arg(long)]
        fresh: bool,
        /// What to print.
        #[arg(long, value_enum, default_value_t = Format::Text)]
        format: Format,
        /// Also write the report as JSON to this file.
        #[arg(long, value_name = "FILE")]
        json: Option<PathBuf>,
    },
    /// Copies organisations, projects, users, keys, persons, flags, cohorts, insights and
    /// dashboards. Needs a `check` without open blockers.
    ///
    /// Can be repeated until the cutover: a later run brings what has changed at the source.
    /// What somebody has changed at the new instance stays. Exit codes as for `check`.
    Copy {
        /// The history of events instead of the app data. Can be stopped at any time, and
        /// later runs copy what has arrived since. Events that came here directly stay.
        #[arg(long, conflicts_with_all = ["recordings", "logs"])]
        events: bool,
        /// Recordings, out of the object stores, instead of the app data.
        #[arg(long, conflicts_with = "logs")]
        recordings: bool,
        /// Logs and traces instead of the app data, as far back as the new project keeps them.
        /// Can be stopped and repeated like the copy of events.
        #[arg(long)]
        logs: bool,
        /// Also delete persons here that are gone at the source if they are more than a
        /// fifth of all. Without this it stops there, since that looks like a mistake.
        #[arg(long)]
        allow_many_deletes: bool,
        /// With --events, after a rollback: the ids of people who were deleted here are not
        /// remembered any more, and some of their events may come back. That is accepted.
        #[arg(long, requires = "events")]
        deleted_people_may_return: bool,
        /// What to print.
        #[arg(long, value_enum, default_value_t = Format::Text)]
        format: Format,
    },
    /// Compares the copy with the source: rows, every person, the results of flags for a sample
    /// of them, and saved insights with their numbers, if there is a key for the old server.
    Verify {
        /// The history of events instead, with their contents and persons.
        #[arg(long, conflicts_with_all = ["recordings", "logs"])]
        events: bool,
        /// Recordings instead: reads all of them again at the source and here.
        #[arg(long, conflicts_with = "logs")]
        recordings: bool,
        /// Logs and traces instead: by environment, day and service.
        #[arg(long)]
        logs: bool,
        /// First day for the numbers of insights, such as 2026-01-31. Events of these days must
        /// be here [30 days before the last one]
        #[arg(long, value_name = "DATE")]
        from: Option<chrono::NaiveDate>,
        /// Last day [two days ago]
        #[arg(long, value_name = "DATE")]
        to: Option<chrono::NaiveDate>,
        /// Also ask the old server for the flags of 50 persons of each environment. It makes no
        /// events there.
        #[arg(long)]
        old_flags: bool,
        /// What to print.
        #[arg(long, value_enum, default_value_t = Format::Text)]
        format: Format,
    },
    /// Copies and compares once more, and ends the migration if nothing is open.
    ///
    /// Clients must already send to this instance. Prints how to go back.
    Cutover {
        /// Really do it. Without this it only says what is still open.
        #[arg(long)]
        finish: bool,
        /// Leave the history of events, recordings and logs behind.
        #[arg(long)]
        without_history: bool,
    },
    /// How to go back to the old instance, and what it would lack by now: changes, and events
    /// and recordings that it does not have. Without an option it only looks.
    Rollback {
        /// Going back begins: switches off here what the cutover has started, and opens the
        /// migration again.
        #[arg(long, conflicts_with = "send_events")]
        start: bool,
        /// Sends the events that are only here to the old instance, at MIRROR_URL. Not needed
        /// while they are forwarded.
        #[arg(long)]
        send_events: bool,
        /// Write each event and recording that is only here into this file: kind, environment,
        /// id and time, with tabs between.
        #[arg(long, value_name = "FILE")]
        list: Option<PathBuf>,
    },
    /// Gives up the way back after the cutover: forgets at once which people were deleted here,
    /// which otherwise happens after 30 days, and which values the copy has replaced here.
    Close,
    /// Prints a report that was saved with `--format json`. Connects to nothing.
    Report {
        /// The saved report [what comes on standard input]
        #[arg(value_name = "FILE")]
        file: Option<PathBuf>,
        /// Only counts and kinds, to show it to others: no names, ids, addresses, keys or
        /// texts of the source.
        #[arg(long)]
        counts: bool,
    },
    /// Lists findings with their numbers.
    Findings,
    /// Accepts findings, so that they no longer stop the migration.
    Accept {
        #[arg(required = true, value_name = "NUMBER")]
        ids: Vec<i64>,
    },
}

#[derive(Clone, Copy, ValueEnum)]
enum Format {
    Text,
    Json,
}

/// Prints progress for the person at the terminal.
pub type Say = Arc<dyn Fn(&str) + Send + Sync>;

#[derive(Debug, thiserror::Error)]
enum CliError {
    #[error(transparent)]
    Config(#[from] ConfigError),
    #[error(transparent)]
    Check(#[from] CheckError),
    #[error(transparent)]
    Copy(#[from] CopyError),
    #[error(transparent)]
    History(HistoryError),
    #[error("cannot write the file given with --json: {0}")]
    Report(std::io::ErrorKind),
    #[error("cannot write the output: {0}")]
    Output(std::io::ErrorKind),
    #[error("{0}")]
    Usage(&'static str),
}

impl From<ProgressError> for CliError {
    fn from(error: ProgressError) -> Self {
        Self::Check(error.into())
    }
}

impl From<HistoryError> for CliError {
    fn from(error: HistoryError) -> Self {
        match error {
            HistoryError::Source(error) => Self::Check(error.into()),
            HistoryError::Progress(error) => Self::Check(error.into()),
            error => Self::History(error),
        }
    }
}

impl From<std::io::Error> for CliError {
    fn from(error: std::io::Error) -> Self {
        Self::Output(error.kind())
    }
}

impl CliError {
    fn code(&self) -> u8 {
        match self {
            Self::Config(_) | Self::Usage(_) | Self::Report(_) => exit::USAGE,
            Self::Check(CheckError::Progress(ProgressError::WrongTarget(_))) => exit::USAGE,
            Self::Check(CheckError::Source(SourceError::Cancelled)) => exit::INTERRUPTED,
            Self::Copy(error) if error.is_cancelled() => exit::INTERRUPTED,
            _ => exit::FAILED,
        }
    }
}

/// `analytics migrate <args>`. Runs beside the server, which owns the data
/// directory, so it must not open the disk log.
///
/// Ends the process with the codes of [`exit`] unless the result is clean.
pub async fn cli(args: Vec<String>) -> anyhow::Result<()> {
    let cancel = CancellationToken::new();
    tokio::spawn({
        let cancel = cancel.clone();
        async move {
            interrupted().await;
            cancel.cancel();
        }
    });
    let say: Say = Arc::new(|text| {
        let _ = writeln!(std::io::stderr(), "{text}");
    });
    let mut out = Vec::new();
    let code = run(args, std::env::vars(), &mut out, say, cancel).await;
    std::io::stdout().write_all(&out)?;
    std::io::stdout().flush()?;
    if code != exit::CLEAN {
        std::process::exit(i32::from(code));
    }
    Ok(())
}

async fn interrupted() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};
        if let Ok(mut terminate) = signal(SignalKind::terminate()) {
            tokio::select! {
                _ = terminate.recv() => return,
                _ = tokio::signal::ctrl_c() => return,
            }
        }
    }
    let _ = tokio::signal::ctrl_c().await;
}

/// The program without its process: for tests, all input and output are arguments.
pub async fn run(
    args: Vec<String>,
    environment: impl IntoIterator<Item = (String, String)>,
    out: &mut (dyn Write + Send),
    say: Say,
    cancel: CancellationToken,
) -> u8 {
    let name = std::iter::once("analytics migrate".to_owned());
    let arguments = match Arguments::try_parse_from(name.chain(args)) {
        Ok(arguments) => arguments,
        Err(error) if !error.use_stderr() => {
            let _ = write!(out, "{}", error.render());
            return exit::CLEAN;
        }
        Err(error) => {
            say(&error.render().to_string());
            return exit::USAGE;
        }
    };
    if let Command::Report { file, counts } = &arguments.command {
        return match show(file.as_deref(), *counts, out) {
            Ok(()) => exit::CLEAN,
            Err(error) => {
                say(&format!("error: {error}"));
                error.code()
            }
        };
    }
    let config = Config::load(
        environment,
        arguments.config.as_deref(),
        arguments.source_env.as_deref(),
    );
    let config = match config {
        Ok(config) => config,
        Err(error) => {
            say(&format!("error: {error}"));
            return exit::USAGE;
        }
    };
    let redactor = config.redactor();
    match Box::pin(execute(arguments.command, &config, out, &say, cancel)).await {
        Ok(code) => code,
        Err(error) => {
            say(&redactor.clean(&format!("error: {error}")));
            if error.code() == exit::INTERRUPTED {
                say("run the same command again to go on from here");
            }
            error.code()
        }
    }
}

fn show(
    file: Option<&std::path::Path>,
    counts: bool,
    out: &mut (dyn Write + Send),
) -> Result<(), CliError> {
    let saved = match file {
        Some(file) => std::fs::read_to_string(file),
        None => std::io::read_to_string(std::io::stdin()),
    };
    // What serde says can have a part of the report.
    let report: Report = saved
        .ok()
        .and_then(|saved| serde_json::from_str(&saved).ok())
        .ok_or(CliError::Usage(NO_REPORT))?;
    let text = if counts {
        counts::text(&report)
    } else {
        report.to_text()
    };
    Ok(out.write_all(text.as_bytes())?)
}

const NO_REPORT: &str = "this is not a report that was saved with --format json";

async fn execute(
    command: Command,
    config: &Config,
    out: &mut (dyn Write + Send),
    say: &Say,
    cancel: CancellationToken,
) -> Result<u8, CliError> {
    let target = TargetProgress::connect(config).await?;
    // Reading the list does not disturb a run.
    let lock = match (&target, &command) {
        (None, _)
        | (
            _,
            Command::Findings
            | Command::Rollback {
                start: false,
                send_events: false,
                ..
            },
        ) => None,
        (Some(target), _) => Some(target.lock().await?),
    };
    let result = work(command, config, target, out, say, cancel).await;
    if let Some(lock) = lock {
        lock.release().await;
    }
    result
}

async fn connect(
    config: &Config,
    say: &Say,
    cancel: CancellationToken,
) -> Result<Source, CliError> {
    let notify = say.clone();
    let gate = Gate::new(config.limits.clone(), cancel, move |text| notify(text));
    let source = Source::connect(config, gate).await;
    Ok(source.map_err(CheckError::Source)?)
}

fn print(report: &Report, format: Format, out: &mut (dyn Write + Send)) -> Result<u8, CliError> {
    match format {
        Format::Text => out.write_all(report.to_text().as_bytes())?,
        Format::Json => writeln!(out, "{}", report.to_json())?,
    }
    Ok(report.exit_code)
}

async fn run_history(
    step: Step,
    config: &Config,
    source: &Source,
    progress: &TargetProgress,
    say: &Say,
) -> Result<Report, CliError> {
    let target = config.target.as_ref().ok_or(CliError::Usage(NEED_TARGET))?;
    Ok(history::run(config, target, source, progress, step, say).await?)
}

/// Copies recordings until those from before now are complete. Their last parts may still
/// be on their way to this instance.
async fn last_recordings(
    config: &Config,
    source: &Source,
    target: &TargetProgress,
    say: &Say,
    cancel: &CancellationToken,
) -> Result<(), CliError> {
    let since = history::source_time(source).await?;
    loop {
        let copied = Step::LastRecordings(since);
        let copied = run_history(copied, config, source, target, say).await?;
        if !history::is_early(&copied) {
            let compare = Step::VerifyLastRecordings(since);
            let compared = run_history(compare, config, source, target, say).await?;
            if !history::is_early(&compared) {
                return Ok(());
            }
        }
        let text = "some recordings are not complete yet, which can take 15 minutes after their \
                    last event. The copy is repeated until they are";
        wait(config, say, cancel, text).await?;
    }
}

/// Copies and compares what has arrived there since the last copy, again while
/// some are missing that may only be late.
async fn last_events(
    config: &Config,
    source: &Source,
    target: &TargetProgress,
    say: &Say,
    cancel: &CancellationToken,
    [copy, verify]: [Step; 2],
) -> Result<(), CliError> {
    /// Then it is reported.
    const LONGEST: std::time::Duration = std::time::Duration::from_secs(30 * 60);
    let start = std::time::Instant::now();
    loop {
        let copied = run_history(copy, config, source, target, say).await?;
        let compared = run_history(verify, config, source, target, say).await?;
        let is_early = [&copied, &compared].map(history::is_early).contains(&true);
        if !is_early || start.elapsed() > LONGEST {
            return Ok(());
        }
        let text = "some of the latest data is not here yet. The copy is repeated";
        wait(config, say, cancel, text).await?;
    }
}

/// Compares all but the history, and copies again while there are always others that have come
/// or changed at the source since the copy. Clients that still send there make some all the time.
async fn last_persons(
    config: &Config,
    source: &Source,
    target: &TargetProgress,
    say: &Say,
    cancel: &CancellationToken,
) -> Result<(), CliError> {
    /// Then they are reported.
    const MOST: usize = 10;
    let mut last = Vec::new();
    for _ in 0..MOST {
        let options = verify::Options::default();
        let report = Box::pin(verify::run(config, source, target, &options, say)).await?;
        let new: Vec<Finding> = report
            .findings
            .into_iter()
            .filter_map(verify::is_new)
            .collect();
        // Those that a copy does not bring stay the same.
        if new.is_empty() || new == last {
            return Ok(());
        }
        last = new;
        let text = "some persons have come or changed at the source since the copy, which is \
                    repeated";
        wait(config, say, cancel, text).await?;
        let options = copy::Options::default();
        Box::pin(copy::run(config, source, target, options, say)).await?;
    }
    Ok(())
}

async fn wait(
    config: &Config,
    say: &Say,
    cancel: &CancellationToken,
    text: &str,
) -> Result<(), CliError> {
    let time = config.limits.wait;
    say(&format!("{text} in {} seconds", time.as_secs()));
    tokio::select! {
        () = cancel.cancelled() => Err(CheckError::Source(SourceError::Cancelled).into()),
        () = tokio::time::sleep(time) => Ok(()),
    }
}

async fn go_back(
    config: &Config,
    target: &TargetProgress,
    send_events: bool,
    list: Option<PathBuf>,
    out: &mut (dyn Write + Send),
    say: &Say,
    cancel: CancellationToken,
) -> Result<u8, CliError> {
    let ours = config.target.as_ref().ok_or(CliError::Usage(NEED_TARGET))?;
    if !send_events {
        writeln!(out, "{}", rollback::changes(target).await?)?;
    }
    let source = match connect(config, say, cancel).await {
        Ok(source) => source,
        // Its people and keys matter also while it is away.
        Err(error) if !send_events && error.code() != exit::INTERRUPTED => {
            writeln!(
                out,
                "Events, recordings and logs were NOT compared: {error}\n{}",
                rollback::STEPS
            )?;
            return Ok(exit::FAILED);
        }
        Err(error) => return Err(error),
    };
    if send_events {
        let sent = history::send_back(config, ours, &source, target, say).await?;
        writeln!(out, "{}", rollback::sent(&sent))?;
    }
    let mut lines = String::new();
    let mut add = |kind: &str, team: i64, id: &str, at: Option<chrono::DateTime<chrono::Utc>>| {
        if list.is_some() {
            let at = at.map(|at| at.to_rfc3339()).unwrap_or_default();
            lines.push_str(&format!("{kind}\t{team}\t{id}\t{at}\n"));
        }
    };
    let found = history::only_here(config, ours, &source, target, say, &mut add).await?;
    if let Some(path) = &list {
        std::fs::write(path, lines)?;
    }
    let is_forwarded = ours.mirror.is_some();
    writeln!(out, "{}", rollback::missing(&found, is_forwarded))?;
    let aside = app_ingest::set_aside(&ours.data_dir)?;
    write!(out, "{}", rollback::set_aside(aside.as_ref()))?;
    let logs = Box::pin(history::logs_only_here(config, ours, &source, target, say)).await?;
    writeln!(out, "{}", rollback::missing_logs(&logs, is_forwarded))?;
    if !send_events {
        writeln!(out, "{}", rollback::STEPS)?;
    }
    let has_all = found.is_empty() && logs.is_empty();
    Ok(if has_all && aside.is_none_or(|aside| aside.is_empty()) {
        exit::CLEAN
    } else {
        exit::WARNINGS
    })
}

const NEED_TARGET: &str =
    "there is no target: set DATABASE_URL and the other settings of the new instance";

async fn work(
    command: Command,
    config: &Config,
    target: Option<TargetProgress>,
    out: &mut (dyn Write + Send),
    say: &Say,
    cancel: CancellationToken,
) -> Result<u8, CliError> {
    match command {
        Command::Check {
            fresh,
            format,
            json,
        } => {
            // Now, not after an hour of work. An old report stays until there is a new one.
            if let Some(path) = &json {
                let file = std::fs::OpenOptions::new()
                    .create(true)
                    .append(true)
                    .open(path);
                file.map_err(|error| CliError::Report(error.kind()))?;
            }
            let progress: Box<dyn Progress> = match target {
                Some(target) => Box::new(target),
                None => {
                    say(
                        "no target is configured: nothing is saved, and an interrupted run starts again",
                    );
                    Box::new(MemoryProgress::default())
                }
            };
            let source = connect(config, say, cancel).await?;
            let report = Box::pin(check::run(config, &source, &*progress, fresh, say)).await?;
            if let Some(path) = json {
                std::fs::write(path, report.to_json())?;
            }
            print(&report, format, out)
        }
        Command::Copy {
            events,
            recordings,
            deleted_people_may_return,
            logs,
            format,
            ..
        } if events || recordings || logs => {
            let target = target.ok_or(CliError::Usage(NEED_TARGET))?;
            if deleted_people_may_return {
                app_core::migration::accept_forgotten(target.pool())
                    .await
                    .map_err(CopyError::from)?;
            }
            let source = connect(config, say, cancel).await?;
            let step = if events {
                Step::CopyEvents
            } else if logs {
                Step::CopyLogs
            } else {
                Step::CopyRecordings
            };
            let report = run_history(step, config, &source, &target, say).await?;
            print(&report, format, out)
        }
        Command::Verify {
            events,
            recordings,
            logs,
            format,
            ..
        } if events || recordings || logs => {
            let target = target.ok_or(CliError::Usage(NEED_TARGET))?;
            let source = connect(config, say, cancel).await?;
            let step = if events {
                Step::VerifyEvents
            } else if recordings {
                Step::VerifyRecordings
            } else {
                Step::VerifyLogs
            };
            let report = run_history(step, config, &source, &target, say).await?;
            print(&report, format, out)
        }
        Command::Copy {
            allow_many_deletes,
            format,
            ..
        } => {
            let target = target.ok_or(CliError::Usage(NEED_TARGET))?;
            let source = connect(config, say, cancel).await?;
            let options = copy::Options {
                many_deletes: allow_many_deletes,
            };
            let report = Box::pin(copy::run(config, &source, &target, options, say)).await?;
            print(&report, format, out)
        }
        Command::Verify {
            from,
            to,
            old_flags,
            format,
            ..
        } => {
            if from.zip(to).is_some_and(|(from, to)| from > to) {
                return Err(CliError::Usage("--from is after --to"));
            }
            let options = verify::Options {
                from,
                to,
                old_flags,
            };
            let target = target.ok_or(CliError::Usage(NEED_TARGET))?;
            let source = connect(config, say, cancel).await?;
            let report = Box::pin(verify::run(config, &source, &target, &options, say)).await?;
            print(&report, format, out)
        }
        Command::Cutover {
            finish,
            without_history,
        } => {
            let target = target.ok_or(CliError::Usage(NEED_TARGET))?;
            let mut open = if finish {
                cutover::open_to_begin(&target, without_history).await?
            } else {
                cutover::open(&target, without_history).await?
            };
            if finish && open.is_empty() {
                let source = connect(config, say, cancel.clone()).await?;
                let since = history::source_time(&source).await?;
                cutover::note_finishing(&target, false).await?;
                // The recordings first, since they can take a while.
                if !without_history {
                    last_recordings(config, &source, &target, say, &cancel).await?;
                }
                Box::pin(copy::run(
                    config,
                    &source,
                    &target,
                    copy::Options::default(),
                    say,
                ))
                .await?;
                if !without_history {
                    let since = history::source_time(&source).await?;
                    let steps = [
                        [Step::LastEvents(since), Step::VerifyLastEvents(since)],
                        [Step::CopyLogs, Step::VerifyLogs],
                    ];
                    for steps in steps {
                        last_events(config, &source, &target, say, &cancel, steps).await?;
                    }
                }
                last_persons(config, &source, &target, say, &cancel).await?;
                // The last copy can have found something new.
                open = cutover::open(&target, without_history).await?;
                cutover::note_finishing(&target, true).await?;
                if open.is_empty() {
                    let ours = config.target.as_ref().ok_or(CliError::Usage(NEED_TARGET))?;
                    let direct = if without_history {
                        0
                    } else {
                        history::direct(config, ours, &source, &target, since, say).await?
                    };
                    let started = cutover::finish(&target).await?;
                    writeln!(out, "The migration is finished.\n")?;
                    if direct > 0 {
                        writeln!(
                            out,
                            "SOME CLIENTS STILL SEND TO THE OLD INSTANCE: {direct} events have come \
                             there directly since this began. The latest of them, and what comes \
                             there from now on, are not here. Run this command again once they \
                             have stopped, such as a day after a change of DNS. It brings the \
                             rest.\n"
                        )?;
                    }
                    writeln!(out, "{}", rollback::kept())?;
                    writeln!(
                        out,
                        "Started: {} alerts, {} subscriptions, {} destinations.\n",
                        started.alerts, started.subscriptions, started.destinations
                    )?;
                    if started.batch_exports > 0 {
                        writeln!(
                            out,
                            "Started again after the rollback: {} batch exports.\n",
                            started.batch_exports
                        )?;
                    }
                    writeln!(out, "{}", cutover::by_hand(&target).await?)?;
                    writeln!(
                        out,
                        "{}{}",
                        rollback::changes(&target).await?,
                        rollback::STEPS
                    )?;
                    return Ok(exit::CLEAN);
                }
            }
            // Without `--finish` it does not need the old instance for anything else.
            let mut not_copied = String::new();
            if !finish && !without_history && cutover::has_no_logs(&target).await? {
                let ours = config.target.as_ref().ok_or(CliError::Usage(NEED_TARGET))?;
                let left = match connect(config, say, cancel).await {
                    Ok(source) => history::logs_left(config, ours, &source, &target, say)
                        .await
                        .map_err(CliError::from),
                    Err(error) => Err(error),
                };
                not_copied = match left {
                    Ok(left) => cutover::not_copied(Some(&left)),
                    Err(error) if error.code() == exit::INTERRUPTED => return Err(error),
                    Err(error) => {
                        say(&format!(
                            "the logs of the old instance were not counted: {error}"
                        ));
                        cutover::not_copied(None)
                    }
                };
            }
            if open.is_empty() {
                if not_copied.is_empty() {
                    writeln!(out, "Nothing is open. Run it again with --finish\n")?;
                } else {
                    writeln!(out, "{not_copied}\nNothing else is open.\n")?;
                }
                writeln!(out, "{}", cutover::by_hand(&target).await?)?;
                return Ok(if not_copied.is_empty() {
                    exit::CLEAN
                } else {
                    exit::WARNINGS
                });
            }
            writeln!(out, "Still open:")?;
            for one in open {
                writeln!(out, "- {one}")?;
            }
            if !not_copied.is_empty() {
                writeln!(out, "\n{not_copied}")?;
            }
            Ok(exit::BLOCKED)
        }
        Command::Rollback {
            start,
            send_events,
            list,
        } => {
            let target = target.ok_or(CliError::Usage(NEED_TARGET))?;
            if start {
                writeln!(out, "{}", rollback::start(&target).await?)?;
            }
            go_back(config, &target, send_events, list, out, say, cancel).await
        }
        Command::Close => {
            let target = target.ok_or(CliError::Usage(NEED_TARGET))?;
            let gone = app_core::migration::forget_deletes(target.pool(), true)
                .await
                .map_err(CopyError::from)?;
            let Some(gone) = gone else {
                return Err(CliError::Usage(
                    "there was no cutover, or the migration is open again",
                ));
            };
            writeln!(
                out,
                "{gone} hashes of the ids of deleted people were removed, and no more are kept. The \
                 values that the copy had replaced here (migration_replaced) are gone too. \
                 Another copy of events after this may bring some of their events back."
            )?;
            Ok(exit::CLEAN)
        }
        Command::Report { .. } => Ok(exit::CLEAN),
        Command::Findings => {
            let target = target.ok_or(CliError::Usage(NEED_TARGET))?;
            for finding in target.findings().await? {
                let accepted = finding.accepted_at.map_or("", |_| ", accepted");
                let item = &finding.finding.item;
                writeln!(
                    out,
                    "#{} {} ({}{accepted}) {}{}: {} ({})",
                    finding.id,
                    finding.step,
                    finding.finding.severity.as_str(),
                    finding.finding.entity,
                    if item.is_empty() {
                        String::new()
                    } else {
                        format!(" [{item}]")
                    },
                    finding.finding.reason,
                    finding.finding.count,
                )?;
            }
            Ok(exit::CLEAN)
        }
        Command::Accept { ids } => {
            let target = target.ok_or(CliError::Usage(NEED_TARGET))?;
            let known = target.findings().await?;
            if ids.iter().any(|id| known.iter().all(|f| f.id != *id)) {
                return Err(CliError::Usage("there is no finding with this number"));
            }
            let count = target.accept(&ids).await?;
            writeln!(out, "accepted {count}")?;
            Ok(exit::CLEAN)
        }
    }
}
