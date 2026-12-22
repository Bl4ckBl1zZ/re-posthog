#!/usr/bin/env bash
# Breaks the disk log in one place at a time and checks that a test notices.
# Run from the repository root. It changes the sources and puts them back, so on
# the build machine run it in the lane's copy:
#   dev run a . -- bash crates/capture/tests/disk_log_mutants.sh [name...]
set -u
src=crates/capture/src/disk_log
backup=$(mktemp -d)
cp -r "$src" "$backup/disk_log"
restore() { cp -r "$backup/disk_log/." "$src/"; }
trap 'restore; rm -rf "$backup"' EXIT
missed=0
wanted=" $* "

# name, file, tests, code to replace, new code
mutant() {
    [[ $wanted == "  " || $wanted == *" $1 "* ]] || return 0
    restore
    if ! OLD=$4 NEW=$5 perl -0pi -e 'BEGIN { $n = 0 } $n += s/\Q$ENV{OLD}\E/$ENV{NEW}/; END { exit($n ? 0 : 1) }' "$src/$2"; then
        echo "STALE    $1: the code to replace is gone"
        missed=1
        return
    fi
    if ! cargo test -q -p app-capture --no-run 2>"$backup/build"; then
        echo "BROKEN   $1: does not compile"
        grep -m3 -A4 '^error' "$backup/build"
        missed=1
        return
    fi
    if timeout 120 cargo nextest run -p app-capture --no-fail-fast -E "$3" >"$backup/out" 2>&1; then
        echo "MISSED   $1"
        missed=1
    else
        echo "noticed  $1: $(grep -E '^ +(FAIL|TIMEOUT|SIG)' "$backup/out" | awk '{print $NF}' | sort -u | tr '\n' ' ')"
    fi
}

export DISK_LOG_CASES=${DISK_LOG_CASES:-100}
fast='test(unsynced) + test(faults::) + test(torn_tails) + test(cut_tail) + test(random_operations)'

if ! cargo nextest run -p app-capture --no-fail-fast >"$backup/out" 2>&1; then
    echo "The tests fail without a change, so this would prove nothing."
    grep -E 'FAIL|panicked' -A4 "$backup/out"
    exit 1
fi

mutant acknowledges_without_sync writer.rs "$fast" \
    'let synced = active.file.sync();' 'let synced: io::Result<()> = Ok(());'
mutant ignores_a_failed_sync writer.rs "$fast" \
    'if let Err(error) = synced {' 'if let Err(error) = synced.or(Ok::<(), io::Error>(())) {'
mutant goes_on_after_a_failed_sync stream.rs "$fast" \
    'let _ = self.0.set(message);' 'let _ = message;'
mutant new_segment_without_directory_sync writer.rs "$fast" \
    'self.shared.sync_dir().map_err(|_| Failed::ForGood)?;' ''
mutant keeps_the_rest_of_a_failed_write writer.rs "$fast" \
    'active.file.set_len(start)' 'Ok::<(), io::Error>(())'
mutant recovery_trusts_the_page_cache recovery.rs "$fast" \
    'rewrite(file, last_pos.min(end_pos), end_pos)?;' 'let _ = (rewrite, last_pos);'
mutant recovery_does_not_sync recovery.rs "$fast" \
    "rewrite(file, last_pos.min(end_pos), end_pos)?;
    file.sync()?;" 'rewrite(file, last_pos.min(end_pos), end_pos)?;'
mutant recovery_keeps_the_torn_tail recovery.rs "$fast" \
    'file.set_len(pos)?;' ''
mutant recovery_ignores_the_end_file recovery.rs 'test(corruption::)' \
    'recover_tail(&*file, last, known, used)?' 'recover_tail(&*file, last, Some(0), used)?'
mutant recovery_ignores_positions recovery.rs 'test(corruption::)' \
    'recover_tail(&*file, last, known, used)?' 'recover_tail(&*file, last, known, 0)?'
mutant new_stream_without_sync recovery.rs "$fast" \
    'fs.open_dir(&temporary)?.sync()?;' ''
mutant positions_without_sync positions.rs "$fast" \
    'self.file.sync().map_err(SaveError::Sync)?;' ''
mutant positions_overwrite_the_good_copy positions.rs "$fast" \
    'self.first = 1 - self.first;' ''
mutant positions_not_stored_again_at_open positions.rs "$fast" \
    'this.save(&copy.stored)?;' ''
mutant forgets_that_a_change_failed keeper.rs "$fast" \
    'if self.uncertain {' 'if false {'
mutant deletes_unread_segments stream.rs "$fast" \
    'oldest.end > passed' 'oldest.base > passed'
mutant deleted_segments_come_back recovery.rs "$fast" \
    'oldest.base < stored.first' 'oldest.base < 0 * stored.first'
mutant id_without_sync mod.rs "$fast" \
    "file.sync()?;
    fs.rename" 'fs.rename'
mutant accepts_a_wrong_checksum record.rs 'test(corruption::)' \
    '(crc32c::crc32c(&payload) == header.crc).then_some(payload)' 'Some(payload)'
mutant no_lock fs.rs 'test(second_process)' \
    'file.try_lock()?;' ''
mutant acknowledges_before_writing writer.rs 'test(kill_loses)' \
    'match self.store(&accepted) {' 'let mut offset = self.shared.state().end;
        for append in &mut accepted {
            let (unused, _) = oneshot::channel();
            let _ = std::mem::replace(&mut append.reply, unused).send(Ok(offset));
            offset += append.records.len() as Offset;
        }
        std::thread::sleep(Duration::from_millis(1));
        match self.store(&accepted) {'
mutant builds_the_token_from_the_new_id keeper.rs 'binary(disk_log)' \
    'return Ok(self.token(id, position.committed, requested));' \
    'let _ = id; return Ok(self.token(&self.id, position.committed, requested));'
mutant does_not_store_the_id_of_a_batch positions.rs 'binary(disk_log)' \
    'let id = &saved.prepared_under;' 'let id = "";'
mutant uses_the_old_id_for_new_batches mod.rs 'binary(disk_log)' \
    'if let Some(id) = read_line(fs, &root.join(ID))? {' \
    'if let Some(id) = read_line(fs, &root.join(COPY_OF))?.or(read_line(fs, &root.join(ID))?) {'
mutant reset_drops_the_token copy.rs 'binary(disk_log)' \
    'consumers.insert(name.to_owned(), to);' \
    'consumers.insert(name.to_owned(), Saved { prepared_under: "x".into(), ..to });'
mutant accepts_a_foreign_copy copy.rs 'binary(disk_log)' \
    'id.is_none() || id != copied_id' 'false'
mutant full_while_space_is_freed stream.rs 'test(space::)' \
    'return self.room(self.state().size());' 'return room;'
exit $missed
