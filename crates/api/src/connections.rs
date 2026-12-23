//! Limits the memory of all open connections together.
//!
//! Each one costs buffers here and in the kernel, which count in the limit of the container
//! too, and what is left of an answer that the client does not take. When a new one finds no
//! room, others close: first those that nobody uses, then those whose request does not come,
//! then the slowest. What waits for this server itself is never closed.

use std::collections::{HashMap, HashSet};
use std::future::Future as _;
use std::net::IpAddr;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::task::{Context, Poll, ready};
use std::time::Duration;

use app_core::client::ClientAddress;
use axum::body::{Body, Bytes, HttpBody};
use axum::response::Response;
use futures::task::AtomicWaker;
use http_body::{Frame, SizeHint};
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::net::TcpStream;
use tokio::net::tcp::{OwnedReadHalf, OwnedWriteHalf};
use tokio::time::{Instant, Sleep, sleep};

const KIB: usize = 1024;
/// For all of them. It counts what each one can take at most, and most take less.
pub const ROOM: usize = 128 * 1024 * KIB;
/// Of one that nobody uses, here and in the kernel.
const IDLE: usize = 16 * KIB;
/// For the whole head of a request, and the most that is read in advance. Browsers and
/// other servers stay below 16 KB.
pub const AHEAD: usize = 32 * KIB;
/// Buffers of the kernel, which uses twice as much when they are full. That of what comes is
/// nearly always empty, since all of it is read at once, and it limits how fast a client far
/// away can send: about this much in each round trip.
const RECEIVE: u32 = 128 * 1024;
const SEND: u32 = 64 * 1024;
const KERNEL: usize = 64 * KIB;
const BACKLOG: u32 = 4096;
/// What the kernel may have for all of them, by its own count: also what was sent and not
/// taken, on connections that seem idle or are closed already.
const SOCKETS: u64 = 96 * 1024 * 1024;
const CGROUP: &str = "/sys/fs/cgroup";
/// What it takes to compress an answer.
const GZIP: usize = 272 * KIB;
/// A connection may stay, however slow it is, until it had this long. The shorter this is,
/// the more new ones get in while strangers use up the room.
const GRACE: Duration = Duration::from_secs(1);
/// The same for the head of a request, which comes a round trip after the connection.
const HEAD_GRACE: Duration = Duration::from_millis(500);
/// And for each wait for more of a large body, since those take most of the room.
const LARGE_GRACE: Duration = Duration::from_millis(250);
/// One with a small body goes after all others until then.
const SMALL_TIME: Duration = Duration::from_secs(10);
/// What a beacon of a browser can have, twice: SDKs of servers send 100 events at a time.
const SMALL: usize = 128 * KIB;
/// A client that takes nothing of its answer for this long has gone.
const STUCK: Duration = Duration::from_secs(60);
/// More than a browser ever has: six connections with a small body each.
const BROWSER: usize = 640 * KIB;
/// How many close at a time.
const MANY: usize = 32;

/// Like `TcpListener::bind`, with buffers of a fixed size.
pub async fn listen(address: &str) -> std::io::Result<tokio::net::TcpListener> {
    let mut last = std::io::Error::other("no address to listen on");
    for address in tokio::net::lookup_host(address).await? {
        let socket = match address.is_ipv4() {
            true => tokio::net::TcpSocket::new_v4()?,
            false => tokio::net::TcpSocket::new_v6()?,
        };
        socket.set_reuseaddr(cfg!(unix))?;
        // Accepted connections have the same.
        socket.set_recv_buffer_size(RECEIVE)?;
        socket.set_send_buffer_size(SEND)?;
        match socket.bind(address).and_then(|()| socket.listen(BACKLOG)) {
            Ok(listener) => return Ok(listener),
            Err(error) => last = error,
        }
    }
    Err(last)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Phase {
    /// Between two requests.
    Idle,
    /// Before the body of a request, or before the first one.
    Head,
    Body,
    /// The request is here, and the client waits.
    Working,
    Answer,
}

/// What an address has, compared with others. Those that have much go first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Has {
    Much,
    /// More than others while many want some, but a browser can have that too.
    More,
    Fair,
}

struct State {
    phase: Phase,
    since: Instant,
    /// That came or went in this phase. While idle, those of the last answer.
    bytes: usize,
    /// Since when the client is waited for in this phase, and how long it was before.
    waiting: Option<Instant>,
    waited: Duration,
    /// The body has few bytes.
    is_small: bool,
    /// Nothing more comes of the answer.
    is_answered: bool,
    /// That this connection counts for in [`Room`].
    cost: usize,
    is_closed: bool,
    /// The connection has noticed that. It may not even answer now: the request looks as if
    /// the client had broken it off, and SDKs drop events after a 400, but not after silence.
    is_broken: bool,
    /// Its connection has ended. Something may still have its body, and costs nothing here.
    is_gone: bool,
}

impl State {
    /// The least first. `None`: it stays. Nobody is patient with an address that has much.
    fn worth(&self, now: Instant, has: Has) -> Option<(u8, u64)> {
        let is_event = self.phase == Phase::Body && self.is_small && has == Has::More;
        let is_patient = has == Has::Fair || is_event;
        let grace = |time: Duration| if is_patient { time } else { Duration::ZERO };
        let left = |of: Duration| u64::MAX - u64::try_from(of.as_millis()).unwrap_or(u64::MAX);
        let age = now.saturating_duration_since(self.since);
        match self.phase {
            _ if self.is_closed => None,
            // A proxy may be sending on it now.
            Phase::Idle if age < grace(GRACE) => Some((4, left(age))),
            Phase::Idle => Some((0, left(age))),
            Phase::Head if age < grace(HEAD_GRACE) => None,
            Phase::Head => Some((1, left(age))),
            Phase::Body | Phase::Answer => {
                let time = self.waited + now.saturating_duration_since(self.waiting?);
                let is_large = self.phase == Phase::Body && !self.is_small;
                if time < grace(if is_large { LARGE_GRACE } else { GRACE }) {
                    return None;
                }
                let speed = self.bytes as u128 * 1000 / time.as_millis().max(1);
                // A phone may need some seconds for a few events, and they come only once.
                let rank = if self.is_small && time < SMALL_TIME {
                    3
                } else {
                    2
                };
                Some((rank, u64::try_from(speed).unwrap_or(u64::MAX)))
            }
            Phase::Working => None,
        }
    }
}

/// Marks an answer whose bytes all requests share, such as a script.
#[derive(Debug, Clone, Copy)]
pub struct Shared;

/// How large an answer is before it is compressed, which hides that.
#[derive(Debug, Clone, Copy)]
struct Whole(u64);

/// To be called before the compression.
pub async fn note_size(mut answer: Response) -> Response {
    if let Some(size) = answer.body().size_hint().exact() {
        answer.extensions_mut().insert(Whole(size));
    }
    answer
}

impl Open {
    /// For what one connection cost before and costs now. Two changes of the same one can
    /// come in the wrong order, so a sum may be too low for a moment, even below zero.
    fn change(&mut self, peer: Option<IpAddr>, before: usize, after: usize) {
        let more = after.cast_signed() - before.cast_signed();
        self.used += more;
        if let Some(peer) = peer {
            self.by.entry(peer).or_default().cost += more;
            self.forget(peer);
        }
    }

    fn forget(&mut self, peer: IpAddr) {
        if (self.by.get(&peer)).is_some_and(|held| held.cost == 0 && held.numbers.is_empty()) {
            self.by.remove(&peer);
        }
    }

    /// Closes the one of this address that is worth least.
    fn give_up_one(&self, peer: Option<IpAddr>, now: Instant) -> bool {
        let held = peer.and_then(|peer| self.by.get(&peer));
        let own = held.into_iter().flat_map(|held| &held.numbers);
        let own = own.filter_map(|number| self.all.get(number));
        let least = own
            .filter_map(|one| Some((one.worth(now, Has::More)?, one.number, one)))
            .min_by_key(|(worth, number, _)| (*worth, *number));
        least.is_some_and(|(_, _, one)| one.close(now, Has::More))
    }

    /// Fair is half of what each address could have, so that there is always one with more
    /// while the room is used up by many. At most a sixteenth, which is 500 connections that
    /// nobody uses. No office needs that many at once.
    fn has(&self, peer: Option<IpAddr>, size: usize) -> Has {
        let cost = peer.and_then(|peer| self.by.get(&peer));
        let cost = cost.map_or(0, |held| held.cost.max(0).cast_unsigned());
        let fair = size / (2 * self.by.len()).max(16);
        match cost {
            _ if cost <= fair => Has::Fair,
            _ if cost <= BROWSER => Has::More,
            _ => Has::Much,
        }
    }
}

/// One that is open.
pub struct Connection {
    number: u64,
    peer: Option<IpAddr>,
    room: Arc<Room>,
    state: Mutex<State>,
    reader: AtomicWaker,
    writer: AtomicWaker,
}

/// What all of them have together.
pub struct Room {
    size: usize,
    /// Then all clients have the address of the proxy, and it says nothing.
    is_behind_proxy: bool,
    open: Mutex<Open>,
    next: AtomicU64,
    /// The kernel has more than [`SOCKETS`].
    is_short: AtomicBool,
}

/// What the connections of an address cost, and which they are.
#[derive(Default)]
struct Held {
    cost: isize,
    numbers: HashSet<u64>,
}

#[derive(Default)]
struct Open {
    used: isize,
    /// By addresses that are not near.
    by: HashMap<IpAddr, Held>,
    /// When some were told to close, since that looks at all.
    asked: Option<Instant>,
    all: HashMap<u64, Arc<Connection>>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// In `memory.stat` of a container, in bytes.
fn sockets(stat: &str) -> u64 {
    let line = stat.lines().find_map(|line| line.strip_prefix("sock "));
    line.and_then(|bytes| bytes.trim().parse().ok())
        .unwrap_or_default()
}

impl Room {
    pub fn new(size: usize, is_behind_proxy: bool) -> Self {
        Self {
            size,
            is_behind_proxy,
            open: Mutex::default(),
            next: AtomicU64::new(0),
            is_short: AtomicBool::new(false),
        }
    }

    /// Looks at what the kernel has, as long as the server runs.
    pub async fn watch(self: Arc<Self>) {
        // There is no limit for a whole machine, and its number would be that of everything.
        if !std::path::Path::new(CGROUP).join("memory.max").exists() {
            return;
        }
        loop {
            let stat = std::fs::read_to_string(format!("{CGROUP}/memory.stat"));
            let is_short = sockets(&stat.unwrap_or_default()) > SOCKETS;
            self.is_short.store(is_short, Ordering::Relaxed);
            if is_short {
                self.make_room(Instant::now(), None);
            }
            sleep(Duration::from_millis(if is_short { 10 } else { 100 })).await;
        }
    }

    /// To be called when a connection has ended. The kernel would keep a large answer that
    /// the client does not take for minutes, and nothing here could count it. A small one
    /// always gets the time to arrive: it may say that events are stored.
    pub fn leave(&self, connection: &Connection, stream: &TcpStream) {
        let is_large = lock(&connection.state).bytes > IDLE;
        if is_large && self.is_short.load(Ordering::Relaxed) {
            let _ = stream.set_zero_linger();
        }
    }

    /// Waits until there is room for one more. None if its address has much already, so that
    /// few addresses cannot use up the room. If it only has more than others, it gives up
    /// one that it has for the new one.
    pub async fn enter(self: &Arc<Self>, peer: Option<IpAddr>) -> Option<Guard> {
        let says_nothing = |peer| self.is_behind_proxy || app_core::network::is_near(peer);
        let peer = peer.filter(|peer| !says_nothing(*peer));
        let peer = peer.map(|peer| ClientAddress(peer).network());
        loop {
            let now = Instant::now();
            {
                let mut open = lock(&self.open);
                let has_room = open.used + IDLE.cast_signed() <= self.size.cast_signed();
                let has = open.has(peer, self.size);
                if has_room || has == Has::More && open.give_up_one(peer, now) {
                    return Some(self.admit(&mut open, peer, now));
                }
                if has == Has::Much {
                    return None;
                }
            }
            self.make_room(now, None);
            sleep(Duration::from_millis(10)).await;
        }
    }

    fn admit(self: &Arc<Self>, open: &mut Open, peer: Option<IpAddr>, now: Instant) -> Guard {
        let connection = Arc::new(Connection {
            number: self.next.fetch_add(1, Ordering::Relaxed),
            peer,
            room: Arc::clone(self),
            state: Mutex::new(State {
                phase: Phase::Head,
                since: now,
                bytes: 0,
                waiting: None,
                waited: Duration::ZERO,
                is_small: false,
                is_answered: false,
                cost: IDLE,
                is_closed: false,
                is_broken: false,
                is_gone: false,
            }),
            reader: AtomicWaker::new(),
            writer: AtomicWaker::new(),
        });
        open.change(peer, 0, IDLE);
        if let Some(peer) = peer {
            let held = open.by.entry(peer).or_default();
            held.numbers.insert(connection.number);
        }
        open.all.insert(connection.number, Arc::clone(&connection));
        Guard(connection)
    }

    /// Closes those that are worth least, except the one that needs it. They leave a moment
    /// later.
    fn make_room(&self, now: Instant, needs: Option<u64>) {
        let all: Vec<_> = {
            let mut open = lock(&self.open);
            let pause = Duration::from_millis(5);
            if open.asked.is_some_and(|asked| now < asked + pause) {
                return;
            }
            open.asked = Some(now);
            let all = open.all.values().filter(|one| Some(one.number) != needs);
            all.map(|one| (open.has(one.peer, self.size), Arc::clone(one)))
                .collect()
        };
        let mut found: Vec<_> = all
            .into_iter()
            .filter_map(|(has, one)| Some((has, one.worth(now, has)?, one)))
            .collect();
        found.sort_unstable_by_key(|(has, worth, one)| (*has, *worth, one.number));
        for (has, _, one) in found.into_iter().take(MANY) {
            one.close(now, has);
        }
    }

    #[cfg(test)]
    fn used(&self) -> isize {
        lock(&self.open).used
    }

    #[cfg(test)]
    pub fn idle(&self) -> usize {
        let open = lock(&self.open);
        let is_idle = |one: &&Arc<Connection>| lock(&one.state).phase == Phase::Idle;
        open.all.values().filter(is_idle).count()
    }
}

/// Its connection counts as open until this is dropped.
pub struct Guard(pub Arc<Connection>);

impl Drop for Guard {
    fn drop(&mut self) {
        let cost = {
            let mut state = lock(&self.0.state);
            state.is_gone = true;
            std::mem::take(&mut state.cost)
        };
        let mut open = lock(&self.0.room.open);
        open.all.remove(&self.0.number);
        if let Some(held) = self.0.peer.and_then(|peer| open.by.get_mut(&peer)) {
            held.numbers.remove(&self.0.number);
        }
        open.change(self.0.peer, cost, 0);
    }
}

impl Connection {
    fn worth(&self, now: Instant, has: Has) -> Option<(u8, u64)> {
        lock(&self.state).worth(now, has)
    }

    /// Unless it has got something to do since it was looked at.
    fn close(&self, now: Instant, has: Has) -> bool {
        {
            let mut state = lock(&self.state);
            if state.worth(now, has).is_none() {
                return false;
            }
            state.is_closed = true;
        }
        self.reader.wake();
        self.writer.wake();
        true
    }

    /// Whether the client is waited for, or this server has something to do.
    fn waits(&self, phase: Phase, waits: bool) {
        let mut state = lock(&self.state);
        if state.phase != phase || state.waiting.is_some() == waits {
            return;
        }
        let now = Instant::now();
        match state.waiting.take() {
            Some(since) => state.waited += now.saturating_duration_since(since),
            None => state.waiting = Some(now),
        }
    }

    /// Goes on with something that costs this much more than an idle connection. Others
    /// close if that is too much, and the room is used up for a moment longer.
    fn enter(&self, phase: Phase, more: usize) {
        self.enter_if(|_| true, phase, more);
    }

    fn enter_if(&self, may: impl FnOnce(&State) -> bool, phase: Phase, more: usize) {
        let now = Instant::now();
        let before = {
            let mut state = lock(&self.state);
            if state.is_gone || !may(&state) {
                return;
            }
            // It was told to close, but what it was closed for is over.
            state.is_closed = state.is_broken;
            (state.phase, state.since) = (phase, now);
            state.is_answered = false;
            if phase != Phase::Idle {
                state.bytes = 0;
            }
            (state.waiting, state.waited) = (None, Duration::ZERO);
            std::mem::replace(&mut state.cost, IDLE + more)
        };
        let is_too_much = {
            let mut open = lock(&self.room.open);
            open.change(self.peer, before, IDLE + more);
            open.used > self.room.size.cast_signed()
        };
        if is_too_much && more > 0 {
            self.room.make_room(now, Some(self.number));
        }
    }

    /// If all of the answer has left.
    fn rest(&self) {
        let is_through = |state: &State| {
            state.phase == Phase::Answer && state.is_answered && state.waiting.is_none()
        };
        self.enter_if(is_through, Phase::Idle, 0);
    }

    fn count(&self, bytes: usize, phase: Phase) {
        let mut state = lock(&self.state);
        if state.phase == phase {
            state.bytes += bytes;
        }
    }

    fn read(&self, count: usize) {
        let (phase, bytes) = {
            let state = lock(&self.state);
            (state.phase, state.bytes)
        };
        // The first bytes of a request.
        if count > 0 && (phase == Phase::Idle || phase == Phase::Head && bytes == 0) {
            self.enter(Phase::Head, AHEAD);
        }
        self.count(count, Phase::Head);
        self.count(count, Phase::Body);
    }

    fn check(&self, stream: &TcpStream) -> std::io::Result<()> {
        {
            let mut state = lock(&self.state);
            if !state.is_closed {
                return Ok(());
            }
            state.is_broken = true;
        }
        // Without this the kernel keeps what the client has not taken.
        let _ = stream.set_zero_linger();
        Err(std::io::Error::other("closed for others"))
    }

    /// The head of a request is here.
    pub fn begin(self: &Arc<Self>, body: Body) -> Body {
        if body.is_end_stream() {
            self.enter(Phase::Working, 0);
            return body;
        }
        let size = body.size_hint().upper().unwrap_or(u64::MAX);
        let size = usize::try_from(size).unwrap_or(usize::MAX);
        // What is read in advance, and in the kernel.
        self.enter(Phase::Body, size.min(AHEAD) + size.min(KERNEL));
        lock(&self.state).is_small = size <= SMALL;
        Body::new(Part {
            inner: body,
            connection: Arc::clone(self),
            is_answer: false,
        })
    }

    pub fn answer(self: &Arc<Self>, answer: Response) -> Response {
        let known = answer.extensions();
        let (is_shared, whole) = (known.get::<Shared>().is_some(), known.get::<Whole>());
        let body = answer.body();
        let bytes = |size: u64| usize::try_from(size).unwrap_or(usize::MAX).min(ROOM / 8);
        // Of one without any known size only a part is here at a time.
        let size = whole.map_or(KERNEL, |whole| bytes(whole.0));
        let mine = if is_shared { size.min(KERNEL) } else { size };
        let is_compressed = whole.is_some() && body.size_hint().exact().is_none();
        self.enter(Phase::Answer, mine + if is_compressed { GZIP } else { 0 });
        lock(&self.state).is_answered = body.is_end_stream();
        answer.map(|inner| {
            Body::new(Part {
                inner,
                connection: Arc::clone(self),
                is_answer: true,
            })
        })
    }
}

/// The body of a request or of an answer. Tells when it is through.
struct Part {
    inner: Body,
    connection: Arc<Connection>,
    is_answer: bool,
}

impl Part {
    fn end(&self) {
        if self.is_answer {
            let mut state = lock(&self.connection.state);
            state.is_answered |= state.phase == Phase::Answer;
        } else {
            // Something may read the body after the answer has begun.
            let is_body = |state: &State| state.phase == Phase::Body;
            self.connection.enter_if(is_body, Phase::Working, 0);
        }
    }
}

/// hyper does not read an answer to `HEAD`, nor beyond the size that was announced.
impl Drop for Part {
    fn drop(&mut self) {
        let mut state = lock(&self.connection.state);
        state.is_answered |= self.is_answer && state.phase == Phase::Answer;
    }
}

impl HttpBody for Part {
    type Data = Bytes;
    type Error = axum::Error;

    fn poll_frame(
        mut self: Pin<&mut Self>,
        context: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<Bytes>, axum::Error>>> {
        let frame = Pin::new(&mut self.inner).poll_frame(context);
        if !self.is_answer {
            self.connection.waits(Phase::Body, frame.is_pending());
        }
        let frame = ready!(frame);
        if frame.is_none() || self.inner.is_end_stream() {
            self.end();
        }
        Poll::Ready(frame)
    }

    fn is_end_stream(&self) -> bool {
        self.inner.is_end_stream()
    }

    fn size_hint(&self) -> SizeHint {
        self.inner.size_hint()
    }
}

/// What a client sends. Others can look at the connection at the same time.
pub struct Incoming {
    pub read: Arc<OwnedReadHalf>,
    pub connection: Arc<Connection>,
}

impl AsyncRead for Incoming {
    fn poll_read(
        self: Pin<&mut Self>,
        task: &mut Context<'_>,
        buffer: &mut ReadBuf<'_>,
    ) -> Poll<std::io::Result<()>> {
        self.connection.reader.register(task.waker());
        let stream: &TcpStream = self.read.as_ref().as_ref();
        self.connection.check(stream)?;
        loop {
            let ready = stream.poll_read_ready(task);
            if ready.is_pending() {
                self.connection.rest();
            }
            ready!(ready)?;
            match stream.try_read(buffer.initialize_unfilled()) {
                Ok(count) => {
                    buffer.advance(count);
                    self.connection.read(count);
                    return Poll::Ready(Ok(()));
                }
                Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {}
                Err(error) => return Poll::Ready(Err(error)),
            }
        }
    }
}

/// What a client gets.
pub struct Outgoing {
    write: OwnedWriteHalf,
    connection: Arc<Connection>,
    /// Runs while the client takes nothing.
    stuck: Option<Pin<Box<Sleep>>>,
}

impl Outgoing {
    pub fn new(write: OwnedWriteHalf, connection: Arc<Connection>) -> Self {
        Self {
            write,
            connection,
            stuck: None,
        }
    }

    fn written(
        &mut self,
        result: Poll<std::io::Result<usize>>,
        task: &mut Context<'_>,
    ) -> Poll<std::io::Result<usize>> {
        self.connection.waits(Phase::Answer, result.is_pending());
        if let Poll::Ready(result) = result {
            self.stuck = None;
            if let Ok(count) = &result {
                self.connection.count(*count, Phase::Answer);
            }
            return Poll::Ready(result);
        }
        let stuck = self.stuck.get_or_insert_with(|| Box::pin(sleep(STUCK)));
        ready!(stuck.as_mut().poll(task));
        let _ = self.write.as_ref().set_zero_linger();
        Poll::Ready(Err(std::io::ErrorKind::TimedOut.into()))
    }
}

impl AsyncWrite for Outgoing {
    fn poll_write(
        mut self: Pin<&mut Self>,
        task: &mut Context<'_>,
        data: &[u8],
    ) -> Poll<std::io::Result<usize>> {
        self.connection.writer.register(task.waker());
        self.connection.check(self.write.as_ref())?;
        let result = Pin::new(&mut self.write).poll_write(task, data);
        self.written(result, task)
    }

    fn poll_write_vectored(
        mut self: Pin<&mut Self>,
        task: &mut Context<'_>,
        data: &[std::io::IoSlice<'_>],
    ) -> Poll<std::io::Result<usize>> {
        self.connection.writer.register(task.waker());
        self.connection.check(self.write.as_ref())?;
        let result = Pin::new(&mut self.write).poll_write_vectored(task, data);
        self.written(result, task)
    }

    fn is_write_vectored(&self) -> bool {
        self.write.is_write_vectored()
    }

    /// hyper does this when it has nothing more to write.
    fn poll_flush(mut self: Pin<&mut Self>, task: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        ready!(Pin::new(&mut self.write).poll_flush(task))?;
        self.connection.rest();
        Poll::Ready(Ok(()))
    }

    fn poll_shutdown(
        mut self: Pin<&mut Self>,
        task: &mut Context<'_>,
    ) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.write).poll_shutdown(task)
    }
}

#[cfg(test)]
mod tests {
    use http_body_util::BodyExt as _;

    use super::*;

    fn is_closed(guard: &Guard) -> bool {
        lock(&guard.0.state).is_closed
    }

    #[tokio::test(start_paused = true)]
    async fn those_worth_least_close_first() {
        let room = Arc::new(Room::new(ROOM, false));
        let body = || Body::from_stream(futures::stream::pending::<std::io::Result<Bytes>>());
        let idle = room.enter(None).await.unwrap();
        idle.0.enter(Phase::Idle, 0);
        let head = room.enter(None).await.unwrap();
        let (slow, fast) = (
            room.enter(None).await.unwrap(),
            room.enter(None).await.unwrap(),
        );
        let mut bodies = vec![];
        for one in [&slow, &fast] {
            let mut body = one.0.begin(body());
            assert!(futures::poll!(body.frame()).is_pending());
            bodies.push(body);
        }
        let working = room.enter(None).await.unwrap();
        drop(working.0.begin(Body::empty()));
        sleep(Duration::from_secs(5)).await;
        slow.0.count(10, Phase::Body);
        fast.0.count(100_000, Phase::Body);
        let now = Instant::now();
        // A small one that nobody reads yet, and one whose client is slow.
        let (unread, small) = (
            room.enter(None).await.unwrap(),
            room.enter(None).await.unwrap(),
        );
        drop(unread.0.begin(Body::from("all here")));
        small.0.enter(Phase::Body, 0);
        lock(&small.0.state).is_small = true;
        small.0.waits(Phase::Body, true);
        lock(&small.0.state).waited = Duration::from_secs(6);
        let mut order: Vec<_> = [("idle", &idle), ("head", &head), ("slow", &slow)]
            .into_iter()
            .chain([("fast", &fast), ("working", &working)])
            .chain([("unread", &unread), ("small", &small)])
            .filter_map(|(name, one)| Some((one.0.worth(now, Has::Fair)?, name)))
            .collect();
        order.sort_unstable();
        let order: Vec<_> = order.into_iter().map(|(_, name)| name).collect();
        assert_eq!(order, ["idle", "head", "slow", "fast", "small"]);
        drop((idle, head, slow, fast, working, unread, small));
        assert_eq!(room.used(), 0);
    }

    /// Logs are read by a task of their own, which goes on without the client.
    #[tokio::test]
    async fn a_body_can_outlive_its_connection() {
        let room = Arc::new(Room::new(ROOM, false));
        let guard = room.enter(None).await.unwrap();
        let body = guard.0.begin(Body::from("all of it"));
        drop(guard);
        axum::body::to_bytes(body, 100).await.unwrap();
        assert_eq!(room.used(), 0);
    }

    #[tokio::test]
    async fn what_has_work_by_now_stays() {
        let room = Arc::new(Room::new(ROOM, false));
        let guard = room.enter(None).await.unwrap();
        let later = Instant::now() + Duration::from_secs(5);
        assert!(guard.0.worth(later, Has::Fair).is_some());
        drop(guard.0.begin(Body::empty()));
        guard.0.close(later, Has::Fair);
        assert!(!is_closed(&guard));
    }

    #[tokio::test(start_paused = true)]
    async fn a_new_one_finds_room() {
        let room = Arc::new(Room::new(3 * IDLE, false));
        let working = room.enter(None).await.unwrap();
        drop(working.0.begin(Body::empty()));
        let (silent, idle) = (
            room.enter(None).await.unwrap(),
            room.enter(None).await.unwrap(),
        );
        idle.0.enter(Phase::Idle, 0);
        let now = Instant::now();
        assert_eq!(
            idle.0.worth(now, Has::Fair).map(|(rank, _)| rank),
            Some(4),
            "a proxy may use it"
        );
        let next = tokio::spawn({
            let room = room.clone();
            async move { room.enter(None).await.unwrap() }
        });
        sleep(Duration::from_millis(400)).await;
        assert!(is_closed(&idle), "nobody uses it");
        assert!(!is_closed(&silent), "it has just come");
        assert!(!next.is_finished(), "until one has really gone");
        sleep(Duration::from_secs(1)).await;
        assert!(is_closed(&silent) && !is_closed(&working));
        drop(idle);
        let next = next.await.unwrap();
        drop((silent, working, next));
        assert_eq!(room.used(), 0);
    }

    #[tokio::test]
    async fn what_each_phase_costs() {
        let room = Arc::new(Room::new(ROOM, false));
        let guard = room.enter(None).await.unwrap();
        let one = &guard.0;
        let costs = |bytes: usize| assert_eq!(room.used(), (IDLE + bytes).cast_signed());
        one.read(100);
        costs(AHEAD);
        let body = one.begin(Body::from(vec![0; 1000]));
        costs(2000);
        axum::body::to_bytes(body, 1000).await.unwrap();
        costs(0);
        assert_eq!(lock(&one.state).phase, Phase::Working);
        let make = || note_size(Response::new(Body::from(vec![0; 300_000])));
        let answer = one.answer(make().await).into_body();
        costs(300_000);
        axum::body::to_bytes(answer, 300_000).await.unwrap();
        assert!(lock(&one.state).is_answered);
        let mut shared = make().await;
        shared.extensions_mut().insert(Shared);
        drop(one.answer(shared));
        costs(KERNEL);
        let stream = futures::stream::pending::<std::io::Result<Bytes>>();
        let compressed = make().await.map(|_| Body::from_stream(stream));
        drop(one.answer(compressed));
        costs(300_000 + GZIP);
        drop(guard);
        assert_eq!(room.used(), 0);
    }

    #[tokio::test(start_paused = true)]
    async fn addresses_that_have_much_go_first() {
        let room = Arc::new(Room::new(64 * IDLE, false));
        let address = |last: u8| Some(IpAddr::from([203, 0, 113, last]));
        let mut proxy = vec![];
        for _ in 0..20 {
            // Many come through it, so its number says nothing.
            proxy.push(room.enter(Some([10, 0, 0, 1].into())).await.unwrap());
        }
        let mut greedy = vec![];
        for _ in 0..44 {
            greedy.push(room.enter(address(1)).await.unwrap());
        }
        assert!(room.enter(address(1)).await.is_none(), "it gets no more");
        let next = tokio::spawn({
            let room = room.clone();
            async move { room.enter(address(2)).await }
        });
        sleep(Duration::from_millis(50)).await;
        assert!(greedy.iter().filter(|one| is_closed(one)).count() >= MANY);
        assert!(!proxy.iter().any(is_closed));
        greedy.retain(|one| !is_closed(one));
        assert!(next.await.unwrap().is_some());
        drop((greedy, proxy));
        assert_eq!((room.used(), lock(&room.open).by.len()), (0, 0));
    }

    #[tokio::test(start_paused = true)]
    async fn many_addresses_do_not_keep_others_out() {
        let room = Arc::new(Room::new(200 * IDLE, false));
        let address = |last: u8| Some(IpAddr::from([203, 0, 113, last]));
        let mut greedy = vec![];
        for number in 0..200 {
            greedy.push(room.enter(address(number % 50)).await.unwrap());
        }
        // Each has four, which is more than two, and less than what a browser may have.
        {
            let mut small = lock(&greedy[50].0.state);
            (small.phase, small.is_small) = (Phase::Body, true);
            small.waiting = Some(Instant::now());
        }
        lock(&greedy[100].0.state).phase = Phase::Idle;
        let start = Instant::now();
        let first = room.enter(address(0)).await.unwrap();
        assert_eq!(start.elapsed(), Duration::ZERO);
        let closed = |greedy: &[Guard]| {
            let closed = greedy.iter().enumerate().filter(|(_, one)| is_closed(one));
            closed.map(|(number, _)| number).collect::<Vec<_>>()
        };
        assert_eq!(closed(&greedy), [100], "the idle one of the same address");
        let next = tokio::spawn({
            let room = room.clone();
            async move { room.enter(address(99)).await }
        });
        sleep(Duration::from_millis(1)).await;
        assert_eq!(closed(&greedy).len(), 1 + MANY);
        assert!(!is_closed(&greedy[50]), "small bodies stay for a second");
        greedy.retain(|one| !is_closed(one));
        let next = next.await.unwrap().unwrap();
        assert!(start.elapsed() < Duration::from_millis(50));
        drop((first, next, greedy));
        assert_eq!((room.used(), lock(&room.open).by.len()), (0, 0));
    }

    #[test]
    fn what_the_kernel_has() {
        assert_eq!(sockets("anon 5\nsock 4096\nsockets 7\n"), 4096);
        assert_eq!(sockets(""), 0);
    }

    #[tokio::test]
    async fn the_address_of_a_proxy_says_nothing() {
        let room = Arc::new(Room::new(ROOM, true));
        let guard = room.enter(Some([203, 0, 113, 1].into())).await.unwrap();
        assert!(lock(&room.open).by.is_empty() && guard.0.peer.is_none());
    }

    #[tokio::test]
    async fn a_request_that_is_here_gets_its_answer() {
        let room = Arc::new(Room::new(64 * IDLE, false));
        let mut greedy = vec![];
        for _ in 0..64 {
            greedy.push(room.enter(Some([203, 0, 113, 1].into())).await.unwrap());
        }
        let one = &greedy[0].0;
        // Its first bytes need more room than there is.
        one.read(100);
        assert!(!is_closed(&greedy[0]), "it does not close itself");
        assert_eq!(greedy.iter().filter(|one| is_closed(one)).count(), MANY);
        one.close(Instant::now(), Has::Much);
        assert!(is_closed(&greedy[0]));
        let body = one.begin(Body::from("small"));
        assert!(!is_closed(&greedy[0]));
        axum::body::to_bytes(body, 100).await.unwrap();
        assert!(!is_closed(&greedy[0]));
    }

    #[tokio::test]
    async fn changes_may_come_in_the_wrong_order() {
        let mut open = Open::default();
        let address = IpAddr::from([203, 0, 113, 1]);
        let peer = Some(address);
        open.change(peer, 0, 80);
        open.change(peer, 300, 16);
        open.change(peer, 80, 300);
        assert_eq!((open.used, open.by[&address].cost), (16, 16));
        open.change(peer, 16, 0);
        assert_eq!((open.used, open.by.len()), (0, 0));
    }
}
