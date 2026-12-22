#!/usr/bin/env bash
# Copy to S3, loss of the server with its backup folder, restore from S3.
source "$(dirname "$0")/lib.sh"
begin s3 22440
rclone=$(sed -n 's/^RCLONE=//p' "$DIR/backup.sh")
mkdir -p "$WORK/s3/bucket"
S3=$(docker run -d --rm --label job=rewrite --label lane=pack --memory 300m -v "$WORK/s3:/s3" "$rclone" \
  serve s3 --auth-key key,secret --addr :9000 /s3)
export BACKUP_S3_BUCKET=bucket BACKUP_S3_ACCESS_KEY=key BACKUP_S3_SECRET_KEY=secret BACKUP_S3_KEEP=2 BACKUP_KEEP=1
BACKUP_S3_ENDPOINT=http://$(docker inspect -f '{{.NetworkSettings.Networks.bridge.IPAddress}}' "$S3"):9000
export BACKUP_S3_ENDPOINT

analytics install --image standin:1 --bind "127.0.0.1:$PORT" > "$WORK/out" 2>&1 || { cat "$WORK/out"; fail install; }
for _ in 1 2 3; do
  load "$WORK/acked" > /dev/null & loader=$!
  sleep 2
  kill "$loader"; wait "$loader"
  analytics backup > "$WORK/out" 2>&1 || { cat "$WORK/out"; fail backup; }
done
[[ $(find "$WORK/s3/bucket/analytics" -maxdepth 1 -name '2*Z' | wc -l) == 2 ]] || fail 'retention on S3'
find "$WORK/s3/bucket/analytics/recordings" -type f -printf '%P\n' | sort > "$WORK/there"
cat "$WORK"/s3/bucket/analytics/2*Z/recordings.sha256 | cut -c 67- | sort -u | cmp - "$WORK/there" || fail 'recordings on S3'
id=$(analytics backups | cut -d' ' -f1)
# The new server has the old .env and nothing else.
destroy
sed -i '/^BACKUP_DIR=/d' "$DIR/.env"
echo "BACKUP_DIR=$DIR/new-backups" >> "$DIR/.env"
analytics install > "$WORK/out" 2>&1 || { cat "$WORK/out"; fail 'install after the loss'; }
analytics restore "$id" --yes > "$WORK/out" 2>&1 || { cat "$WORK/out"; fail restore; }
drained
stored "$WORK/acked"
check "restore from S3: all $(wc -l < "$WORK/acked") events"
