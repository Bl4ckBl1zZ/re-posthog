# Release

One machine builds both images, without emulation: the compilers run on its own platform
and build for the other one ([Dockerfile](../Dockerfile)). It needs Docker with buildx, 4 GB
of memory for the build, and `qemu` in `binfmt_misc` to start the image of the other platform.

    tools/release                      # builds and tests analytics:amd64 and analytics:arm64
    tools/release arm64                # only one
    tools/release --push ghcr.io/bl4ckbl1zz/re-posthog:v0.2.0

On the machine for development, in a slot:

    git rev-parse HEAD > .commit
    dev run --mem 4 <lane> <worktree> -- tools/release

The worktree is copied when the job starts, so a job that waits can still get a newer commit.

The commit is in the label `org.opencontainers.image.revision`, in `GET /_health`, in the
menu of the account and in the first line of the log.

**Places of addresses.** The program has DB-IP City Lite in it: 125 MB, or 57 MB of what a server downloads for
each version. A new one comes each month, and its maker keeps only the last two. So before each release:

    tools/release --places             # month and checksum in the Dockerfile
    git commit -m 'Places of 2027-01' Dockerfile
    PLACES=yes tools/release

Without `PLACES=yes`, an image has none, which is fine for tests. `--push` refuses that, and one that is older than the last month. An old version can only be built again while the builder still
has its file in the cache.

Before `--push`, test the image that will be published:

| Test | Time |
|---|---|
| `deploy/test/page.sh <image>`: every command and file of [install.md](install.md) on an empty machine, taken from the page | 75 s |
| `deploy/test/real.sh <image>`: install, backup, restore, a new server | 2 min |
| `deploy/test/places.sh <image>`: countries and cities of a fresh install, and a file of the operator. For both images | 1 min |
| `deploy/test/update-real.sh <old image> <image>`: update under load, back, a migration that fails | 3 min |
| `deploy/test/log-real.sh <old image> <image>`: parts of the data that do not fit together | 3 min |
| `deploy/test/gap.sh <image>`: what real SDKs lose during a restart and an update, with and without the gate. Needs Node, Chromium and Python with `posthog` | 90 s |
| `deploy/test/full-disk.sh <image>`: full and broken disks. Needs `sudo` | 6 min |
| `deploy/test/dokploy-here.sh <image>`: a real Dokploy in a container. Not together with `full-disk.sh` | 6 min |
| `PART=tunnel deploy/test/dokploy-here.sh <image>`: the same for domains without HTTPS, as behind a Cloudflare Tunnel. With `TRAEFIK=v3.6.7` that version, not the one of the installer | 3 min |
| `deploy/test/hold.sh`: the labels for Traefik, with a real one. Needs no image of ours. With Traefik 3.6.7, and once more with `TRAEFIK=v3.8.0`. The labels of v0.1.0 and of the first v0.1.1 (f542c19f) fail: [why](operations.md#events-during-an-update-or-a-restart) | 6 min each |

`--push` needs the tag in this repository, both images built from its commit and tested, and
`docker login ghcr.io` with a token that may write packages (`write:packages`). It needs nothing of GitHub Actions. The workflow
`images.yml` does the same for a version tag, if GitHub runs it.
