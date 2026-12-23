//! Permissions, isolation, revocation and atomicity, at the layer that enforces them.

mod common;

use common::{PASSWORD, World};
use feedme::page::PageRequest;
use feedme::service::auth::{Credential, authenticate, log_in};
use feedme::service::board::cards;
use feedme::service::events::{Filter, NewEvent};
use feedme::service::search::Entry;
use feedme::service::{Actor, Role, agents, events, members, search, tokens, users, workspaces};
use feedme::{Error, Language, Result};
use serde_json::json;

fn all() -> PageRequest {
    PageRequest::default()
}

fn code<T>(result: Result<T>) -> &'static str {
    match result {
        Ok(_) => "ok",
        Err(error) => error.code(),
    }
}

#[test]
fn each_role_does_what_it_may() {
    let w = World::new();
    let app = &w.app;
    let member = w.agent("casa", "member-agent", Role::Member).actor;
    let viewer = w.agent("casa", "viewer-agent", Role::Viewer).actor;
    let admin = w.agent("casa", "admin-agent", Role::Admin).actor;

    for actor in [&w.root, &w.ana, &w.rui, &member, &viewer, &admin] {
        assert_eq!(code(workspaces::get(app, actor, "casa")), "ok");
        assert_eq!(code(members::list(app, actor, "casa", &all())), "ok");
        assert_eq!(code(agents::list(app, actor, "casa", &all())), "ok");
        assert_eq!(
            code(events::list(app, actor, "casa", &Filter::default(), &all())),
            "ok"
        );
        assert_eq!(
            code(search::search(app, actor, "casa", "x", None, &all())),
            "ok"
        );
    }
    for actor in [&w.ana, &w.rui, &member, &viewer] {
        let role = Role::Viewer;
        for denied in [
            code(workspaces::rename(app, actor, "casa", "X")),
            code(members::set(app, actor, "casa", "outsider", role)),
            code(members::remove(app, actor, "casa", "rui")),
            code(agents::create(app, actor, "casa", "new", role)),
            code(agents::set_role(
                app,
                actor,
                "casa",
                "viewer-agent",
                Role::Admin,
            )),
            code(agents::deactivate(app, actor, "casa", "viewer-agent")),
            code(tokens::create(app, actor, "casa", "viewer-agent", "t")),
            code(tokens::list(app, actor, "casa", "viewer-agent", &all())),
            code(tokens::revoke(app, actor, "casa", "viewer-agent", "t")),
        ] {
            assert_eq!(denied, "forbidden");
        }
    }
    for actor in [&w.root, &admin] {
        assert_eq!(code(workspaces::rename(app, actor, "casa", "Casa 2")), "ok");
        assert_eq!(
            code(tokens::list(app, actor, "casa", "viewer-agent", &all())),
            "ok"
        );
    }
}

#[test]
fn only_instance_admins_create_users_and_workspaces() {
    let w = World::new();
    let admin_agent = w.agent("casa", "boss", Role::Admin).actor;
    let new = || users::NewUser {
        username: "novo".into(),
        display_name: None,
        password: PASSWORD.into(),
        is_admin: false,
    };
    for actor in [&w.ana, &w.outsider, &admin_agent] {
        assert_eq!(code(users::create(&w.app, actor, new())), "forbidden");
        assert_eq!(
            code(users::reset_password(&w.app, actor, "rui", PASSWORD)),
            "forbidden"
        );
        assert_eq!(
            code(workspaces::create(
                &w.app,
                actor,
                "x",
                "X",
                Language::English
            )),
            "forbidden"
        );
    }
    assert_eq!(code(users::create(&w.app, &w.root, new())), "ok");
    assert_eq!(code(users::create(&w.app, &w.root, new())), "conflict");
    assert_eq!(
        code(users::create_first_admin(&w.app, &Actor::System, new())),
        "conflict"
    );
}

#[test]
fn being_an_instance_admin_opens_no_workspace() {
    let w = World::new();
    members::set(&w.app, &w.root, "casa", "ana", Role::Admin).unwrap();
    members::remove(&w.app, &w.ana, "casa", "root").unwrap();
    assert_eq!(code(workspaces::get(&w.app, &w.root, "casa")), "not_found");
}

#[test]
fn an_agent_is_answered_for_by_a_user() {
    let w = World::new();
    let boss = w.agent("casa", "boss", Role::Admin).actor;
    let child = agents::create(&w.app, &boss, "casa", "child", Role::Member).unwrap();
    assert_eq!(Some(child.created_by.as_str()), w.root.id());
    let by_nobody = agents::create(&w.app, &Actor::System, "casa", "x", Role::Member);
    assert_eq!(code(by_nobody), "forbidden");
}

#[test]
fn workspaces_are_isolated() {
    let w = World::new();
    let app = &w.app;
    let ours = w.agent("casa", "ours", Role::Admin);
    let theirs = w.agent("loja", "theirs", Role::Admin);

    // Another workspace, and one that does not exist, look the same.
    for slug in ["loja", "missing"] {
        for actor in [&ours.actor, &w.ana, &w.outsider] {
            for hidden in [
                code(workspaces::get(app, actor, slug)),
                code(workspaces::rename(app, actor, slug, "X")),
                code(members::list(app, actor, slug, &all())),
                code(members::set(app, actor, slug, "ana", Role::Admin)),
                code(agents::list(app, actor, slug, &all())),
                code(agents::create(app, actor, slug, "spy", Role::Admin)),
                code(events::list(app, actor, slug, &Filter::default(), &all())),
                code(events::since(app, actor, slug, 0, 10)),
                code(events::latest_id(app, actor, slug)),
                code(search::search(app, actor, slug, "theirs", None, &all())),
            ] {
                assert_eq!(hidden, "not_found");
            }
        }
    }

    // Nor can the other's ids be reached through one's own workspace.
    let actor = &ours.actor;
    for hidden in [
        code(agents::get(app, actor, "casa", &theirs.id)),
        code(agents::set_role(
            app,
            actor,
            "casa",
            &theirs.id,
            Role::Viewer,
        )),
        code(agents::deactivate(app, actor, "casa", &theirs.id)),
        code(tokens::create(app, actor, "casa", &theirs.id, "x")),
        code(tokens::list(app, actor, "casa", &theirs.id, &all())),
        code(tokens::revoke(app, actor, "casa", "ours", &theirs.token_id)),
    ] {
        assert_eq!(hidden, "not_found");
    }

    let found = search::search(app, actor, "casa", "theirs", None, &all()).unwrap();
    assert!(found.items.is_empty());
    let filter = Filter {
        subject_id: Some(theirs.id.clone()),
        ..Filter::default()
    };
    assert!(
        events::list(app, actor, "casa", &filter, &all())
            .unwrap()
            .items
            .is_empty()
    );
    let mine = workspaces::list(app, actor, &all()).unwrap().items;
    assert_eq!(
        mine.iter().map(|w| w.slug.as_str()).collect::<Vec<_>>(),
        ["casa"]
    );
    assert!(
        workspaces::list(app, &w.outsider, &all())
            .unwrap()
            .items
            .is_empty()
    );

    // Instance-level events, such as users being created, are in no workspace's log.
    let log = events::list(app, &w.root, "casa", &Filter::default(), &all()).unwrap();
    assert!(log.items.iter().all(|event| event.subject.kind != "user"));
}

#[test]
fn revoking_a_token_ends_it_alone() {
    let w = World::new();
    let agent = w.agent("casa", "bot", Role::Member);
    let other = tokens::create(&w.app, &w.root, "casa", "bot", "other").unwrap();
    let log_in = |token: &str| authenticate(&w.app, &Credential::Token(token.into()));
    assert_eq!(log_in(&agent.token).unwrap(), agent.actor);

    tokens::revoke(&w.app, &w.root, "casa", "bot", &agent.token_id).unwrap();
    assert_eq!(code(log_in(&agent.token)), "unauthenticated");
    assert_eq!(log_in(&other.secret).unwrap(), agent.actor);

    // Again: fine, and no second event.
    let count = || w.count("SELECT count(*) FROM events WHERE verb = 'revoked'");
    tokens::revoke(&w.app, &w.root, "casa", "bot", &agent.token_id).unwrap();
    assert_eq!(count(), 1);
}

#[test]
fn deactivating_an_agent_ends_all_it_had() {
    let w = World::new();
    let agent = w.agent("casa", "bot", Role::Admin);
    agents::deactivate(&w.app, &w.root, "casa", "bot").unwrap();
    let credential = Credential::Token(agent.token);
    assert_eq!(code(authenticate(&w.app, &credential)), "unauthenticated");
    // Not even with an actor authenticated a moment earlier.
    assert_eq!(
        code(workspaces::get(&w.app, &agent.actor, "casa")),
        "not_found"
    );
    assert_eq!(
        code(tokens::create(&w.app, &w.root, "casa", "bot", "x")),
        "conflict"
    );
    let found = search::search(&w.app, &w.root, "casa", "bot", None, &all()).unwrap();
    assert!(found.items.is_empty());
}

#[test]
fn secrets_are_not_stored() {
    let w = World::new();
    let agent = w.agent("casa", "bot", Role::Member);
    let session = log_in(&w.app, "ana", PASSWORD, "test").unwrap();
    let file = common::all_bytes(w.dir.path());
    let stored = |text: &str| file.windows(text.len()).any(|part| part == text.as_bytes());
    // What is meant to be there is, so this looks in the right place.
    assert!(stored(&agent.token[..10]));
    for secret in [agent.token.as_str(), session.as_str(), PASSWORD] {
        assert!(!stored(secret), "a secret is in the database");
    }
}

#[test]
fn resetting_a_password_signs_out() {
    let w = World::new();
    let session = Credential::Session(log_in(&w.app, "ana", PASSWORD, "test").unwrap());
    assert_eq!(authenticate(&w.app, &session).unwrap(), w.ana);
    users::reset_password(&w.app, &Actor::System, "ana", "a brand new one").unwrap();
    assert_eq!(code(authenticate(&w.app, &session)), "unauthenticated");
    assert_eq!(
        code(log_in(&w.app, "ana", PASSWORD, "test")),
        "unauthenticated"
    );
    assert_eq!(code(log_in(&w.app, "ana", "a brand new one", "test")), "ok");
}

#[test]
fn expired_sessions_end() {
    let w = World::new();
    let session = Credential::Session(log_in(&w.app, "ana", PASSWORD, "test").unwrap());
    w.execute("UPDATE sessions SET expires_at = 1", []).unwrap();
    assert_eq!(code(authenticate(&w.app, &session)), "unauthenticated");
}

#[test]
fn a_workspace_keeps_an_admin() {
    let w = World::new();
    let demoted = members::set(&w.app, &w.root, "casa", "root", Role::Member);
    assert_eq!(code(demoted), "conflict");
    assert_eq!(
        code(members::remove(&w.app, &w.root, "casa", "root")),
        "conflict"
    );
    members::set(&w.app, &w.root, "casa", "ana", Role::Admin).unwrap();
    assert_eq!(code(members::remove(&w.app, &w.root, "casa", "root")), "ok");
}

#[test]
fn a_change_whose_event_fails_is_undone() {
    let w = World::new();
    w.raw_of("casa")
        .execute_batch(
            "CREATE TRIGGER broken BEFORE INSERT ON events WHEN new.subject_type = 'card'
             BEGIN SELECT RAISE(ABORT, 'broken'); END",
        )
        .unwrap();
    let new = cards::NewCard {
        title: "Card".into(),
        ..cards::NewCard::default()
    };
    let created = cards::create(&w.app, &w.ana, "casa", new);
    assert_eq!(code(created), "internal");
    assert_eq!(w.count("SELECT count(*) FROM cards"), 0);
    assert_eq!(w.count("SELECT count(*) FROM search_entries"), 0);

    // What the platform decides has its event in a task, which is one with the decision.
    w.raw()
        .execute_batch(
            "CREATE TRIGGER broken BEFORE INSERT ON tasks BEGIN SELECT RAISE(ABORT, 'broken'); END",
        )
        .unwrap();
    let created = agents::create(&w.app, &w.root, "casa", "bot", Role::Member);
    assert_eq!(code(created), "internal");
    assert_eq!(w.count("SELECT count(*) FROM agents"), 0);
}

#[test]
fn an_event_whose_change_fails_is_undone_and_not_announced() {
    let w = World::new();
    let before = w.count("SELECT count(*) FROM events");
    let casa = workspaces::get(&w.app, &w.ana, "casa").unwrap();
    let mut changes = w.app.changes(&casa.workspace.id);
    let failed: Result<()> = w.app.write(&w.ana, "casa", Role::Member, |tx, access| {
        tx.record(
            access,
            NewEvent {
                verb: "created",
                subject_type: "card",
                subject_id: "1",
                payload: json!({}),
            },
        )?;
        Err(Error::Conflict("too late".into()))
    });
    assert_eq!(code(failed), "conflict");
    assert_eq!(w.count("SELECT count(*) FROM events"), before);
    assert!(changes.try_recv().is_err());
}

#[test]
fn every_change_records_who_did_it() {
    let w = World::new();
    let agent = w.agent("casa", "bot", Role::Admin);
    agents::create(&w.app, &agent.actor, "casa", "child", Role::Viewer).unwrap();
    let log = events::list(&w.app, &w.rui, "casa", &Filter::default(), &all()).unwrap();
    let newest = &log.items[0];
    assert_eq!(
        (newest.verb.as_str(), newest.subject.kind.as_str()),
        ("created", "agent")
    );
    assert_eq!(
        (newest.actor.kind.as_str(), newest.actor.name.as_str()),
        ("agent", "bot")
    );
    assert_eq!(newest.payload, json!({ "name": "child", "role": "viewer" }));
}

#[test]
fn a_change_that_changes_nothing_records_nothing() {
    let w = World::new();
    w.agent("casa", "bot", Role::Member);
    let before = w.count("SELECT count(*) FROM events");
    let same = workspaces::rename(&w.app, &w.root, "casa", " Casa ").unwrap();
    assert_eq!(same.name, "Casa");
    members::set(&w.app, &w.root, "casa", "ana", Role::Member).unwrap();
    agents::set_role(&w.app, &w.root, "casa", "bot", Role::Member).unwrap();
    assert_eq!(w.count("SELECT count(*) FROM events"), before);
}

#[test]
fn the_log_is_append_only() {
    let w = World::new();
    assert!(w.execute("UPDATE events SET verb = 'x'", []).is_err());
    assert!(w.execute("DELETE FROM events", []).is_err());
}

#[test]
fn search_indexes_replaces_and_forgets() {
    let w = World::new();
    let put = |title: &str, body: &str| {
        w.app
            .write(&w.ana, "casa", Role::Member, |tx, access| {
                let entry = Entry {
                    kind: "page",
                    subject_id: "p1",
                    title,
                    body,
                };
                tx.index(access, entry)
            })
            .unwrap();
    };
    let find = |query: &str, kind| {
        search::search(&w.app, &w.rui, "casa", query, kind, &all())
            .unwrap()
            .items
    };
    put("Autenticação", "O login abre uma sessão");
    // Accents, case and an unfinished last word do not matter.
    assert_eq!(find("AUTENTICACAO sess", None).len(), 1);
    assert_eq!(find("login", Some("page")).len(), 1);
    assert!(find("login", Some("card")).is_empty());
    for odd in ["\"", "login\" OR *", "NEAR(", "title:x", ""] {
        find(odd, None);
    }

    put("Eventos", "Um log");
    assert!(find("login", None).is_empty());
    assert_eq!(find("log", None).len(), 1);

    w.app
        .write(&w.ana, "casa", Role::Member, |tx, access| {
            tx.unindex(access, "page", "p1")
        })
        .unwrap();
    assert!(find("log", None).is_empty());
}
