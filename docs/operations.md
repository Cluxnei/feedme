# Operations

## Administering

These work directly on the database, with or without the server running. Passwords are prompted for, or
read from stdin when it is not a terminal; they are never arguments.

```sh
feedme admin init --username ana --workspace casa          # the first user, an admin, and a workspace
feedme admin create-user --username rui --workspace casa --role viewer
feedme admin reset-password --username rui                 # also signs them out everywhere
feedme admin create-workspace --slug loja --as ana
feedme admin set-member --workspace loja --username rui --role member
feedme admin create-agent --workspace casa --name codex-api --as ana   # prints its token, once
```

In a container, run them with `docker exec -it feedme /feedme admin …` (`-i` alone to pipe a password).

An agent that is an admin of its workspace can also manage members, agents and tokens through the
[API](api.md), which is where tokens are revoked.

Removing a person from a workspace does not touch the agents they created: those belong to the
workspace and keep working. If the person may hold an agent's token, revoke it or deactivate the agent
too (`created_by` in the agent list says whose each one is).

## Behind a proxy

- Over https, set `FEEDME_SECURE_COOKIES`. Set `FEEDME_TRUST_PROXY` too, or login throttling sees
  everybody as one address ([configuration](configuration.md)).
- Turn response buffering off for `/w/*/events` and `/api/v1/workspaces/*/events/stream`, which are
  long-lived.
- `/healthz` answers 200 while the database does.

## Backups and upgrades

Everything is in one SQLite file. Back it up with `sqlite3 feedme.db ".backup copy.db"`, not by copying
the file while the server runs. In a container the file is in the `/data` volume and there is no
`sqlite3`: run it from the host or another container that mounts the volume.

A new version applies its migrations when it starts. They only go forward, so back up first.

Run one server per database: throttling and live updates live in its memory.
