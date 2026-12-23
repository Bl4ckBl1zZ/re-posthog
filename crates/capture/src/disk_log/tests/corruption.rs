//! Damage at every byte: nothing else is lost, everything lost is reported, and no
//! offset is used again.

use app_core::log::{Consumer, DurableLog, Entry, LogError, Offset, Start, Stream};
use bytes::Bytes;

use super::super::record::{HEADER, Header};
use super::super::{Config, DiskLog};
use super::model::{open, small};
use super::sim::SimFs;
use Stream::Events;

const CONFIG_SEGMENT: u64 = 1 << 20;

fn config() -> Config {
    Config {
        segment_bytes: CONFIG_SEGMENT,
        ..small()
    }
}

fn record(n: u64) -> Bytes {
    Bytes::from(format!(
        "record {n} {}",
        "x".repeat(usize::try_from(n * 3).unwrap())
    ))
}

fn segments(fs: &SimFs) -> Vec<String> {
    let names = fs.names("events").into_iter();
    let segments = names.filter(|name| name.ends_with(".seg"));
    segments.map(|name| format!("events/{name}")).collect()
}

/// Appends the records of each group with one sync.
async fn fill(fs: &SimFs, groups: &[(u64, u64)]) {
    let log = open(fs, &config()).unwrap();
    for &(start, end) in groups {
        let records = (start..end).map(record).collect();
        assert_eq!(log.append(Events, records).await.unwrap(), start);
    }
}

/// Reads everything and returns the lost offsets. All other records must be right.
async fn lost(log: &DiskLog) -> Vec<Offset> {
    let bounds = log.bounds(Events).await.unwrap();
    let mut lost = Vec::new();
    let mut next = bounds.start;
    while next < bounds.end {
        let batch = log.read(Events, next, None, 200).await.unwrap();
        for entry in batch.entries {
            match entry {
                Entry::Record(r) => {
                    assert_eq!((r.offset, &r.payload), (next, &record(next)));
                    next += 1;
                }
                Entry::Lost { offsets, .. } => {
                    assert_eq!(offsets.start, next);
                    lost.extend(offsets.clone());
                    next = offsets.end;
                }
            }
        }
        assert_eq!(batch.next, next);
    }
    assert_eq!(next, bounds.end);
    lost
}

/// Position of each record in the file, and the end.
fn places(count: u64) -> Vec<usize> {
    let sizes = (0..count).map(|n| HEADER + record(n).len());
    let mut places = vec![0];
    for size in sizes {
        places.push(places.last().unwrap() + size);
    }
    places
}

/// Opens a damaged copy twice, with an append in between.
async fn check_damaged(fs: &SimFs, end: Offset, expected: &[Offset], what: &str) {
    let log = open(fs, &config()).unwrap();
    assert_eq!(lost(&log).await, expected, "{what}");
    assert_eq!(log.metrics().streams[0].lost_records, expected.len() as u64);
    let offset = log.append(Events, vec![record(end)]).await.unwrap();
    assert_eq!(offset, end, "{what}: the next offset");
    drop(log);
    let log = open(fs, &config()).unwrap();
    assert_eq!(lost(&log).await, expected, "{what}: opened again");
    assert_eq!(log.bounds(Events).await.unwrap(), 0..end + 1, "{what}");
}

#[tokio::test]
async fn one_damaged_byte_costs_one_record() {
    let original = SimFs::new();
    fill(&original, &[(0, 2), (2, 3), (3, 7)]).await;
    let places = places(7);
    let last = segments(&original).remove(0);
    assert_eq!(original.contents(&last).len(), places[7]);
    // The same segment, but no longer the last one.
    let sealed = original.copy();
    fill(&sealed, &[(7, 8)]).await;
    assert_eq!(segments(&sealed).len(), 2);

    for at in 0..places[7] {
        let hit = places.partition_point(|&place| place <= at) as u64 - 1;
        for flip in [0x01, 0x80, 0xff] {
            let what = format!("byte {at} ^ {flip}");
            let fs = original.copy();
            fs.edit(&last, |file| file[at] ^= flip);
            check_damaged(&fs, 7, &[hit], &what).await;
            let fs = sealed.copy();
            fs.edit(&last, |file| file[at] ^= flip);
            check_damaged(&fs, 8, &[hit], &format!("sealed, {what}")).await;
        }
    }
}

#[tokio::test]
async fn missing_and_overwritten_parts_are_reported() {
    let original = SimFs::new();
    fill(&original, &[(0, 3), (3, 7)]).await;
    let places = places(7);
    let segment = segments(&original).remove(0);
    for from in 0..places[7] {
        let first = places.partition_point(|&place| place <= from) as u64 - 1;
        let fs = original.copy();
        fs.edit(&segment, |file| file.truncate(from));
        let expected: Vec<_> = (first..7).collect();
        check_damaged(&fs, 7, &expected, &format!("cut at {from}")).await;

        let to = (from + 90).min(places[7]);
        let end = places.partition_point(|&place| place < to) as u64;
        let fs = original.copy();
        fs.edit(&segment, |file| file[from..to].fill(0));
        let expected: Vec<_> = (first..end).collect();
        check_damaged(&fs, 7, &expected, &format!("zeros in {from}..{to}")).await;

        // Bytes that vanish or appear move all the others.
        let fs = original.copy();
        fs.edit(&segment, |file| drop(file.drain(from..to)));
        let log = open(&fs, &config()).unwrap();
        assert!(
            lost(&log)
                .await
                .iter()
                .all(|n| (first..end + 1).contains(n))
        );
        let fs = original.copy();
        fs.edit(&segment, |file| file.insert(from, 7));
        let inside = !places.contains(&from);
        let expected: Vec<_> = inside.then_some(first).into_iter().collect();
        check_damaged(&fs, 7, &expected, &format!("extra byte at {from}")).await;
    }
}

/// The group that was being written when the power failed is cut without a report.
#[tokio::test]
async fn torn_tails_are_cut_silently() {
    let fs = SimFs::new();
    let log = open(&fs, &config()).unwrap();
    log.append(Events, vec![record(0), record(1)])
        .await
        .unwrap();
    log.append(Events, vec![record(2)]).await.unwrap();
    let end_before = fs.contents("events/end");
    let all = (3..7).map(record).collect();
    log.append(Events, all).await.unwrap();
    drop(log);
    fs.edit("events/end", |file| *file = end_before);
    let segment = segments(&fs).remove(0);
    let places = places(7);
    let check = async |fs: &SimFs, end: u64, what: &str| {
        for _ in 0..2 {
            let log = open(fs, &config()).unwrap();
            assert_eq!(lost(&log).await, [0; 0], "{what}");
            assert_eq!(log.bounds(Events).await.unwrap(), 0..end, "{what}");
        }
        check_damaged(fs, end, &[], what).await;
    };
    for at in places[3]..places[7] {
        let hit = places.partition_point(|&place| place <= at) as u64 - 1;
        let cut = fs.copy();
        cut.edit(&segment, |file| file.truncate(at));
        check(&cut, hit, &format!("cut at {at}")).await;
        let torn = fs.copy();
        torn.edit(&segment, |file| file[at] ^= 0x10);
        check(&torn, hit, &format!("byte {at}")).await;
        // A consumer had seen the group, so it was durable.
        let seen = fs.copy();
        let log = open(&seen, &config()).unwrap();
        log.register(Events, Consumer::Ingest, Start::At(4))
            .await
            .unwrap();
        drop(log);
        seen.edit("events/end", |file| *file = fs.contents("events/end"));
        seen.edit(&segment, |file| file[at] ^= 0x10);
        check_damaged(&seen, 7, &[hit], &format!("seen, byte {at}")).await;
    }
}

/// A part of the last group is there, so somebody can have seen the rest.
#[tokio::test]
async fn without_the_end_file_a_short_group_counts_as_whole() {
    let original = SimFs::new();
    fill(&original, &[(0, 3), (3, 7)]).await;
    let segment = segments(&original).remove(0);
    let places = places(7);
    for keep in [places[4], places[4] + 1, places[5]] {
        let fs = original.copy();
        fs.erase("events/end");
        fs.edit(&segment, |file| file.truncate(keep));
        let log = open(&fs, &config()).unwrap();
        let next = log.append(Events, vec![Bytes::new()]).await.unwrap();
        assert!(next >= 7, "{keep}: {next}");
    }
}

/// For example from a copy that was made while the log went on.
#[tokio::test]
async fn records_beyond_the_end_of_a_segment_are_ignored() {
    let fs = SimFs::new();
    fill(&fs, &[(0, 3)]).await;
    fill(&fs, &[(3, 5)]).await;
    let first = segments(&fs).remove(0);
    let name = first.strip_prefix("events/").unwrap();
    let (_, marker) = super::super::stream::parse_segment_name(name).unwrap();
    let extra = Header {
        offset: 9,
        time: 0,
        running: 0,
        index: 0,
        count: 1,
        len: 0,
        crc: 0,
    };
    let places = places(3);
    fs.edit(&first, |file| {
        file[places[2]] ^= 1;
        file.extend(extra.encode(marker));
    });
    let log = open(&fs, &config()).unwrap();
    assert_eq!(lost(&log).await, [2]);
    drop(log);
    // Before an intact record, it must not hide that one.
    fs.edit(&first, |file| {
        file[places[2]] ^= 1;
        file[places[1]..places[1] + HEADER].copy_from_slice(&extra.encode(marker));
    });
    let log = open(&fs, &config()).unwrap();
    assert_eq!(lost(&log).await, [1]);
}

/// The rest of a torn group must not come back under offsets that were given to
/// other records since.
#[tokio::test]
async fn a_cut_tail_never_comes_back() {
    let fs = SimFs::new();
    let log = open(&fs, &config()).unwrap();
    log.append(Events, vec![record(0)]).await.unwrap();
    let end_before = fs.contents("events/end");
    let torn = (0..4).map(|n| Bytes::from(format!("torn {n}")));
    log.append(Events, torn.collect()).await.unwrap();
    drop(log);
    fs.edit("events/end", |file| *file = end_before);
    let first = segments(&fs).remove(0);
    let hit = places(1)[1] + 3;
    fs.edit(&first, |file| file[hit] ^= 1);
    fill(&fs, &[(1, 4)]).await;
    let names = segments(&fs);
    assert_eq!(names.len(), 2);
    fs.erase(&names[1]);
    let log = open(&fs, &config()).unwrap();
    assert_eq!(lost(&log).await, [1, 2, 3]);
}

#[tokio::test]
async fn without_the_end_file_it_skips_enough() {
    let original = SimFs::new();
    fill(&original, &[(0, 2), (2, 3), (3, 7)]).await;
    let segment = segments(&original).remove(0);
    let places = places(7);
    for damage_end in [true, false] {
        for at in 0..places[7] {
            let fs = original.copy();
            if damage_end {
                fs.edit("events/end", |file| file.fill(9));
            } else {
                fs.erase("events/end");
            }
            fs.edit(&segment, |file| file[at] ^= 0x40);
            let hit = places.partition_point(|&place| place <= at) as u64 - 1;
            let log = open(&fs, &config()).unwrap();
            let lost = lost(&log).await;
            assert_eq!(lost[0], hit, "byte {at}");
            assert!(lost[1..].iter().all(|&n| n >= 7), "byte {at}: {lost:?}");
            let next = log.append(Events, vec![Bytes::new()]).await.unwrap();
            assert!((7..12).contains(&next), "byte {at}: {next}");
        }
    }
}

/// Not one header of the last group is left to tell how many records it had.
#[tokio::test]
async fn without_the_end_file_a_group_can_be_gone_completely() {
    for count in 4..8 {
        let fs = SimFs::new();
        fill(&fs, &[(0, 3), (3, count)]).await;
        fs.erase("events/end");
        let start = places(3)[3];
        fs.edit(&segments(&fs)[0], |file| file[start..].fill(9));
        let log = open(&fs, &config()).unwrap();
        assert_eq!(lost(&log).await[0], 3);
        let next = log.append(Events, vec![Bytes::new()]).await.unwrap();
        assert!(next >= count, "{count}: {next}");
    }
}

#[tokio::test]
async fn small_files_survive_damage_to_one_copy() {
    let original = SimFs::new();
    fill(&original, &[(0, 5)]).await;
    let log = open(&original, &config()).unwrap();
    log.register(Events, Consumer::Ingest, Start::At(2))
        .await
        .unwrap();
    log.prepare(Events, Consumer::Ingest, 4).await.unwrap();
    drop(log);
    for file in ["events/positions", "events/end"] {
        let len = original.contents(file).len();
        // Every byte that means something, and some of the padding.
        let used = |at: &usize| at % 4096 < 90 || at % 4096 > 4090 || at.is_multiple_of(97);
        for at in (0..len).filter(used) {
            let fs = original.copy();
            fs.edit(file, |file| file[at] ^= 0x04);
            let log = open(&fs, &config()).unwrap();
            let position = log.position(Events, Consumer::Ingest).await.unwrap();
            assert_eq!((position.committed, position.prepared), (2, Some(4)));
            assert_eq!(log.bounds(Events).await.unwrap(), 0..5);
        }
    }
}

fn refuses(fs: &SimFs, config: &Config) -> String {
    match open(fs, config) {
        Err(LogError::Io(error)) => error.to_string(),
        Err(error) => panic!("{error}"),
        Ok(_) => panic!("opened a log without its positions"),
    }
}

#[tokio::test]
async fn never_forgets_consumers() {
    let original = SimFs::new();
    fill(&original, &[(0, 5)]).await;
    let fs = original.copy();
    fs.edit("events/positions", |file| file.fill(0));
    assert!(refuses(&fs, &config()).contains("damaged"));
    let fs = original.copy();
    fs.erase("events/positions");
    assert!(refuses(&fs, &config()).contains("positions"));
    let fs = original.copy();
    fs.erase("events");
    assert!(refuses(&fs, &config()).contains("is gone"));
    for file in ["id", "streams"] {
        for at in 0..original.contents(file).len() {
            let fs = original.copy();
            fs.edit(file, |file| file[at] ^= 0x04);
            assert!(refuses(&fs, &config()).contains("damaged"), "{file} {at}");
        }
    }
    let fs = original.copy();
    fs.erase("events/end");
    open(&fs, &config()).unwrap();
    // It must not look as if there was no log.
    for others in [&[][..], &["id"], &["events"]] {
        let fs = original.copy();
        for gone in ["streams"].iter().chain(others) {
            fs.erase(gone);
        }
        assert!(refuses(&fs, &config()).contains("is gone"));
    }
    for fs in [SimFs::new(), original.copy()] {
        let mut config = config();
        config.create = false;
        if fs.names_at("/").is_empty() {
            assert!(refuses(&fs, &config).contains("there is no log"));
            assert!(fs.names_at("/").is_empty());
        } else {
            open(&fs, &config).unwrap();
        }
    }
}

#[tokio::test]
async fn missing_segments_are_lost_not_renumbered() {
    let original = SimFs::new();
    fill(&original, &[(0, 2)]).await;
    fill(&original, &[(2, 5)]).await;
    fill(&original, &[(5, 6)]).await;
    let names = segments(&original);
    for (n, gone) in [vec![0, 1], vec![2, 3, 4], vec![5]].into_iter().enumerate() {
        let fs = original.copy();
        let log = open(&fs, &config()).unwrap();
        log.register(Events, Consumer::Ingest, Start::At(1))
            .await
            .unwrap();
        drop(log);
        fs.erase(&names[n]);
        let log = open(&fs, &config()).unwrap();
        // Nobody waits for record 0.
        let gone: Vec<_> = gone.into_iter().filter(|&n| n > 0).collect();
        assert_eq!(lost(&log).await, gone);
        assert_eq!(log.append(Events, vec![record(6)]).await.unwrap(), 6);
        assert_eq!(log.metrics().streams[0].lost_records, gone.len() as u64);

        // A file that vanishes while the log is open.
        let fs = original.copy();
        let log = open(&fs, &config()).unwrap();
        fs.erase(&names[n]);
        let lost = lost(&log).await;
        assert!(gone.iter().all(|n| lost.contains(n)));
    }
}

#[tokio::test]
async fn a_bad_sector_does_not_stop_the_reader() {
    let fs = SimFs::new();
    let log = open(&fs, &config()).unwrap();
    let records: Vec<_> = (0..200).map(record).collect();
    log.append(Events, records).await.unwrap();
    let places = places(200);
    let segment = segments(&fs).remove(0);
    fs.break_block(&segment, 9000);
    let hit = |at: usize| places.partition_point(|&place| place <= at) as u64 - 1;
    let expected: Vec<_> = (hit(8192)..=hit(8192 + 4095)).collect();
    assert_eq!(lost(&log).await, expected);
    drop(log);
    let log = open(&fs, &config()).unwrap();
    assert_eq!(lost(&log).await, expected);
}

#[tokio::test]
async fn a_payload_cannot_pretend_to_be_a_record() {
    // A client sends a copy of a whole segment as its payload.
    let other = SimFs::new();
    fill(&other, &[(0, 7)]).await;
    let forged = Bytes::from(other.contents(&segments(&other)[0]));
    let fs = SimFs::new();
    let log = open(&fs, &config()).unwrap();
    log.append(Events, vec![forged, Bytes::from("real")])
        .await
        .unwrap();
    fs.edit(&segments(&fs)[0], |file| file[33] ^= 1);
    let batch = log.read(Events, 0, None, 10_000).await.unwrap();
    assert!(matches!(&batch.entries[0], Entry::Lost { offsets, .. } if *offsets == (0..1)));
    assert!(matches!(&batch.entries[1], Entry::Record(r) if r.payload == "real"));
}

/// Going back to the previous version after an update must not lose what only the
/// newer one knows.
#[tokio::test]
async fn keeps_what_another_version_added() {
    let fs = SimFs::new();
    let mut newer = config();
    newer.segment_bytes = 50;
    let log = open(&fs, &newer).unwrap();
    log.append(Events, vec![record(0)]).await.unwrap();
    log.append(Events, vec![record(1)]).await.unwrap();
    log.register(Events, Consumer::Ingest, Start::Oldest)
        .await
        .unwrap();
    log.register(Events, Consumer::Mirror, Start::Oldest)
        .await
        .unwrap();
    drop(log);
    let edit_positions = |from: &[u8], to: &[u8]| {
        fs.edit("events/positions", |file| {
            for slot in file.chunks_mut(4 * 4096) {
                let at = slot.windows(from.len()).position(|w| w == from).unwrap();
                slot[at..at + to.len()].copy_from_slice(to);
                let crc = crc32c::crc32c(&slot[..4092]);
                slot[4092..4096].copy_from_slice(&crc.to_le_bytes());
            }
        });
    };
    edit_positions(b"mirror", b"future");
    let line = "disk-log-1 events replay traces";
    let streams = format!("{} {line}\n", super::super::checksum(line));
    fs.edit("streams", |file| *file = streams.clone().into_bytes());

    let log = open(&fs, &newer).unwrap();
    log.commit(Events, Consumer::Ingest, 2).await.unwrap();
    log.position(Events, Consumer::Ingest).await.unwrap();
    assert_eq!(log.bounds(Events).await.unwrap(), 0..2, "still needed");
    drop(log);
    assert_eq!(fs.contents("streams"), streams.as_bytes());
    edit_positions(b"future", b"mirror");
    let log = open(&fs, &newer).unwrap();
    let kept = log.position(Events, Consumer::Mirror).await.unwrap();
    assert_eq!(kept.committed, 0);
    drop(log);

    let line = "disk-log-2 events";
    let streams = format!("{} {line}\n", super::super::checksum(line));
    fs.edit("streams", |file| *file = streams.into_bytes());
    assert!(refuses(&fs, &newer).contains("unknown format disk-log-2"));
}
