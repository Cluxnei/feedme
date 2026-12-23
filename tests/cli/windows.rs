//! What the tests of the command line need to know about Windows, and the tests of what is only
//! there: permissions as access lists, and a console's events instead of signals.

use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use feedme::service::Role;
use windows_sys::Win32::Foundation::WAIT_OBJECT_0;
use windows_sys::Win32::System::Console::{
    AttachConsole, CTRL_BREAK_EVENT, CTRL_C_EVENT, FreeConsole, GenerateConsoleCtrlEvent,
    GetConsoleWindow, SetConsoleCtrlHandler,
};
use windows_sys::Win32::System::Threading::{
    CREATE_NEW_CONSOLE, OpenProcess, PROCESS_SYNCHRONIZE, WaitForSingleObject,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{PostMessageW, SW_HIDE, WM_CLOSE};

use super::{Cli, Running, SOON, Server, wait_for};

pub fn at_home(command: &mut Command, home: &Path) {
    command.env("LOCALAPPDATA", home);
    // Sockets do not work without it.
    command.env("SystemRoot", std::env::var_os("SystemRoot").unwrap());
}

pub fn config_file(home: &Path) -> PathBuf {
    home.join("feedme").join("config.json")
}

/// One entry in its access list, with everything for whoever made it, and none from above.
#[track_caller]
pub fn assert_private(path: &Path) {
    let output = Command::new("powershell")
        .args(["-NoProfile", "-Command"])
        .arg("(Get-Acl -LiteralPath $env:FILE).Sddl; [Security.Principal.WindowsIdentity]::GetCurrent().User.Value; (Get-Acl -LiteralPath $env:FILE).Access.IdentityReference.Translate([Security.Principal.SecurityIdentifier]).Value")
        .env("FILE", path)
        .output()
        .unwrap();
    let said = String::from_utf8_lossy(&output.stdout);
    let lines: Vec<&str> = said.lines().collect();
    let [descriptor, us, allowed] = lines[..] else {
        panic!("{}: {said} {output:?}", path.display());
    };
    let (_, list) = descriptor.split_once("D:").unwrap();
    assert!(list.starts_with('P'), "{}: {descriptor}", path.display());
    assert!(list.contains(";FA;;;"), "{}: {descriptor}", path.display());
    assert_eq!(us, allowed, "{}", path.display());
}

pub fn let_others_read(path: &Path) {
    let everyone = "*S-1-1-0:R";
    let done = Command::new("icacls")
        .arg(path)
        .args(["/grant", everyone])
        .output();
    assert!(done.unwrap().status.success());
}

const CLOSE: u32 = u32::MAX;

/// Starts it in a console window of its own, as a person does. Hidden, or Windows may give it to its
/// Terminal, whose tabs are not windows to close from here.
fn in_a_console(command: &mut Command) -> Running {
    // SAFETY: a plain call. Whoever started the tests may ignore Ctrl+C, which is inherited.
    unsafe { SetConsoleCtrlHandler(None, 0) };
    command.creation_flags(CREATE_NEW_CONSOLE);
    Running::of(command.show_window(SW_HIDE as u16).spawn().unwrap())
}

/// Runs one of the helpers below, which are tests only so that this program has them.
fn helper(name: &str) -> [String; 5] {
    let this = std::env::current_exe().unwrap();
    [
        this.to_str().unwrap(),
        "--ignored",
        "--exact",
        "--nocapture",
        name,
    ]
    .map(str::to_owned)
}

impl Running {
    /// Types Ctrl+C or Ctrl+Break in its window, or closes it. A process has one console at most,
    /// so another one goes there to do it.
    fn tell(&self, event: u32) {
        let [this, args @ ..] = helper("windows::tell_a_console");
        let output = Command::new(this)
            .args(args)
            .env("CONSOLE_OF", self.child.id().to_string())
            .env("EVENT", event.to_string())
            .output()
            .unwrap();
        // Not its exit code: closing the window ends it too.
        let said = String::from_utf8_lossy(&output.stdout);
        assert!(said.contains("told it"), "{output:?}");
    }
}

unsafe extern "system" fn stay(_: u32) -> i32 {
    1
}

#[test]
#[ignore = "a helper of the tests, which run it"]
fn tell_a_console() {
    let variable = |name: &str| std::env::var(name).unwrap().parse::<u32>().unwrap();
    // SAFETY: plain calls, in a process that is only here for them.
    unsafe {
        FreeConsole();
        assert_ne!(AttachConsole(variable("CONSOLE_OF")), 0);
        let event = variable("EVENT");
        if event == CLOSE {
            let window = GetConsoleWindow();
            assert!(!window.is_null());
            println!("told it");
            assert_ne!(PostMessageW(window, WM_CLOSE, 0, 0), 0);
        } else {
            SetConsoleCtrlHandler(Some(stay), 1);
            assert_ne!(GenerateConsoleCtrlEvent(event, 0), 0);
            println!("told it");
        }
    }
    std::thread::sleep(Duration::from_millis(500));
}

unsafe extern "system" fn end_well(_: u32) -> i32 {
    std::process::exit(0)
}

/// A command that starts another, which does not stop when it is asked to. With `ENDS_WELL`, the
/// first one does, at once and with 0.
#[test]
#[ignore = "a helper of the tests, which run it"]
fn a_family() {
    if std::env::var_os("GRANDCHILD").is_some() {
        // SAFETY: the handler is there for as long as the process.
        unsafe { SetConsoleCtrlHandler(Some(stay), 1) };
        println!("grandchild {}", std::process::id());
        std::thread::sleep(Duration::from_secs(60));
        return;
    }
    if std::env::var_os("ENDS_WELL").is_some() {
        // SAFETY: as above.
        unsafe { SetConsoleCtrlHandler(Some(end_well), 1) };
    }
    let [this, args @ ..] = helper("windows::a_family");
    let mut child = Command::new(this)
        .args(args)
        .env("GRANDCHILD", "1")
        .spawn()
        .unwrap();
    child.wait().unwrap();
}

/// A process, by the number in a line. Held open, so that the number is not given to another.
fn process(line: &str) -> OwnedHandle {
    let id = line.rsplit(' ').next().unwrap().parse().unwrap();
    // SAFETY: the handle is new, and checked by its use.
    unsafe {
        let handle = OpenProcess(PROCESS_SYNCHRONIZE, 0, id);
        assert!(!handle.is_null(), "{line}");
        OwnedHandle::from_raw_handle(handle)
    }
}

#[track_caller]
fn assert_ends(process: &OwnedHandle) {
    // SAFETY: the handle is open.
    let ended = unsafe { WaitForSingleObject(process.as_raw_handle(), SOON.as_millis() as u32) };
    assert_eq!(ended, WAIT_OBJECT_0, "it is still running");
}

fn work_until(event: u32, code: i32, ends_well: bool) {
    let s = Server::new();
    let cli = s.agent("codex", Role::Member);
    let key = cli.card("Work");
    let is_free = || cli.json(&["card", "show", &key])["claim"].is_null();
    let family = helper("windows::a_family");
    let mut args = vec!["card", "work", &key, "--done", "--"];
    args.extend(family.iter().map(String::as_str));
    let mut command = cli.command(&args);
    if ends_well {
        command.env("ENDS_WELL", "1");
    }
    let mut running = in_a_console(&mut command);
    let grandchild = process(&wait_for(&running.out, "grandchild "));
    assert!(!is_free());
    running.tell(event);
    assert_eq!(running.code(), code);
    assert!(is_free());
    let card = cli.json(&["card", "show", &key]);
    assert_ne!(card["column"]["kind"], "done", "it was interrupted");
    assert_ends(&grandchild);
}

/// The console may tell the command first, which has then ended well before feedme knows why.
#[test]
fn work_that_ends_well_when_stopped_is_not_done() {
    work_until(CTRL_C_EVENT, 130, true);
    work_until(CTRL_BREAK_EVENT, 131, true);
    work_until(CLOSE, 129, true);
}

#[test]
fn work_releases_the_card_on_ctrl_c() {
    work_until(CTRL_C_EVENT, 130, false);
}

#[test]
fn work_releases_the_card_on_ctrl_break() {
    work_until(CTRL_BREAK_EVENT, 131, false);
}

#[test]
fn work_releases_the_card_when_its_window_is_closed() {
    work_until(CLOSE, 129, false);
}

#[test]
fn work_that_is_killed_takes_its_command_along() {
    let s = Server::new();
    let cli = s.agent("codex", Role::Member);
    let key = cli.card("Work");
    let family = helper("windows::a_family");
    let mut args = vec!["card", "work", &key, "--"];
    args.extend(family.iter().map(String::as_str));
    let mut running = cli.start(&args);
    let grandchild = process(&wait_for(&running.out, "grandchild "));
    running.child.kill().unwrap();
    assert_ends(&grandchild);
}

#[test]
fn work_knows_the_exit_codes_and_scripts_of_windows() {
    let s = Server::new();
    let cli: Cli = s.agent("codex", Role::Member);
    let key = cli.card("Work");
    // As 8 bits, these would be a success and a conflict.
    for code in ["256", "-1073741819"] {
        let ran = cli.run(&["card", "work", &key, "--", "cmd", "/c", "exit", code]);
        ran.exits(255).says("released");
    }

    // What npm installs: a script for sh by the name, and one for Windows beside it.
    let bin = s.w.dir.path().join("bin");
    std::fs::create_dir(&bin).unwrap();
    std::fs::write(bin.join("agent"), "#!/bin/sh\n").unwrap();
    std::fs::write(
        bin.join("agent.cmd"),
        "@echo working on %FEEDME_CARD%: %1\r\n",
    )
    .unwrap();
    let output = cli
        .command(&["card", "work", &key, "--", "agent", "two words"])
        .env("PATH", &bin)
        .output()
        .unwrap();
    let ran = super::Ran::from(output).exits(0);
    assert!(
        ran.out
            .contains(&format!("working on {key}: \"two words\"")),
        "{}",
        ran.out
    );
}

#[test]
fn serve_ends_well_with_its_console() {
    for event in [CTRL_C_EVENT, CTRL_BREAK_EVENT, CLOSE] {
        let directory = tempfile::tempdir().unwrap();
        let database = directory.path().join("feedme.db");
        let mut command = Command::new(super::FEEDME);
        command.args(["serve", "--listen", "127.0.0.1:0", "--db"]);
        command.arg(&database);
        command.stdout(Stdio::piped()).stderr(Stdio::piped());
        let mut running = in_a_console(&mut command);
        wait_for(&running.out, "listening");
        running.tell(event);
        assert_eq!(running.code(), 0);
        wait_for(&running.out, "shutting down");
        let whole: String = rusqlite::Connection::open(database.with_file_name("platform.db"))
            .unwrap()
            .query_row("PRAGMA integrity_check", [], |row| row.get(0))
            .unwrap();
        assert_eq!(whole, "ok");
    }
}
