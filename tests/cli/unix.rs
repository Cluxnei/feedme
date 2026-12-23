//! What the tests of the command line need to know about Unix, and the test of its signals.

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;

use feedme::service::Role;
use rustix::process::{Pid, Signal, kill_process};

use super::{Cli, Running, SOON, Server, eventually, wait_for};

pub fn at_home(command: &mut Command, home: &Path) {
    command.env("HOME", home);
}

pub fn config_file(home: &Path) -> PathBuf {
    home.join(".config/feedme/config.json")
}

fn mode(path: &Path) -> u32 {
    let about = path.metadata();
    let about = about.unwrap_or_else(|error| panic!("{}: {error}", path.display()));
    about.permissions().mode() & 0o777
}

#[track_caller]
pub fn assert_private(path: &Path) {
    let expected = if path.is_dir() { 0o700 } else { 0o600 };
    assert_eq!(mode(path), expected, "{}", path.display());
}

pub fn let_others_read(path: &Path) {
    std::fs::set_permissions(path, PermissionsExt::from_mode(0o644)).unwrap();
}

impl Running {
    fn signal(&self, signal: Signal) {
        kill_process(Pid::from_child(&self.child), signal).unwrap();
    }
}

#[test]
fn work_releases_the_card_on_a_signal() {
    let s = Server::new();
    let cli: Cli = s.agent("codex", Role::Member);
    let key = cli.card("Work");
    let is_free = || cli.json(&["card", "show", &key])["claim"].is_null();

    cli.run(&["card", "work", &key, "--", "sh", "-c", "kill -9 $$"])
        .exits(137);
    assert!(is_free());
    cli.run(&["card", "work", &key, "--", "/etc/passwd"])
        .exits(126);
    assert!(is_free());

    for (signal, code) in [(Signal::TERM, 143), (Signal::INT, 130), (Signal::HUP, 129)] {
        // What the shell started has to go too, or it would work on a card that is not its own.
        let script = "echo started; sleep 60 & echo $!; wait; echo survived";
        let mut running = cli.start(&["card", "work", &key, "--", "sh", "-c", script]);
        wait_for(&running.out, "started");
        let pid = running.out.recv_timeout(SOON).unwrap();
        assert!(!is_free());
        running.signal(signal);
        assert_eq!(running.code(), code);
        assert!(is_free(), "{code}");
        eventually("the grandchild ends", || {
            let state = std::fs::read_to_string(format!("/proc/{pid}/stat"));
            state.map_or(true, |state| state.contains(") Z "))
        });
    }

    // Interrupted while it waits, there is nothing to release.
    cli.ok(&["card", "archive", &key]);
    let mut waiting = cli.start(&["card", "work", "--next", "--wait", "--", "true"]);
    wait_for(&waiting.err, "waiting");
    waiting.signal(Signal::TERM);
    assert_eq!(waiting.code(), 143);
}
