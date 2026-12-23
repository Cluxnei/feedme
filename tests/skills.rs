//! The skills in skills/, which people install in their own agents: the front matter that every client can
//! read, and that each tool, argument and command they name exists.

mod common;

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::process::Command;

use axum::http::{Request, header};
use common::{World, text};
use feedme::service::Role;
use serde_json::{Value, json};

struct Skill {
    name: String,
    fields: Vec<(String, String)>,
    body: String,
}

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn skills() -> Vec<Skill> {
    let mut skills: Vec<Skill> = std::fs::read_dir(root().join("skills"))
        .unwrap()
        .map(|entry| {
            let entry = entry.unwrap();
            let name = entry.file_name().into_string().unwrap();
            // Windows may check it out with \r\n.
            let whole = std::fs::read_to_string(entry.path().join("SKILL.md"))
                .unwrap_or_else(|error| panic!("skills/{name}/SKILL.md: {error}"))
                .replace("\r\n", "\n");
            let (front, body) = whole
                .strip_prefix("---\n")
                .and_then(|rest| rest.split_once("\n---\n"))
                .unwrap_or_else(|| panic!("{name}: no front matter"));
            let fields = front
                .lines()
                .map(|line| {
                    let (key, value) = line
                        .split_once(": ")
                        .unwrap_or_else(|| panic!("{name}: not a `key: value` line: {line}"));
                    (key.into(), value.into())
                })
                .collect();
            Skill {
                name,
                fields,
                body: body.into(),
            }
        })
        .collect();
    skills.sort_by(|a, b| a.name.cmp(&b.name));
    assert!(!skills.is_empty());
    skills
}

/// https://agentskills.io/specification, and within it only what needs no quotes in YAML: one line a field.
#[test]
fn front_matter_is_what_every_client_reads() {
    for Skill { name, fields, .. } in skills() {
        let of = |key: &str| {
            let mut values = fields.iter().filter(|(k, _)| k == key).map(|(_, v)| v);
            let value = values.next().unwrap_or_else(|| panic!("{name}: no {key}"));
            assert!(values.next().is_none(), "{name}: two of {key}");
            value
        };
        assert_eq!(of("name"), &name, "the name is the folder's");
        assert!(name.len() <= 64);
        assert!(
            name.split('-').all(|part| !part.is_empty()
                && part
                    .chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit())),
            "{name}: lowercase words with one hyphen between them"
        );
        let description = of("description");
        assert!(description.chars().count() <= 1024, "{name}: too long");
        assert!(description.contains("Use "));
        for (key, value) in &fields {
            assert!(
                ["name", "description", "license"].contains(&key.as_str()),
                "{name}: {key} is not in the specification, or has no test here"
            );
            assert!(
                !value.contains(": ")
                    && !value.contains(" #")
                    && !value.ends_with(':')
                    && value.starts_with(|c: char| c.is_ascii_alphanumeric())
                    && value.trim() == value,
                "{name}: YAML would read {key} as something else"
            );
        }
    }
}

/// Every name in the definitions of the tools: theirs, their arguments' and the values of these.
fn names(value: &Value, found: &mut BTreeSet<String>) {
    match value {
        Value::Object(object) => {
            for (key, value) in object {
                if key == "properties" {
                    found.extend(value.as_object().unwrap().keys().cloned());
                }
                if key == "name" || key == "enum" || key == "const" {
                    let values = value.as_array().cloned().unwrap_or(vec![value.clone()]);
                    found.extend(values.iter().filter_map(|v| v.as_str().map(String::from)));
                }
                names(value, found);
            }
        }
        Value::Array(items) => items.iter().for_each(|item| names(item, found)),
        _ => {}
    }
}

/// What is `between backticks` in a paragraph.
fn spans(body: &str) -> Vec<String> {
    let mut spans = Vec::new();
    for (at, part) in body.split("```").enumerate() {
        if at % 2 == 0 {
            // A span may go on in the next line.
            let words = part.split_whitespace().collect::<Vec<_>>().join(" ");
            spans.extend(words.split('`').skip(1).step_by(2).map(String::from));
        }
    }
    spans
}

#[tokio::test]
async fn names_only_tools_and_arguments_that_exist() {
    let w = World::new();
    let agent = w.agent("casa", "bot", Role::Member);
    let request = Request::builder()
        .method("POST")
        .uri("/mcp")
        .header(header::HOST, "feedme.example.com")
        .header(header::AUTHORIZATION, format!("Bearer {}", agent.token))
        .header(header::CONTENT_TYPE, "application/json")
        .header(header::ACCEPT, "application/json, text/event-stream")
        .body(
            json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" })
                .to_string()
                .into(),
        )
        .unwrap();
    let answer: Value = serde_json::from_str(&text(w.send(request).await).await).unwrap();
    let mut known = BTreeSet::from(["feedme".to_string()]);
    names(&answer["result"]["tools"], &mut known);
    assert!(known.contains("claim_card") && known.contains("lease_seconds"));

    let mut tools = 0;
    for skill in skills() {
        for span in spans(&skill.body) {
            if span.chars().all(|c| c.is_ascii_lowercase() || c == '_') {
                assert!(
                    known.contains(&span),
                    "{}: `{span}` is no tool, nor an argument of one",
                    skill.name
                );
                tools += 1;
            }
        }
    }
    assert!(
        tools > 20,
        "only {tools} were found: is the test reading them?"
    );
}

/// The words of a line of shell, one list for each command in it.
fn commands(line: &str) -> Vec<Vec<String>> {
    let mut commands = vec![Vec::new()];
    let (mut word, mut quote) = (None::<String>, None);
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        match (quote, c) {
            (Some(q), _) if c == q => quote = None,
            (Some(_), _) => word.get_or_insert_default().push(c),
            (None, '"' | '\'') => {
                word.get_or_insert_default();
                quote = Some(c);
            }
            (None, '#') if word.is_none() => break,
            (None, ' ' | ';') => {
                commands.last_mut().unwrap().extend(word.take());
                if c == ';' {
                    commands.push(Vec::new());
                }
            }
            // The text that follows is not the command's words.
            (None, '<') if chars.peek() == Some(&'<') => break,
            (None, _) => word.get_or_insert_default().push(c),
        }
    }
    commands.last_mut().unwrap().extend(word);
    commands
}

#[test]
fn names_only_commands_that_exist() {
    let mut checked = 0;
    for skill in skills() {
        let mut lines = spans(&skill.body);
        for block in skill.body.split("```sh\n").skip(1) {
            let block = block.split("```").next().unwrap();
            lines.extend(block.lines().map(String::from));
        }
        for command in lines.iter().flat_map(|line| commands(line)) {
            if command.first().is_none_or(|word| word != "feedme") || command.len() == 1 {
                continue;
            }
            // With --help nothing runs, but an unknown command, option or argument is still refused.
            let ran = Command::new(env!("CARGO_BIN_EXE_feedme"))
                // N stands for a version, and must be a number to be let in.
                .args(command[1..].iter().map(|w| if w == "N" { "7" } else { w }))
                .arg("--help")
                .output()
                .unwrap();
            assert!(
                ran.status.success(),
                "{}: {}\n{}",
                skill.name,
                command.join(" "),
                String::from_utf8_lossy(&ran.stderr)
            );
            checked += 1;
        }
    }
    assert!(
        checked > 20,
        "only {checked} were found: is the test reading them?"
    );
}

/// The Claude Code plugin is the folder of the skills, whole.
#[test]
fn the_plugin_has_every_skill() {
    let file = root().join(".claude-plugin/marketplace.json");
    let marketplace: Value = serde_json::from_str(&std::fs::read_to_string(file).unwrap()).unwrap();
    assert_eq!(marketplace["name"], "feedme");
    let plugins = marketplace["plugins"].as_array().unwrap();
    assert_eq!(plugins.len(), 1);
    assert_eq!(plugins[0]["name"], "feedme");
    assert_eq!(plugins[0]["source"], "./skills");
    assert_eq!(plugins[0]["skills"], json!(["./"]));
}
