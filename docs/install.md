# Install

You need a Linux server (x86-64 or arm64) with 2 CPUs, 4 GB of RAM and 20 GB of
free disk, and Docker 25 or newer with the Compose plugin
([instructions](https://docs.docker.com/engine/install/)).

## 1. Install
As root, or as a user who may use Docker. Replace the version and the address:

    git clone --branch v0.1.0 https://github.com/Bl4ckBl1zZ/re-posthog.git /opt/analytics
    cd /opt/analytics/deploy
    ./analytics install --url https://analytics.example.com

While the repository and its images are private, `git clone` asks for a login, and
Docker needs one too: `docker login ghcr.io`, with a token that may read packages.

The command checks Docker, CPU, RAM, disk, port and clock, writes new secrets to
`.env`, starts the three services and waits until they work. You can run it again
at any time, for example after changing `.env`. If port 8000 is taken, add
`--bind 127.0.0.1:8001`.

**Copy `.env` to a safe place now.** Backups leave it out on purpose. Without its
`SECRET_KEY`, a restore cannot bring back second factors and encrypted flag payloads.

## 2. Reverse proxy
The app only listens on 127.0.0.1. A proxy on the same server adds TLS. With
[Caddy](https://caddyserver.com/docs/install), this is the whole `/etc/caddy/Caddyfile`:

    analytics.example.com {
        reverse_proxy 127.0.0.1:8000
    }

With nginx, inside the `server` block that has your certificate:

    client_max_body_size 64m;
    location / {
        proxy_pass http://127.0.0.1:8000;
        proxy_http_version 1.1;
        proxy_set_header Host $host;
        proxy_set_header X-Forwarded-For $proxy_add_x_forwarded_for;
        proxy_set_header X-Forwarded-Proto $scheme;
        proxy_buffering off;
        proxy_read_timeout 300s;
    }

### Client addresses
The app takes the client address from `X-Forwarded-For`, counted from its end:
`TRUSTED_PROXIES` is the number of proxies in front. Anything a client writes into
that header itself stands further left and is ignored.

| Setup | `TRUSTED_PROXIES` in `.env` |
|---|---|
| One proxy on this server | `1`, the default |
| A CDN such as Cloudflare in front of that proxy | `2`, and let the proxy accept connections only from the CDN |
| No proxy, port open to others | `0`, which `install --bind 0.0.0.0:8000` sets |

The number is only safe if nobody can go around the proxies. Never open port 8000
to the internet with a value above 0. Docker's published ports bypass `ufw`.

## 3. Backups
Every night at 3:15, as root:

    echo '15 3 * * * root /opt/analytics/deploy/analytics backup >> /var/log/analytics-backup.log 2>&1' > /etc/cron.d/analytics

Set a copy to S3 in `.env` too: a backup on the same disk does not survive the
server. See [operations.md](operations.md#backups).

## Dokploy and similar panels
The panel starts the stack, so do not run `install`.

1. Create a Compose service from this repository with the path
   `deploy/compose.yml`, at a version tag.
2. Fill in the environment from `deploy/.env.example`. Set `BACKUP_DIR` to an
   absolute path such as `/var/backups/myproject`: panels replace their checkout on
   every deployment, and a relative folder would go with it. Every installation needs
   its own folder.
3. Point the domain at service `app`, port 8000. The panel's proxy then reaches it
   over a Docker network, and other containers in that network can too, with any
   `X-Forwarded-For` they like. Share it only with containers you trust.
4. If two stacks need port 8000 on this server, set `HTTP_BIND=127.0.0.1:8001`.

Do not run `update` here; change the image and the tag in the panel, after a backup.
The other commands work from a checkout on the server, with the project name that
`docker compose ls` shows:

    COMPOSE_PROJECT_NAME=myproject-abc123 ./analytics backup
