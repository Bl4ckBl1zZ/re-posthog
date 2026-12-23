#!/usr/bin/env bash
# Breaks the disk log in one place at a time and checks that a test notices.
# Run from the repository root. It changes the sources and puts them back, so on
# the build machine run it in the lane's copy:
#   dev run a . -- bash crates/capture/tests/disk_log_mutants.sh [name...]
# DISK_LOG_PART=2/8 runs the second of eight parts. Only the first part checks that
# the tests pass without a change.
set -u
src=crates/capture/src/disk_log
backup=$(mktemp -d)
cp -r "$src" "$backup/disk_log"
restore() { cp -r "$backup/disk_log/." "$src/"; }
trap 'restore; rm -rf "$backup"' EXIT
missed=0
wanted=" $* "
part=${DISK_LOG_PART:-1/1}
number=0
caught=0

# name, file, tests, code to replace, new code
mutant() {
    [[ $wanted == "  " || $wanted == *" $1 "* ]] || return 0
    number=$((number + 1))
    ((number % ${part#*/} == ${part%/*} % ${part#*/})) || return 0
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
    timeout 180 cargo nextest run -p app-capture --no-fail-fast -E "$3" >"$backup/out" 2>&1
    local result=$?
    # Without a summary of the tests nothing ran, whatever the exit code says.
    if ! grep -q 'Summary .* passed' "$backup/out"; then
        echo "UNKNOWN  $1: the tests did not run to the end, exit $result"
        missed=1
    elif [[ $result == 0 ]]; then
        echo "MISSED   $1"
        missed=1
    else
        caught=$((caught + 1))
        echo "noticed  $1: $(grep -E '^ +(FAIL|TIMEOUT|SIG)' "$backup/out" | awk '{print $NF}' | sort -u | tr '\n' ' ')"
    fi
}

export DISK_LOG_CASES=${DISK_LOG_CASES:-100}
fast='test(unsynced) + test(faults::) + test(torn_tails) + test(cut_tail) + test(random_operations)'

if [[ ${part%/*} == 1 ]] && ! cargo nextest run -p app-capture --no-fail-fast >"$backup/out" 2>&1; then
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
    'let slot = slots.iter().flatten().map(|end| end.offset).max();' 'let slot = Some(0); let _ = slots;'
mutant recovery_ignores_positions recovery.rs 'test(corruption::)' \
    'offset: used.max(stored.end).max(slot.unwrap_or(0)),' 'offset: slot.unwrap_or(used.min(0)),'
mutant new_stream_without_sync recovery.rs "$fast" \
    '    dir.sync()?;
    let root' '    let root'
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
    'oldest.base < stored.deleted' 'oldest.base < 0 * stored.deleted'
mutant id_without_sync mod.rs "$fast" \
    "file.sync()?;
    dir.rename(&temporary, name)" 'dir.rename(&temporary, name)'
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
    'return Ok(self.token(consumer, id, position.committed, requested));' \
    'let _ = id; return Ok(self.token(consumer, &self.id, position.committed, requested));'
mutant does_not_store_the_id_of_a_batch positions.rs 'binary(disk_log)' \
    'let id = &saved.prepared_under;' 'let id = "";'
mutant uses_the_old_id_for_new_batches mod.rs 'binary(disk_log)' \
    'if let Some(id) = read_line(&*fs.open_dir(root)?, ID)? {' \
    'let dir = fs.open_dir(root)?;
    if let Some(id) = read_line(&*dir, COPY_OF)?.or(read_line(&*dir, ID)?) {'
mutant reset_drops_the_token copy.rs 'binary(disk_log)' \
    'consumers.insert(name.to_owned(), to);' \
    'consumers.insert(name.to_owned(), Saved { prepared_under: "x".into(), ..to });'
mutant accepts_a_foreign_copy copy.rs 'binary(disk_log)' \
    'id.is_none() || id != copied_id' 'false'
mutant full_while_space_is_freed stream.rs 'test(space::)' \
    'return self.room(self.state().size());' 'return room;'
# The directory or a file goes away.
mutant ignores_a_moved_directory writer.rs 'test(place::)' \
    'links > 0 && self.shared.is_in_place()?' 'links > 0'
mutant ignores_a_deleted_segment writer.rs 'test(place::)' \
    'links > 0 && self.shared.is_in_place()?' 'links < 9 && self.shared.is_in_place()?'
mutant commits_in_a_moved_directory keeper.rs 'test(place::)' \
    'self.file.exists()? && self.shared.is_in_place()?' 'self.file.exists()?'
mutant one_read_error_is_a_loss patience.rs 'test(place::)' \
    'since.elapsed() >= self.limit' 'since.elapsed() >= self.limit.min(Duration::ZERO)'
mutant a_read_error_is_never_a_loss patience.rs 'test(place::)' \
    'since.elapsed() >= self.limit' 'since.elapsed() >= self.limit.max(Duration::MAX)'
mutant cuts_what_it_cannot_read recovery.rs 'test(place::)' \
    'let unreadable = scanner.unreadable;' 'let unreadable = scanner.unreadable && false;'
mutant trusts_half_an_end_file recovery.rs 'test(place::)' \
    'maybe_more: slots.contains(&None)' 'maybe_more: slots == [None; 2]'
mutant writes_through_a_hard_link recovery.rs 'test(place::)' \
    'shared.links()? <= 1' 'shared.links()? <= 9'
mutant drops_segments_that_come_back recovery.rs 'test(place::)' \
    'stored.deleted < kept && kept <= waiting' 'stored.deleted < kept && waiting <= Offset::MAX'
# Deleting, space and time.
mutant hides_failed_deletes stream.rs 'test(space::)' \
    'self.counters.delete_problem.set(what);' 'let _ = what;'
mutant forgets_a_failed_delete stream.rs 'test(space::)' \
    'self.counters.delete_problem.set(what);' \
    'self.counters.delete_problem.set(what); self.state().deleting = None;'
mutant hides_failed_writes writer.rs 'test(space::) + test(faults::)' \
    'self.shared.counters.write_problem.set(what);
            return' 'let _ = what; return'
mutant refused_is_not_full writer.rs 'test(space::)' \
    'shared.set_refused(true);' ''
mutant forgets_the_running_time recovery.rs 'test(space::)' \
    'Running::new(running.max().unwrap_or(0))' 'Running::new(0 * running.max().unwrap_or(0))'
mutant running_time_is_only_in_records writer.rs 'test(space::)' \
    'running: self.shared.running.ms(),
        };' 'running: 0,
        };'
mutant deletes_before_the_position_is_durable keeper.rs 'test(space::)' \
    'self.uncertain = true;' 'self.uncertain = true;
        for (name, saved) in &stored.consumers {
            let floor = saved.position.committed;
            self.shared.state().floors.insert(name.clone(), floor);
        }'
mutant forgets_where_a_reset_goes keeper.rs 'test(space::)' \
    'let lower = requested.min(*floor.get());' 'let lower = *floor.get();'
mutant does_not_sync_deletions stream.rs 'test(space::) + test(faults::)' \
    'self.sync_dir().is_ok()' 'true'
mutant deletes_out_of_order stream.rs 'test(space::)' \
    'let _deleting = lock(&self.deleting);' ''
mutant only_one_thread_sees_a_failed_sync stream.rs 'test(a_failed_deletion)' \
    'if let Some(why) = self.failure.get() {' 'if let Some(why) = None::<&str> {'
mutant deleted_while_reading_is_lost stream.rs 'test(space::)' \
    'if file.is_err() && self.state().first > batch.next {' 'if false {'
mutant deletes_what_one_consumer_still_needs stream.rs 'test(a_short_stress)' \
    'self.floors.values().copied().min()' 'self.floors.values().copied().max()'
mutant deletes_a_segment_too_much stream.rs 'test(a_short_stress)' \
    'oldest.end > passed' 'oldest.base >= passed'
# Recovery.
mutant end_file_before_the_sync writer.rs "$fast + test(a_restart_and)" \
    'let synced = active.file.sync();' \
    'let _ = self.end_file.write(End { offset: first + u64::from(count), running });
        let synced = active.file.sync();'
mutant hides_damage_without_an_end recovery.rs 'test(corruption::)' \
    'if maybe_more && damaged {' 'if false && maybe_more && damaged {'
mutant accepts_foreign_offsets record.rs 'test(corruption::)' \
    ' && header.offset < self.end' ''
mutant overwrites_the_newest_positions_last positions.rs "$fast + test(a_restart_and)" \
    'Ordering::Equal if a.second => (0, a)' 'Ordering::Equal if a.second => (1, a)'
mutant rewrites_only_the_last_record recovery.rs "$fast + test(a_restart_and)" \
    'if last.is_none_or(|last| last.group() != header.group()) {' \
    'if last.is_none_or(|last| last != header) {'
mutant new_stream_without_root_sync recovery.rs "$fast" \
    'root.rename(&temporary, name)?;
    root.sync()' 'root.rename(&temporary, name)'
mutant new_directory_without_sync mod.rs "$fast + test(a_restart_and)" \
    'fs.open_dir(parent)?.sync()?;' 'let _ = parent;'
mutant id_without_directory_sync mod.rs "$fast + test(a_restart_and)" \
    'dir.rename(&temporary, name)?;
    dir.sync()' 'dir.rename(&temporary, name)'
mutant names_are_not_synced_at_open mod.rs "$fast + test(a_restart_and)" \
    'fs.open_dir(root)?.sync()?;
        let failure' 'let failure'
mutant unlocks_too_early mod.rs 'test(faults::)' \
    '    id: String,
    failure: Arc<Failure>,
    queue_bytes: u64,
    streams: Vec<StreamLog>,
    /// The last field, so it is released after the threads have stopped.
    _lock: Box<dyn Send + Sync>,' '    _lock: Box<dyn Send + Sync>,
    id: String,
    failure: Arc<Failure>,
    queue_bytes: u64,
    streams: Vec<StreamLog>,'
mutant ignores_a_failed_sync_of_the_end writer.rs 'test(faults::)' \
    'self.shared.failure.set(what, &error);
        }
    }' 'let _ = (what, error);
        }
    }'
mutant reset_ignores_the_batch copy.rs 'binary(disk_log)' \
    '[Some(to.position.committed), to.position.prepared]' '[Some(to.position.committed), None]'
mutant consumers_share_a_token keeper.rs 'binary(disk_log)' \
    'format!("{id}:{stream}:{}:{start}-{end}", consumer.name())' \
    '{ let _ = consumer; format!("{id}:{stream}:ingest:{start}-{end}") }'
echo "part $part done, $caught noticed, missed=$missed"
exit $missed
