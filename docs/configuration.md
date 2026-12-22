# Configuration

`feedme serve` takes options or environment variables. `feedme admin` takes `--db` too.

| Option | Environment | Default | |
|---|---|---|---|
| `--db` | `FEEDME_DB` | `data/feedme.db` | The database file. In the image, `/data/feedme.db` |
| `--listen` | `FEEDME_LISTEN` | `127.0.0.1:3000` | In the image, `0.0.0.0:3000` |
| `--secure-cookies` | `FEEDME_SECURE_COOKIES` | off | **Set it when people reach feedme over https** |
| `--trust-proxy` | `FEEDME_TRUST_PROXY` | off | Read client addresses from `X-Forwarded-For`, for login throttling. Set it behind a reverse proxy, and only there |
| | `RUST_LOG` | `info` | Log filter |
