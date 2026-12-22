# Configuration

`feedme serve` takes options or environment variables. `feedme admin` takes `--db` too.

| Option | Environment | Default | |
|---|---|---|---|
| `--db` | `FEEDME_DB` | `data/feedme.db` | The database file. In the image, `/data/feedme.db` |
| `--listen` | `FEEDME_LISTEN` | `127.0.0.1:3000` | In the image, `0.0.0.0:3000` |
| `--secure-cookies` | `FEEDME_SECURE_COOKIES` | off | **Set it when people reach feedme over https** |
| `--trust-proxy` | `FEEDME_TRUST_PROXY` | off | Read client addresses from `X-Forwarded-For`, for login throttling. Set it behind a reverse proxy, and only there |
| `--max-file-mb` | `FEEDME_MAX_FILE_MB` | `10` | The most that one attached file can have, from 1 to 100. A reverse proxy has a limit too: give it four times this and 1 MB, for the images of a comment |
| `--max-files-total-mb` | `FEEDME_MAX_FILES_TOTAL_MB` | `1024` | The most that a workspace's files can have together. `0` takes none. [Every backup has them all](operations.md#files-and-disk) |
| | `RUST_LOG` | `info` | Log filter |

`feedme mcp`, the [bridge for agents](mcp.md#clients-that-only-run-commands), runs beside the agent and
takes only these, as do the [agents' commands](cli.md):

| Option | Environment | |
|---|---|---|
| `--url` | `FEEDME_URL` | The server's address, without `/mcp` |
| | `FEEDME_TOKEN` | The agent's token. Not an option, since other users of the machine can see those |
| `--allow-http` | `FEEDME_ALLOW_HTTP` | Allow plain `http://` to another machine, where the token can be read on the way |
| | `FEEDME_CONFIG` | The file that `feedme login` writes, read for what is not set above |
