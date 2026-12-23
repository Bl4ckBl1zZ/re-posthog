#!/usr/bin/env bash
# Copy to S3, loss of the server with its backup folder, restore from S3.
source "$(dirname "$0")/lib.sh"
begin s3 22440
rclone=$(sed -n 's/^RCLONE=//p' "$DIR/backup.sh")
mkdir -p "$WORK/s3/bucket"
S3=$(docker run -d --rm --label job=rewrite --label lane=pack --memory 300m -v "$WORK/s3:/s3" "$rclone" \
  serve s3 --dir-cache-time 1s --auth-key key,secret --addr :9000 /s3)
export BACKUP_S3_BUCKET=bucket BACKUP_S3_ACCESS_KEY=key BACKUP_S3_SECRET_KEY=secret BACKUP_S3_KEEP=2 BACKUP_KEEP=1
BACKUP_S3_ENDPOINT=http://$(docker inspect -f '{{.NetworkSettings.Networks.bridge.IPAddress}}' "$S3"):9000
export BACKUP_S3_ENDPOINT

analytics install --image standin:1 --bind "127.0.0.1:$PORT" > "$WORK/out" 2>&1 || { cat "$WORK/out"; fail install; }
there=$WORK/s3/bucket/analytics
# An upload that was interrupted.
mkdir -p "$there/20200101T000000Z"
echo x > "$there/20200101T000000Z/postgres.dump"
for _ in 1 2 3; do
  load "$WORK/acked" > /dev/null & loader=$!
  sleep 2
  kill "$loader"; wait "$loader"
  analytics backup > "$WORK/out" 2>&1 || { cat "$WORK/out"; fail backup; }
done
id=$(last_backup)
[[ $(find "$there" -maxdepth 1 -name '2*Z' | wc -l) == 2 && -s $there/$id/SHA256SUMS ]] || fail 'retention on S3'
find "$there/recordings" -type f -printf '%P\n' | sort > "$WORK/there"
cat "$there"/2*Z/recordings.tsv | awk '{ print substr($1, 1, 2) "/" $1 }' | sort -u | cmp - "$WORK/there" || fail 'recordings on S3'
check 'copies on S3, retention, interrupted uploads'

(cd "$there" && find . | sort) > "$WORK/files"
# The files belong to the container that serves them.
on_s3() { docker exec "$S3" sh -c "cd /s3/bucket/analytics && $1"; sleep 2; }
on_s3 "cp owner /tmp/owner && echo another > owner"
refuses 'another installation' "$DIR/analytics" backup
on_s3 "cp /tmp/owner owner && cp -r $id 29990101T000000Z"
refuses 'clock' "$DIR/analytics" backup
on_s3 "rm -r 29990101T000000Z"
(cd "$there" && find . | sort) | cmp - "$WORK/files" || fail 'files on S3 were changed'
check 'S3 refuses another installation and a wrong clock'

# An error in the list must not look like "nobody uses this yet".
# shellcheck disable=SC2016
wrap_docker 'case "$*" in *" lsf "*"/owner"*) echo "planted failure" >&2; exit 1;; esac'
if with_wrapped backup > "$WORK/out" 2>&1; then fail 'went on after a failed list'; fi
grep -q 'cannot list' "$WORK/out" || { cat "$WORK/out"; fail 'wrong error'; }
sleep 2
(cd "$there" && find . | sort) | cmp - "$WORK/files" || fail 'files on S3 were changed'
check 'a failed list stops the upload'

# The new server has the old .env and nothing else.
destroy
sed -i '/^BACKUP_DIR=/d' "$DIR/.env"
echo "BACKUP_DIR=$DIR/new-backups" >> "$DIR/.env"
analytics install > "$WORK/out" 2>&1 || { cat "$WORK/out"; fail 'install after the loss'; }
# Still empty, it must not push out the good backups.
refuses 'another installation' "$DIR/analytics" backup
sleep 2
(cd "$there" && find . | sort) | cmp - "$WORK/files" || fail 'a new server changed the backups'
analytics backups | grep -q "^$id  only on S3" || fail 'the backup on S3 is not in the list'
check 'a new server with the old .env deletes nothing'
# shellcheck disable=SC2016
wrap_docker 'case "$*" in *"/recordings /backups/recordings"*) echo "planted failure" >&2; exit 1;; esac'
if with_wrapped restore "$id" --yes > "$WORK/out" 2>&1; then fail 'restores half a download'; fi
grep -q 'planted failure' "$WORK/out" || { cat "$WORK/out"; fail 'did not fail at the recordings'; }
analytics backups | grep -q "^$id  only on S3" || fail 'half a download counts as a backup'
quietly analytics restore "$id" --yes
exactly_once
stored "$WORK/acked"
[[ -z $(docker run --rm --label job=rewrite --label lane=pack --memory 100m -v "$DIR/new-backups:/b" --entrypoint find "$POSTGRES_IMAGE" /b -type f -perm /077) ]] ||
  { docker run --rm --label job=rewrite --label lane=pack --memory 100m -v "$DIR/new-backups:/b" --entrypoint find "$POSTGRES_IMAGE" /b -perm /077 -ls | head; fail 'others can read the downloaded backup'; }
# Damaged here, but good on S3.
docker run --rm --label job=rewrite --label lane=pack --memory 100m -v "$DIR/new-backups:/b" --entrypoint sh "$POSTGRES_IMAGE" -c "echo x >> /b/$id/postgres.dump"
quietly analytics restore "$id" --yes
exactly_once
# From now on, this server is the installation that those backups belong to.
sleep 1
quietly analytics backup
check "restore from S3: all $(wc -l < "$WORK/acked") events"
