//! What the server's own tooling does to the databases, killed at each moment: scripts/test-sqlite-tool.py. The rest of
//! deploy/ needs Docker, and is tested by scripts/test-deploy.sh.

#![cfg(unix)]

#[test]
fn the_tool_loses_no_database_wherever_it_is_killed() {
    let script = concat!(env!("CARGO_MANIFEST_DIR"), "/scripts/test-sqlite-tool.py");
    let ran = std::process::Command::new("python3")
        .arg(script)
        .output()
        .unwrap();
    let said = String::from_utf8_lossy(&ran.stdout).into_owned();
    let why = String::from_utf8_lossy(&ran.stderr);
    assert!(ran.status.success(), "{said}{why}");
    assert_eq!(said.matches("ok: ").count(), 8, "{said}");
}
