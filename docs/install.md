# Install

You need a Linux server (x86-64 or arm64) with 2 CPUs, 4 GB of RAM and 20 GB of
free disk, and Docker 25 or newer with the Compose plugin
([instructions](https://docs.docker.com/engine/install/)).

## 1. Install
As root, or as a user who may use Docker. Replace the version and the address:

    git clone --branch v0.2.0 https://github.com/Bl4ckBl1zZ/re-posthog.git /opt/analytics
    cd /opt/analytics/deploy
    ./analytics install --url https://analytics.example.com

**No version is published yet.** v0.2.0 comes as a file for each architecture, and its source is the branch
`release-v0.2.0`; there is no tag. So clone with `--branch release-v0.2.0`, load the file, and name the image:

    docker load < analytics-arm64.tar.gz     # or amd64
    ./analytics install --image analytics:arm64 --url https://analytics.example.com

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
        reverse_proxy 127.0.0.1:8000 {
            # Holds requests while the app restarts, for an update for example.
            lb_try_duration 10s
            lb_try_interval 100ms
            # Docker opens the port before the app listens, so wait until it answers.
            health_uri /_health
            health_interval 250ms
        }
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

nginx cannot wait for an app that restarts, and server SDKs can lose events in that second.
If that matters, turn on the optional gate, a small Caddy in the stack, and use its address
in nginx: `./analytics install --gate 127.0.0.1:8001`. See
[operations.md](operations.md#events-during-an-update-or-a-restart).

### Client addresses
The app takes the client address from `X-Forwarded-For`, counted from its end:
`TRUSTED_PROXIES` is the number of proxies in front. The optional gate does not count. Anything a client writes into
that header itself stands further left and is ignored.

| Setup | `TRUSTED_PROXIES` in `.env` |
|---|---|
| One proxy on this server | `1`, the default |
| A CDN such as Cloudflare in front of that proxy | `2`, and let the proxy accept connections only from the CDN |
| A Cloudflare Tunnel to one proxy on this server, such as Traefik in Dokploy | `1`, and `CLIENT_IP_HEADER`: [Behind a Cloudflare Tunnel](#behind-a-cloudflare-tunnel) |
| No proxy, port open to others | `0`, which `install --bind 0.0.0.0:8000` sets |

The number is only safe if nobody can go around the proxies. So `install --gate` refuses an address that is not
`127.…` until `TRUSTED_PROXIES` is in `.env`: set it if your proxy is on another machine and nobody else reaches the gate. Never open port 8000
to the internet with a value above 0. Docker's published ports bypass `ufw`.

## 3. Countries and cities
Nothing to do: the image has a database that says where an address is, DB-IP City Lite of the month of the
release. It knows no codes of regions, so "Regions" in web analytics stays empty. Events that are stored
already get no place later.

You can use another one in MaxMind's format, for example GeoLite2 City of MaxMind, which has regions and needs a
free account. Copy it into the data of the app:

    app=$(docker ps -q --filter label=com.docker.compose.project=re-posthog --filter label=com.docker.compose.service=app)
    chmod 644 GeoLite2-City.mmdb
    docker cp GeoLite2-City.mmdb $app:/data/geoip.mmdb

Once, add `GEOIP_DATABASE=/data/geoip.mmdb` to `.env` and run `./analytics install`. The log then says "GeoIP
database loaded". Copy a new file there from time to time: the app takes it by itself. Backups do not have it. Your file
takes its own size of the app's memory, and twice that for some seconds when it changes. The built-in one stays on the
disk. If your file is missing or broken, the built-in one is used, and the log and the page "Instance" say so.

The built-in data is [IP Geolocation by DB-IP](https://db-ip.com), CC BY 4.0. Its licence asks for that link where
its data is shown: the app has it below maps and lists of countries and in the menu of the account. If you show places in a page of your
own, add it there.

## 4. Backups
Every night at 3:15, as root:

    echo '15 3 * * * root /opt/analytics/deploy/analytics backup >> /var/log/analytics-backup.log 2>&1' > /etc/cron.d/analytics

Set a copy to S3 in `.env` too: a backup on the same disk does not survive the
server. See [operations.md](operations.md#backups).

## Dokploy
Dokploy starts the stack, so do not run `install` or `update`. Tested with v0.31.

**First look at the version of Traefik.** Dokploy keeps the one it was installed with, also when Dokploy itself is updated:

    docker inspect -f '{{.Config.Image}}' dokploy-traefik

It must be 3.6 or later. With an older one, `TRAEFIK_HOST` does [nothing at all](operations.md#events-during-an-update-or-a-restart), so each
update loses events. A new Traefik stops all sites of the server for a moment, and can treat them in other ways: decide that apart from this.

**1. The image.** Two ways, if it is not public:
- *Without a registry.* On the machine with the image (for an ARM server the one for `arm64`), send it to the server:

      docker tag analytics:arm64 re-posthog:v0.2.0
      docker save re-posthog:v0.2.0 | gzip | ssh root@<server> 'gunzip | docker load'

  Then `ANALYTICS_IMAGE=re-posthog:v0.2.0`. Do this again for each version, shortly before you deploy it: the daily
  clean-up of Dokploy, if it is on, deletes images that no container uses.
- *With a registry.* Push the image from any machine: `docker login ghcr.io` with a token that may write packages, then
  `docker push`. In Dokploy, add `ghcr.io` under *Registry* with a token that may only read packages.

**2. The repository.** If it is private, make a key under *SSH Keys* in Dokploy and add its public half to the repository on
GitHub, under *Settings*, *Deploy keys*, without write access.

**3. The service.** Create a *Compose* service of the type *Docker Compose*. Under *Provider*, choose *Git* with
`git@github.com:<owner>/re-posthog.git` and that key, `release-v0.2.0` as the branch, and
`deploy/compose.yml` as the compose path.

**4. The settings,** under *Environment*. Make the secrets once, and keep a copy of all of it
somewhere else, since a backup has none of them:

    ANALYTICS_IMAGE=re-posthog:v0.2.0
    PUBLIC_URL=https://analytics.example.com
    TRAEFIK_HOST=analytics.example.com
    SECRET_KEY=            # openssl rand -base64 32
    POSTGRES_PASSWORD=     # openssl rand -hex 32, for each of these
    CLICKHOUSE_PASSWORD=
    CLICKHOUSE_READ_PASSWORD=
    BACKUP_DIR=/var/backups/analytics

**If a PostHog runs on this server, use a new name here, never its address:** `TRAEFIK_HOST` takes an address away from
whatever has it, as soon as you deploy. To do that on purpose, see [below](#an-address-that-another-product-has).

`BACKUP_DIR` must be an absolute path, another one for each installation: Dokploy
deletes its checkout on every deployment. More settings are in [.env.example](../deploy/.env.example).

**5. The domain,** under *Domains*: the same as in `TRAEFIK_HOST`, for the service `app`, port 8000, with HTTPS and
Let's Encrypt. Both are needed. The domain gets the certificate, and brings the app into the network of Traefik. The
requests go the way of `TRAEFIK_HOST`, which holds them while the app is replaced. With only the domain, each update
and restart loses events.

*If your domains in Dokploy have no HTTPS, since a Cloudflare Tunnel brings all requests,* this one gets none either, and two
more lines belong in the settings: [Behind a Cloudflare Tunnel](#behind-a-cloudflare-tunnel).

**6.** Press *Deploy*. The app is ready when `https://<domain>/_ready` says so. Then create the first account at once: it
manages the server.

**7.** Countries and cities work at once, since they are in the image. For a file of your own, do
[step 3](#3-countries-and-cities) in a terminal of the server, with the *App Name* of the service in place of `re-posthog`.
Then add `GEOIP_DATABASE=/data/geoip.mmdb` under *Environment* and deploy again.

Port 8000 of the server is taken on 127.0.0.1. If something else has it, set
`HTTP_BIND=127.0.0.1:8001`. The app is in the network that all stacks of Dokploy share.
A container there can reach it without the proxy and invent any client address, so run
only software there that you trust, or turn on *Isolated Deployment*.

### Behind a Cloudflare Tunnel
With a tunnel, visitors reach Cloudflare over HTTPS, and `cloudflared` on this server brings the requests to Traefik over plain
HTTP, to its entrypoint `web`. Domains in Dokploy then have *HTTPS* off. Add to the settings of step 4:

    TRAEFIK_HTTP_ENTRYPOINT=web
    CLIENT_IP_HEADER=CF-Connecting-IP

and keep `PUBLIC_URL` with `https://`, since that is what people open. In step 5, leave HTTPS off. A name in Cloudflare must lead to
the tunnel, as for your other domains there.

- Without the first line, `TRAEFIK_HOST` does nothing here: updates lose events, and an address that another product has does not
  move. **Do not use it for a domain with HTTPS**: its pages would then also come without HTTPS, and not be redirected.
- Without the second line, all visitors have the address of `cloudflared`: no countries, and one limit for all of them together. **Read first
  [who can invent an address](operations.md#behind-a-cloudflare-tunnel)**, and close ports 80 and 443 of the server if only the tunnel needs them.

**Tried on 2026-12-24** in a real Dokploy, with a small nginx in the place of `cloudflared`: events had the address of the visitor, and an address went
to this product and back, with a restart and a new version, without a failed request. **Not tried: a real Cloudflare Tunnel.**

### An address that another product has
So that the address of a PostHog in the same Dokploy goes to this app without a pause. Both run, and this app has a domain
of its own, as above.

1. In the environment of this service, set `TRAEFIK_HOST` and `PUBLIC_URL` to the address of the other product. Leave
   everything there as it is, also its domain. Press *Deploy*. From then on, this app gets all requests for the address, with
   the certificate that Traefik already has.
2. To go back, set both to the old values and deploy again. The other product answers again. Nothing was changed there.
3. *Not behind a tunnel,* where Cloudflare has the certificate. Before the certificate ends (Let's Encrypt gives 90 days), and when you do not want to go back: delete the domain at the
   other product, deploy it, then add the domain to the service `app` here, and deploy.

Tried in a real Dokploy, there and back twice, with 20 requests per second: none of 1,481 failed. With a
Traefik and a certificate authority for tests, it kept the certificate of the other product and asked for no new one.

`TRAEFIK_HOST` goes before every domain in Dokploy, whichever service has it. The address must point to
this server, and be a name, without a path.

### Backups
Under *Schedules*, add a job for the Dokploy server with the cron expression
`15 3 * * *` and this script. The name of the folder is the *App Name* of the service:

    #!/bin/bash
    cd /etc/dokploy/compose/<app name>/code/deploy
    ./analytics backup

*Run manually* tests it, and its log shows the result. All other commands work in the same
folder, in a terminal of the server (over SSH, or *Web Server*, *Terminal*). The
terminal of the app container has no shell. See [operations.md](operations.md).

    ./analytics status
    ./analytics backups
    ./analytics restore <backup> --keep-log

### Update, and back
1. Make a backup: run the job, or `./analytics backup`. Note its name.
2. Change the branch or tag of the repository and `ANALYTICS_IMAGE` to the new version. Press
   *Deploy*.
3. To go back, run `./analytics restore <backup> --with-version --keep-log`. Then set the
   old branch or tag and image in Dokploy too, and deploy.

In an installation without `TRAEFIK_HOST`, add it under *Environment* and deploy once. That replaces the
Postgres container too; events are kept on disk meanwhile. How long the app may be away, and what
this means for the memory of Traefik, is in
[operations.md](operations.md#events-during-an-update-or-a-restart).

Do not deploy while a restore is not finished. **Never let Dokploy delete unused volumes
while the stack is stopped**, or during a restore: that deletes all data, except for the
backups.

## Other panels
The same applies: an absolute `BACKUP_DIR`, all settings in the panel, updates in the
panel after a backup. If it does not write `.env` next to `compose.yml`, name the
project, as `docker compose ls` shows it:

    COMPOSE_PROJECT_NAME=myproject-abc123 ./analytics backup
