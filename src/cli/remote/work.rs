//! `card work`: a command that runs for as long as its claim is held, and a claim that is held for
//! as long as its command runs.

use std::io::{ErrorKind, IsTerminal};
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::process::{Child, Command, ExitStatus};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::thread;
use std::time::{Duration, Instant};

use rustix::process::{Pid, Signal as Unix, kill_process, kill_process_group};
use tokio::signal::unix::{SignalKind, signal};

use super::card::{ClaimArgs, Signal, act, claim, heartbeat};
use super::failure::{AUTH, CONFLICT, Failure, NOT_FOUND, OTHER, Result};
use super::http::Client;
use super::input::duration;
use super::output::{Output, text, when};

/// From asking the command to stop to making it.
const GRACE: Duration = Duration::from_secs(10);

#[derive(clap::Args)]
pub struct Args {
    #[command(flatten)]
    claim: ClaimArgs,
    /// If the command succeeds, finish the card, as `card done` does
    #[arg(long)]
    done: bool,
    /// How often to renew the claim [default: a third of the lease]
    #[arg(long, value_name = "TIME", value_parser = duration)]
    renew_every: Option<Duration>,
    /// The command and its arguments, after `--`
    #[arg(last = true, required = true)]
    command: Vec<String>,
}

enum News {
    Ended(std::io::Result<ExitStatus>),
    Stop(i32),
    /// The claim is somebody else's by now, or could be.
    Lost(String),
}

pub fn run(args: Args, client: &Arc<Client>, output: Output) -> Result<()> {
    // Before the claim: a signal must find somebody to release it.
    let inbox = channel();
    let signals = catch_signals(inbox.0.clone())?;
    let asked = Instant::now();
    let card = claim(client, output, &args.claim, &inbox)?;
    let key = text(&card, "/key").to_owned();
    let lease = card["claim"]["lease_seconds"].as_u64().unwrap_or(900);
    let lease = Duration::from_secs(lease);
    // A wait may have been long: then the lease counts from its end.
    let held_since = if args.claim.wait {
        Instant::now()
    } else {
        asked
    };
    let until = when(&card, "/claim/expires_at");
    output.note(&format!(
        "claimed {key} until {until}: {}",
        text(&card, "/title")
    ));

    let (sender, news) = channel();
    let stop = |signal| Failure::silent(128 + signal as u8);
    if let Some(signal) = stopped(&inbox.1) {
        release(client, output, &key);
        return Err(stop(signal));
    }
    let child = match spawn(&args.command, &key, client) {
        Ok(child) => child,
        Err(error) => {
            release(client, output, &key);
            let missing = error.kind() == ErrorKind::NotFound;
            let message = format!("cannot run {}: {error}", args.command[0]);
            let exit = if missing { 127 } else { 126 };
            return Err(Failure::new(exit, "command", message));
        }
    };
    let group = Group::of(&child);
    forward(inbox.1, sender.clone());
    let every = args.renew_every.unwrap_or(lease / 3);
    let renewal = Renewal {
        client: client.clone(),
        output,
        key: key.clone(),
        lease,
        every: every.min(lease / 2),
        held_since,
    };
    // Dropping this one tells the renewals to end.
    let (running, ended) = channel();
    let renewals = {
        let sender = sender.clone();
        thread::spawn(move || renewal.run(&ended, &sender))
    };
    thread::spawn(move || {
        let mut child = child;
        let _ = sender.send(News::Ended(child.wait()));
    });

    let (status, stopped, lost) = watch(&news, &group, output);
    if stopped.is_some() || lost.is_some() {
        group.end_the_rest();
    }
    drop(running);
    let _ = renewals.join();
    drop(signals);

    if let Some(why) = lost {
        return Err(Failure::new(CONFLICT, "claim_lost", why));
    }
    let status = status.map_err(|error| {
        release(client, output, &key);
        Failure::new(
            OTHER,
            "command",
            format!("cannot wait for the command: {error}"),
        )
    })?;
    if let Some(signal) = stopped {
        release(client, output, &key);
        return Err(stop(signal));
    }
    if !status.success() {
        release(client, output, &key);
        let code = match (status.code(), status.signal()) {
            (Some(code), _) => code as u8,
            (None, signal) => 128 + signal.unwrap_or(0) as u8,
        };
        return Err(Failure::silent(code));
    }
    succeed(client, output, &key, args.done)
}

/// Waits for the command to end, passing on signals, and stopping it if the claim is lost.
#[allow(clippy::type_complexity)]
fn watch(
    news: &Receiver<News>,
    group: &Group,
    output: Output,
) -> (std::io::Result<ExitStatus>, Option<i32>, Option<String>) {
    let (mut stopped, mut lost) = (None, None);
    let mut deadline: Option<Instant> = None;
    loop {
        let patience = deadline.map_or(Duration::from_secs(3600), |deadline| {
            deadline.saturating_duration_since(Instant::now())
        });
        match news.recv_timeout(patience) {
            Ok(News::Ended(status)) => return (status, stopped, lost),
            Ok(News::Stop(signal)) => {
                if stopped.is_some() {
                    group.kill(Unix::KILL);
                } else {
                    group.pass_on(signal);
                    stopped = Some(signal);
                    deadline.get_or_insert(Instant::now() + GRACE);
                }
            }
            Ok(News::Lost(why)) => {
                output.note(&format!("{why}: stopping the command"));
                group.kill(Unix::TERM);
                lost = Some(why);
                deadline.get_or_insert(Instant::now() + GRACE);
            }
            Err(RecvTimeoutError::Timeout) => {
                if deadline.is_some() {
                    group.kill(Unix::KILL);
                    deadline = None;
                }
            }
            Err(RecvTimeoutError::Disconnected) => {
                let error = std::io::Error::other("nothing watches it any more");
                return (Err(error), stopped, lost);
            }
        }
    }
}

fn succeed(client: &Client, output: Output, key: &str, done: bool) -> Result<()> {
    // The command may have finished the card itself.
    let finished = |failure: &Failure| {
        failure.exit == CONFLICT
            && client
                .fetch(&["cards", key])
                .is_ok_and(|card| is_over(&card))
    };
    if done {
        return match act(client, key, "complete") {
            Ok(card) => {
                output.note(&format!("{key} is in {}", text(&card, "/column/name")));
                Ok(())
            }
            Err(failure) if finished(&failure) => Ok(()),
            Err(failure) => Err(failure),
        };
    }
    match heartbeat(client, key, None) {
        Ok(claim) => {
            let until = when(&claim, "/expires_at");
            output.note(&format!(
                "{key} is yours until {until}: end with `feedme card done {key}`"
            ));
            Ok(())
        }
        Err(failure) if finished(&failure) => Ok(()),
        // Or given it back, which is its to do. Whoever loses a claim leaves another trace: the
        // claim that expired, or that of the next agent.
        Err(failure) if failure.exit == CONFLICT => {
            let card = client.fetch(&["cards", key])?;
            if card["claim"].is_null() && card["expired_claim"].is_null() {
                output.note(&format!("{key} was released"));
                return Ok(());
            }
            Err(failure)
        }
        Err(failure) => Err(failure),
    }
}

/// Done or archived: there is nothing left to hold a claim on.
fn is_over(card: &serde_json::Value) -> bool {
    text(card, "/column/kind") == "done" || card["archived_at"].is_string()
}

/// As well as it can: the lease does it in the end.
fn release(client: &Client, output: Output, key: &str) {
    let mut failure = None;
    for wait in [0, 1, 3] {
        thread::sleep(Duration::from_secs(wait));
        match act(client, key, "release") {
            Ok(_) => return output.note(&format!("released {key}")),
            // Not ours by now. The command may have finished it, or released it.
            Err(error) if error.exit == CONFLICT => return,
            Err(error) => failure = Some(error),
        }
    }
    let why = failure.map(|failure| failure.message().to_owned());
    output.note(&format!(
        "could not release {key}, whose claim will run out by itself: {}",
        why.unwrap_or_default()
    ));
}

fn spawn(command: &[String], key: &str, client: &Client) -> std::io::Result<Child> {
    let mut child = Command::new(&command[0]);
    child.args(&command[1..]);
    child
        .env("FEEDME_CARD", key)
        .env("FEEDME_URL", client.base());
    if client.is_exposed() {
        child.env("FEEDME_ALLOW_HTTP", "true");
    }
    if !std::io::stdin().is_terminal() {
        // So that a signal reaches all that the command started. At a terminal it stays in our
        // group, or it could not read from it, and the terminal's own signals reach it anyway.
        child.process_group(0);
    }
    child.spawn()
}

struct Group {
    pid: Option<Pid>,
    own: bool,
}

impl Group {
    fn of(child: &Child) -> Self {
        Self {
            pid: Pid::from_raw(child.id() as i32),
            own: !std::io::stdin().is_terminal(),
        }
    }

    fn kill(&self, signal: Unix) {
        if let Some(pid) = self.pid {
            // It may have just ended.
            let _ = if self.own {
                kill_process_group(pid, signal)
            } else {
                kill_process(pid, signal)
            };
        }
    }

    /// What the command leaves behind when it is stopped would go on without the claim. A shell's
    /// background jobs, for one, ignore the interruption that ends the shell.
    fn end_the_rest(&self) {
        if self.own {
            self.kill(Unix::TERM);
        }
    }

    fn pass_on(&self, signal: i32) {
        let signal = match signal {
            // Typed at the terminal, so the command has it already.
            2 | 3 if !self.own => return,
            1 => Unix::HUP,
            2 => Unix::INT,
            3 => Unix::QUIT,
            _ => Unix::TERM,
        };
        self.kill(signal);
    }
}

struct Renewal {
    client: Arc<Client>,
    output: Output,
    key: String,
    lease: Duration,
    every: Duration,
    /// The claim lasts at least a lease from here.
    held_since: Instant,
}

impl Renewal {
    /// Until `ended` is dropped, the card is over, or the claim is lost, which it tells of.
    fn run(mut self, ended: &Receiver<()>, news: &Sender<News>) {
        let mut pause = self.every;
        let mut failing = false;
        while let Err(RecvTimeoutError::Timeout) = ended.recv_timeout(pause) {
            let asked = Instant::now();
            match heartbeat(&self.client, &self.key, None) {
                Ok(_) => {
                    self.held_since = asked;
                    pause = self.every;
                    if failing {
                        self.output
                            .note(&format!("renewed the claim on {}", self.key));
                        failing = false;
                    }
                }
                Err(failure) if [CONFLICT, NOT_FOUND, AUTH].contains(&failure.exit) => {
                    let card = self.client.fetch(&["cards", &self.key]);
                    if !card.is_ok_and(|card| is_over(&card)) {
                        let _ = news.send(News::Lost(failure.message().to_owned()));
                    }
                    return;
                }
                Err(failure) => {
                    if !failing {
                        let (key, why) = (&self.key, failure.message());
                        self.output.note(&format!(
                            "cannot renew the claim on {key}: {why}; trying again"
                        ));
                        failing = true;
                    }
                    let left = self.lease.saturating_sub(self.held_since.elapsed());
                    if left.is_zero() {
                        let why = format!("the claim on {} ran out unrenewed", self.key);
                        let _ = news.send(News::Lost(why));
                        return;
                    }
                    pause = self.every.min(Duration::from_secs(5)).min(left);
                }
            }
        }
    }
}

/// The first signal to stop that came, if any did.
fn stopped(inbox: &Receiver<Signal>) -> Option<i32> {
    inbox.try_iter().find_map(|news| match news {
        Signal::Stop(signal) => Some(signal),
        _ => None,
    })
}

/// From now on, signals go to `watch`.
fn forward(inbox: Receiver<Signal>, news: Sender<News>) {
    thread::spawn(move || {
        for signal in inbox {
            if let Signal::Stop(signal) = signal
                && news.send(News::Stop(signal)).is_err()
            {
                return;
            }
        }
    });
}

/// Sends the signals that ask a process to end to `sender`, instead of them ending it.
fn catch_signals(sender: Sender<Signal>) -> Result<tokio::runtime::Runtime> {
    let failed = |error| Failure::new(OTHER, "signals", format!("cannot watch signals: {error}"));
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()
        .map_err(failed)?;
    let _inside = runtime.enter();
    let ignored = ignored_signals();
    for (kind, number) in [
        (SignalKind::hangup(), 1),
        (SignalKind::interrupt(), 2),
        (SignalKind::quit(), 3),
        (SignalKind::terminate(), 15),
    ] {
        if ignored & (1 << (number - 1)) != 0 {
            continue;
        }
        let mut signals = signal(kind).map_err(failed)?;
        let sender = sender.clone();
        runtime.spawn(async move {
            while signals.recv().await.is_some() {
                if sender.send(Signal::Stop(number)).is_err() {
                    return;
                }
            }
        });
    }
    drop(_inside);
    Ok(runtime)
}

/// The signals that this process was started to ignore, as `nohup` does: they stay ignored. A bit
/// each, from 1. None where there is no /proc to ask.
fn ignored_signals() -> u64 {
    let status = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    let mask = status.lines().find_map(|line| line.strip_prefix("SigIgn:"));
    mask.and_then(|mask| u64::from_str_radix(mask.trim(), 16).ok())
        .unwrap_or(0)
}
