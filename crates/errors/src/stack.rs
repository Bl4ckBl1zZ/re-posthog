//! Exceptions and their stacks, as SDKs send them and as they are stored.

use std::sync::LazyLock;

use regex::Regex;
use semver::Version;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha512};

use crate::symbols::JavaPlace;

const MAX_TYPE: usize = 255;
const MAX_VALUE: usize = 10_000;
/// Of a line of code, in characters.
const MAX_LINE: usize = 300;
/// Longer lines are the work of a bundler.
const LONG_LINE: usize = 300;

#[derive(Debug, Clone, Serialize)]
pub struct Exception {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    #[serde(rename = "type")]
    pub kind: String,
    pub value: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mechanism: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub module: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub thread_id: Option<Value>,
    #[serde(rename = "stacktrace", skip_serializing_if = "Option::is_none")]
    pub stack: Option<Stack>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum Stack {
    Raw { frames: Vec<Value> },
    Resolved { frames: Vec<Frame> },
}

impl Exception {
    pub fn frames(&self) -> &[Frame] {
        match &self.stack {
            Some(Stack::Resolved { frames }) => frames,
            _ => &[],
        }
    }

    pub fn is_handled(&self) -> bool {
        let mechanism = self.mechanism.as_ref();
        mechanism.is_some_and(|mechanism| mechanism["handled"] == true)
    }
}

/// The same for all languages, in PostHog's format.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Frame {
    pub raw_id: String,
    pub mangled_name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub line: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub column: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub module: Option<String>,
    pub in_app: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub resolved_name: Option<String>,
    pub lang: String,
    pub resolved: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub resolve_failure: Option<String>,
    pub synthetic: bool,
    pub suspicious: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub junk_drawer: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub code_variables: Option<Value>,
    /// Kept apart from the event, in `error_frames`.
    #[serde(skip)]
    pub context: Option<Context>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Context {
    pub before: Vec<Line>,
    pub line: Line,
    pub after: Vec<Line>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Line {
    pub number: u32,
    pub line: String,
}

impl Line {
    pub fn new(number: u32, text: &str) -> Self {
        let line = match text.char_indices().nth(MAX_LINE) {
            Some((cut, _)) => format!("{}…", &text[..cut]),
            None => text.to_owned(),
        };
        let line = line.replace('\0', "\u{fffd}");
        Self { number, line }
    }
}

/// Reads `$exception_list`. The error says what is wrong with it, without values.
pub fn parse(list: &Value) -> Result<Vec<Exception>, &'static str> {
    let Some(list) = list.as_array() else {
        return Err("$exception_list is not a list");
    };
    if list.is_empty() {
        return Err("$exception_list is empty");
    }
    list.iter().map(exception).collect()
}

fn exception(value: &Value) -> Result<Exception, &'static str> {
    let Some(value) = value.as_object() else {
        return Err("an exception is not an object");
    };
    let given = |name: &str| value.get(name).filter(|value| !value.is_null()).cloned();
    let kind = value.get("type").and_then(Value::as_str);
    let kind = kind.ok_or("an exception has no type")?;
    let text = match value.get("value") {
        Some(Value::String(text)) => text.clone(),
        None | Some(Value::Null) => String::new(),
        Some(other) => other.to_string(),
    };
    Ok(Exception {
        id: None,
        kind: shortened(&clean(kind), MAX_TYPE),
        value: shortened(&clean(&text), MAX_VALUE),
        mechanism: given("mechanism"),
        module: given("module"),
        thread_id: given("thread_id"),
        stack: value.get("stacktrace").and_then(stack),
    })
}

fn stack(value: &Value) -> Option<Stack> {
    let frames = value.get("frames")?.as_array()?;
    if value["type"] == "resolved" {
        let frames = frames.iter().map(Frame::deserialize);
        let frames = frames.collect::<Result<_, _>>().ok()?;
        return Some(Stack::Resolved { frames });
    }
    let mut frames: Vec<Value> = frames.iter().filter(|f| f.is_object()).cloned().collect();
    // Python SDKs before 3.8.0 did not say what they are.
    let python = ["abs_path", "context_line", "module", "pre_context"];
    for frame in &mut frames {
        if frame.get("platform").is_none() && python.iter().any(|key| frame.get(key).is_some()) {
            frame["platform"] = "python".into();
        }
    }
    Some(Stack::Raw { frames })
}

/// NUL cannot be stored in Postgres, and long gaps only take up space.
pub fn clean(text: &str) -> String {
    static GAP: LazyLock<Regex> = LazyLock::new(|| regex(r"\s{50,}"));
    let text = text.replace('\0', "\u{fffd}");
    GAP.replace_all(&text, "<ws trimmed>").into_owned()
}

pub fn shortened(text: &str, bytes: usize) -> String {
    if text.len() <= bytes {
        return text.to_owned();
    }
    format!("{}...", &text[..text.floor_char_boundary(bytes - 3)])
}

/// For patterns that are part of the program.
#[allow(clippy::expect_used)]
pub fn regex(pattern: &str) -> Regex {
    Regex::new(pattern).expect("a valid pattern")
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Reversed {
    /// The place of the error came first.
    Frames,
    /// The cause came first.
    Exceptions,
}

/// Major, minor and patch.
type Release = Option<(u64, u64, u64)>;

/// SDKs that sent a stack in another order, and the version that ended it.
const REVERSED: [(&str, Reversed, Release); 9] = [
    ("posthog-android", Reversed::Frames, Some((3, 56, 0))),
    ("posthog-flutter", Reversed::Frames, Some((5, 33, 0))),
    ("posthog-php", Reversed::Frames, Some((4, 11, 0))),
    ("posthog-go", Reversed::Frames, Some((1, 20, 0))),
    ("posthog-rs", Reversed::Frames, Some((0, 19, 0))),
    ("posthog-elixir", Reversed::Frames, Some((2, 13, 0))),
    ("posthog-java", Reversed::Frames, None),
    ("posthog-server", Reversed::Frames, Some((2, 9, 0))),
    ("posthog-python", Reversed::Exceptions, Some((7, 31, 0))),
];

/// Brings the list into the order that newer SDKs send.
pub fn order(list: &mut [Exception], lib: Option<&str>, version: Option<&str>) {
    let Some((_, reversed, since)) = REVERSED.iter().find(|(name, ..)| Some(*name) == lib) else {
        return;
    };
    let is_new = since.is_some_and(|(major, minor, patch)| {
        let version = version.and_then(lenient_version);
        version.is_some_and(|version| version >= Version::new(major, minor, patch))
    });
    if !is_new {
        reverse(list, *reversed);
    }
}

/// The list as these SDKs used to send it. Issues from that time have its fingerprint.
pub fn old_order(list: &[Exception], lib: Option<&str>) -> Option<Vec<Exception>> {
    let (_, reversed, _) = REVERSED.iter().find(|(name, ..)| Some(*name) == lib)?;
    let mut list = list.to_vec();
    reverse(&mut list, *reversed);
    Some(list)
}

fn reverse(list: &mut [Exception], what: Reversed) {
    match what {
        Reversed::Exceptions => list.reverse(),
        Reversed::Frames => {
            for exception in list {
                match &mut exception.stack {
                    Some(Stack::Raw { frames }) => frames.reverse(),
                    Some(Stack::Resolved { frames }) => frames.reverse(),
                    None => {}
                }
            }
        }
    }
}

/// Also `v1.2` and `7`.
fn lenient_version(text: &str) -> Option<Version> {
    let text = text.trim().trim_start_matches(['v', 'V']);
    if let Ok(version) = Version::parse(text) {
        return Some(version);
    }
    let core = text.split(['-', '+']).next()?;
    let mut parts = core.split('.').map(str::parse::<u64>);
    let mut next = || parts.next().unwrap_or(Ok(0)).ok();
    let version = Version::new(next()?, next()?, next()?);
    parts.next().is_none().then_some(version)
}

/// Where a script came from, to find its source map. For Java only the name of the mapping,
/// for Hermes the position as the column.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ScriptRef {
    pub chunk_id: Option<String>,
    pub url: Option<String>,
    /// From 1.
    pub line: u32,
    pub column: u32,
}

/// Frames that need more than a source map.
pub enum Kind {
    Java,
    Hermes,
    Other,
}

/// A frame as the SDK sent it.
pub struct RawFrame<'a>(pub &'a Value);

impl<'a> RawFrame<'a> {
    fn text(&self, key: &str) -> Option<&'a str> {
        self.0.get(key)?.as_str()
    }

    fn number(&self, key: &str) -> Option<u32> {
        self.0.get(key)?.as_u64()?.try_into().ok()
    }

    pub fn platform(&self) -> &'a str {
        self.text("platform").unwrap_or_default()
    }

    pub fn kind(&self) -> Kind {
        match self.platform() {
            "java" => Kind::Java,
            "hermes" => Kind::Hermes,
            _ => Kind::Other,
        }
    }

    /// The names that `Map::find_in_java` wants.
    pub fn java(&self) -> (&'a str, &'a str, u32, Option<&'a str>) {
        (
            self.text("module").unwrap_or_default(),
            self.function(),
            self.number("lineno").unwrap_or(0),
            self.text("filename"),
        )
    }

    pub fn map_id(&self) -> Option<&'a str> {
        self.text("map_id").filter(|_| self.platform() == "java")
    }

    fn chunk_id(&self) -> Option<&'a str> {
        self.text("chunk_id").or_else(|| self.text("chunkId"))
    }

    fn function(&self) -> &'a str {
        self.text("function").unwrap_or("?")
    }

    fn flag(&self, key: &str, otherwise: bool) -> bool {
        self.0
            .get(key)
            .and_then(Value::as_bool)
            .unwrap_or(otherwise)
    }

    pub fn is_browser(&self) -> bool {
        ["web:javascript", "javascript"].contains(&self.platform())
    }

    fn is_node(&self) -> bool {
        self.platform() == "node:javascript"
    }

    /// The same frame has the same id in every event.
    pub fn id(&self) -> String {
        let mut frame = self.0.clone();
        if let Some(frame) = frame.as_object_mut() {
            frame.remove("code_variables");
        }
        hex(&Sha512::digest(frame.to_string()))[..64].to_owned() + "/0"
    }

    /// `None`: it is stored as it is.
    pub fn script(&self) -> Option<ScriptRef> {
        let mobile = match self.kind() {
            Kind::Java => Some(self.map_id()),
            Kind::Hermes => Some(self.chunk_id()),
            Kind::Other => None,
        };
        if let Some(name) = mobile {
            return Some(ScriptRef {
                chunk_id: Some(name?.to_owned()),
                url: None,
                line: 1,
                column: self.number("colno").unwrap_or(0),
            });
        }
        let (line, column) = (self.number("lineno")?, self.number("colno")?);
        let chunk_id = self.chunk_id().map(str::to_owned);
        let url = match self.is_browser() {
            true => self.text("filename").and_then(script_url),
            false => None,
        };
        let is_known = chunk_id.is_some() || url.is_some();
        ((self.is_browser() || self.is_node()) && is_known).then_some(ScriptRef {
            chunk_id,
            url,
            line,
            column,
        })
    }

    /// What is known without a source map.
    pub fn plain(&self) -> Frame {
        let function = clean(self.function());
        let mut frame = Frame {
            raw_id: self.id(),
            mangled_name: function.clone(),
            line: self.number("lineno"),
            source: self.text("filename").map(clean),
            // It decides about the issue, so only where PostHog keeps it.
            module: match self.platform() {
                "php" | "ruby" | "go" | "dart" | "hermes" => None,
                _ if self.is_browser() => None,
                _ => self.text("module").map(clean),
            },
            in_app: self.flag("in_app", true),
            resolved_name: Some(function),
            lang: self.language(),
            resolved: true,
            synthetic: self.flag("synthetic", false),
            context: self.context(),
            ..Frame::default()
        };
        match self.platform() {
            _ if self.is_browser() => {
                let file = self.text("filename");
                frame.source = file.and_then(script_url).and_then(|url| url_path(&url));
                frame.in_app &= file != Some("<anonymous>");
                frame.column = self.number("colno");
                frame.context = None;
                frame.junk_drawer = self.junk();
            }
            "node:javascript" => {
                frame.in_app &= !is_dependency(self.text("filename").unwrap_or_default());
            }
            "python" => {
                frame.in_app &= !self.is_python_library();
                frame.code_variables = self.0.get("code_variables").cloned();
            }
            "php" if self.text("function").is_none() => {
                frame.mangled_name = "<unknown>".to_owned();
                frame.resolved_name = None;
            }
            "custom" => {
                frame.resolved = self.flag("resolved", false);
                frame.column = self.number("colno");
            }
            // Their names are only known with symbols that are not supported yet.
            "apple" | "native" | "rust" => {
                frame.column = self.number("colno");
                let has_name = self.text("function").is_some_and(|name| !name.is_empty());
                if !has_name {
                    frame.resolved = false;
                    frame.resolved_name = None;
                    frame.resolve_failure = Some("Symbols of this kind are not supported".into());
                }
                if !has_name && let Some(address) = self.text("instruction_addr") {
                    frame.mangled_name = clean(address);
                }
                frame.source = frame.source.or_else(|| self.text("package").map(clean));
                frame.junk_drawer = self.junk();
            }
            "hermes" if self.chunk_id().is_none() => {
                return self.unnamed("The frame does not say of which bundle it is");
            }
            // Functions of the engine have no position.
            "hermes" => {
                frame.line = None;
                frame.in_app &= self.text("filename") != Some("<anonymous>");
                frame.junk_drawer = self.junk();
            }
            // PostHog's fingerprints are made without it.
            "java" => frame.resolved_name = None,
            _ => {}
        }
        frame
    }

    /// Its source map did not help. `may_be_plain`: maybe there is none because the
    /// script is as it was written.
    pub fn unresolved(&self, failure: &str, may_be_plain: bool) -> Frame {
        let mut frame = self.plain();
        let is_minified = match self.is_browser() {
            true => !may_be_plain || self.number("colno").is_some_and(|column| column > 300),
            false => frame.context.as_ref().is_some_and(is_minified),
        };
        frame.resolved = !is_minified;
        if is_minified {
            frame.resolved_name = None;
        }
        frame.column = self.number("colno");
        if self.is_node() {
            frame.source = None;
        }
        frame.resolve_failure = Some(failure.to_owned());
        frame.junk_drawer = self.junk();
        frame
    }

    /// A frame of an app for phones whose symbols did not help.
    pub fn unnamed(&self, failure: &str) -> Frame {
        let is_hermes = self.platform() == "hermes";
        Frame {
            raw_id: self.id(),
            mangled_name: clean(self.function()),
            // Hermes has all code on one line.
            line: if is_hermes {
                Some(1)
            } else {
                self.number("lineno")
            },
            column: self.number("colno"),
            source: self.text("filename").map(clean),
            module: self.map_id().and(self.text("module")).map(clean),
            in_app: self.flag("in_app", true),
            lang: self.language(),
            synthetic: self.flag("synthetic", false),
            resolve_failure: Some(failure.to_owned()),
            junk_drawer: self.junk(),
            ..Frame::default()
        }
    }

    pub fn hermes_frame(&self, place: Place) -> Frame {
        let source = place.source.as_deref();
        Frame {
            line: Some(place.line),
            column: Some(place.column),
            in_app: match source {
                Some(source) => !source.contains("node_modules"),
                None => self.flag("in_app", true),
            },
            source: place.source,
            resolved_name: place.function,
            resolved: true,
            resolve_failure: None,
            context: place.context,
            ..self.unnamed("")
        }
    }

    pub fn java_frames(&self, places: Vec<JavaPlace>) -> Vec<Frame> {
        // The SDK does not know its own classes under their short names. The name of the
        // mapping is `<application id>@<version>`.
        let app = self.map_id().and_then(|id| id.split_once('@'));
        let app = app.map(|(app, _)| app).filter(|app| !app.is_empty());
        let is_own = |class: &str| {
            let rest = app.and_then(|app| class.strip_prefix(app));
            rest.is_some_and(|rest| rest.is_empty() || rest.starts_with('.'))
        };
        let id = self.id();
        let id = id.trim_end_matches('0');
        let frames = places.into_iter().enumerate().map(|(n, place)| Frame {
            raw_id: format!("{id}{n}"),
            line: Some(place.line),
            column: None,
            in_app: self.flag("in_app", true) || is_own(&place.class),
            module: Some(place.class),
            source: place.file,
            resolved_name: Some(place.method),
            resolved: true,
            resolve_failure: None,
            ..self.unnamed("")
        });
        frames.collect()
    }

    /// The place in the source that a map gave.
    pub fn resolved(&self, place: Place) -> Frame {
        let plain = self.plain();
        let source = place.source.as_deref().unwrap_or_default();
        Frame {
            line: Some(place.line),
            column: Some(place.column),
            in_app: plain.in_app && !place.is_ignored && !is_dependency(source),
            suspicious: source.contains("posthog-js@"),
            source: place.source,
            resolved_name: place.function,
            module: match self.is_node() {
                true => plain.module.clone(),
                false => None,
            },
            context: place.context,
            junk_drawer: self.junk(),
            ..plain
        }
    }

    fn junk(&self) -> Option<Value> {
        Some(json!({ "raw_frame": self.0 }))
    }

    fn language(&self) -> String {
        match self.platform() {
            "web:javascript" | "node:javascript" | "javascript" | "hermes" => "javascript",
            "custom" => self.text("lang").unwrap_or("custom"),
            "apple" => "swift",
            "" => "unknown",
            other => other,
        }
        .to_owned()
    }

    /// The code around it, for languages that are not compiled.
    fn context(&self) -> Option<Context> {
        let (number, line) = (self.number("lineno")?, self.text("context_line")?);
        let lines = |key: &str| {
            let lines = self.0.get(key).and_then(Value::as_array);
            let lines = lines.into_iter().flatten().filter_map(Value::as_str);
            lines.collect::<Vec<_>>()
        };
        let before = lines("pre_context");
        let first = number.saturating_sub(u32::try_from(before.len()).unwrap_or(0));
        let numbered = |lines: Vec<&str>, first: u32| -> Vec<Line> {
            let lines = (first..).zip(lines);
            lines
                .map(|(number, line)| Line::new(number, line))
                .collect()
        };
        Some(Context {
            before: numbered(before, first),
            line: Line::new(number, line),
            after: numbered(lines("post_context"), number.saturating_add(1)),
        })
    }

    fn is_python_library(&self) -> bool {
        static PACKAGES: LazyLock<Regex> =
            LazyLock::new(|| regex(r"[/\\](?:dist|site)-packages[/\\]"));
        static LIBRARY: LazyLock<Regex> =
            LazyLock::new(|| regex(r"[/\\][Ll]ib[/\\]python\d+(?:\.\d+)?[/\\]"));
        let file = self.text("filename").unwrap_or_default();
        let module = self.text("module").unwrap_or_default();
        let is_standard = PYTHON_MODULES
            .split_whitespace()
            .any(|name| Some(name) == module.split('.').next());
        let is_made_up = |path: &str| {
            let name = path.rsplit(['/', '\\']).next().unwrap_or_default();
            name.starts_with('<') && name.ends_with('>')
        };
        let path = self.text("abs_path");
        if is_standard && (is_made_up(file) || path.is_some_and(is_made_up)) {
            return true;
        }
        match path {
            Some(path) => PACKAGES.is_match(path) || LIBRARY.is_match(path),
            None => PACKAGES.is_match(file) || is_standard,
        }
    }
}

/// What a source map says about a place. Numbers from 1.
#[derive(Debug, Clone)]
pub struct Place {
    pub line: u32,
    pub column: u32,
    pub source: Option<String>,
    pub function: Option<String>,
    pub context: Option<Context>,
    pub is_ignored: bool,
}

/// Without the line and column that some browsers put at the end.
fn script_url(text: &str) -> Option<String> {
    if !text.starts_with("http://") && !text.starts_with("https://") {
        return None;
    }
    let mut text = text;
    for _ in 0..2 {
        match (text.rfind(':'), text.rfind('/')) {
            (Some(colon), Some(slash)) if colon > slash => text = &text[..colon],
            _ => break,
        }
    }
    reqwest::Url::parse(text).ok().map(String::from)
}

fn url_path(url: &str) -> Option<String> {
    Some(reqwest::Url::parse(url).ok()?.path().to_owned())
}

fn is_dependency(source: &str) -> bool {
    source.contains("node_modules") || source.starts_with("node:")
}

fn is_minified(context: &Context) -> bool {
    let lines = || context.before.iter().chain(&context.after);
    let count = lines().count();
    count > 0 && lines().map(|line| line.line.chars().count()).sum::<usize>() >= LONG_LINE * count
}

pub fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    bytes.iter().fold(String::new(), |mut text, byte| {
        let _ = write!(text, "{byte:02x}");
        text
    })
}

/// The lists that rules, filters and queries use.
pub fn summary(list: &[Exception]) -> Map<String, Value> {
    let unique = |items: &mut dyn Iterator<Item = Option<&String>>| {
        let mut found: Vec<&String> = vec![];
        for item in items.flatten() {
            if !found.contains(&item) {
                found.push(item);
            }
        }
        json!(found)
    };
    let own = || list.iter().flat_map(Exception::frames).filter(|f| f.in_app);
    let mut all = Map::new();
    let mut add = |name: &str, value: Value| all.insert(name.to_owned(), value);
    add(
        "$exception_types",
        unique(&mut list.iter().map(|e| Some(&e.kind))),
    );
    add(
        "$exception_values",
        unique(&mut list.iter().map(|e| Some(&e.value))),
    );
    add(
        "$exception_sources",
        unique(&mut own().map(|f| f.source.as_ref())),
    );
    add(
        "$exception_functions",
        unique(&mut own().map(|f| f.resolved_name.as_ref())),
    );
    let is_handled = list.first().is_some_and(Exception::is_handled);
    add("$exception_handled", is_handled.into());
    all
}

/// The standard library, for frames without a full path.
const PYTHON_MODULES: &str = "abc aifc argparse array ast asyncio atexit audioop base64 bdb \
    binascii bisect builtins bz2 cProfile calendar cgi cgitb chunk cmath cmd code codecs codeop \
    collections colorsys compileall concurrent configparser contextlib contextvars copy copyreg \
    crypt csv ctypes curses dataclasses datetime dbm decimal difflib dis doctest email encodings \
    ensurepip enum errno faulthandler fcntl filecmp fileinput fnmatch fractions ftplib functools \
    gc getopt getpass gettext glob graphlib grp gzip hashlib heapq hmac html http imaplib imghdr \
    importlib inspect io ipaddress itertools json keyword linecache locale logging lzma mailbox \
    mailcap marshal math mimetypes mmap modulefinder msvcrt multiprocessing netrc nntplib ntpath \
    numbers opcode operator optparse os pathlib pdb pickle pickletools pipes pkgutil platform \
    plistlib poplib posix posixpath pprint profile pstats pty pwd py_compile pyclbr pydoc queue \
    quopri random re readline reprlib resource rlcompleter runpy sched secrets select selectors \
    shelve shlex shutil signal site smtplib sndhdr socket socketserver sqlite3 ssl stat \
    statistics string stringprep struct subprocess sunau symtable sys sysconfig syslog tabnanny \
    tarfile telnetlib tempfile termios textwrap threading time timeit tkinter token tokenize \
    tomllib trace traceback tracemalloc tty turtle types typing unicodedata unittest urllib uu \
    uuid venv warnings wave weakref webbrowser winreg winsound wsgiref xdrlib xml xmlrpc zipapp \
    zipfile zipimport zlib zoneinfo";

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(value: Value) -> Frame {
        RawFrame(&value).plain()
    }

    #[test]
    fn frames_of_libraries_are_not_the_app() {
        let python = |path: &str, module: &str| {
            let frame = json!({"platform": "python", "filename": "x.py", "function": "f",
                "abs_path": path, "module": module, "in_app": true});
            super::RawFrame(&frame).plain().in_app
        };
        assert!(python("/srv/app/x.py", "app.x"));
        assert!(python("/srv/app/socket.py", "socket"));
        assert!(!python("/usr/lib/python3.11/socket.py", "socket"));
        assert!(!python("/venv/site-packages/redis/x.py", "redis.x"));
        assert!(!python(
            "<frozen importlib._bootstrap>",
            "importlib._bootstrap"
        ));
        let node = |file: &str| {
            frame(json!({"platform": "node:javascript", "filename": file, "function": "f"})).in_app
        };
        assert!(node("src/a.js"));
        assert!(!node("node:fs"));
        assert!(!node("/app/node_modules/pg/client.js"));
    }

    #[test]
    fn frames_of_servers() {
        let common = |platform: &str| {
            json!({"platform": platform, "filename": "shop/cart", "abs_path": "/srv/shop/cart",
                "function": "Cart.pay", "module": "shop.cart", "lineno": 7, "in_app": true})
        };
        for (platform, lang, module) in [
            ("python", "python", Some("shop.cart")),
            ("node:javascript", "javascript", Some("shop.cart")),
            ("java", "java", Some("shop.cart")),
            // A module here would give their issues another fingerprint than in PostHog.
            ("go", "go", None),
            ("ruby", "ruby", None),
            ("php", "php", None),
        ] {
            let frame = frame(common(platform));
            assert_eq!(
                (frame.lang.as_str(), frame.module.as_deref()),
                (lang, module)
            );
            assert_eq!(frame.mangled_name, "Cart.pay");
            assert_eq!(frame.resolved_name.is_some(), platform != "java");
            assert_eq!(frame.source.as_deref(), Some("shop/cart"));
            assert_eq!((frame.line, frame.column), (Some(7), None));
            assert!(frame.in_app && frame.resolved, "{platform}");
            let mut library = common(platform);
            library["in_app"] = false.into();
            assert!(!super::RawFrame(&library).plain().in_app);
        }
        // PHP has frames without anything.
        let empty = frame(json!({"platform": "php", "in_app": false}));
        assert_eq!(empty.mangled_name, "<unknown>");
        assert_eq!((empty.resolved_name, empty.source), (None, None));
    }

    #[test]
    fn frames_of_phones_without_symbols() {
        let hermes = |more: Value| {
            let mut raw = json!({"platform": "hermes", "filename": "main.jsbundle",
                "function": "c", "colno": 82, "in_app": true});
            raw.as_object_mut()
                .unwrap()
                .extend(more.as_object().unwrap().clone());
            frame(raw)
        };
        let nameless = hermes(json!({}));
        assert_eq!((nameless.resolved, nameless.resolved_name), (false, None));
        assert_eq!((nameless.line, nameless.column), (Some(1), Some(82)));
        let native = hermes(json!({"chunk_id": "x", "filename": "<anonymous>", "colno": null}));
        assert!(native.resolved && !native.in_app);
        assert_eq!(native.resolved_name.as_deref(), Some("c"));
        let raw = json!({"platform": "java", "module": "a1.d", "function": "onClick",
            "map_id": "com.shop@1+2", "in_app": false});
        let java = |class: &str| {
            let place = JavaPlace {
                class: class.to_owned(),
                method: "pay".to_owned(),
                file: None,
                line: 3,
            };
            super::RawFrame(&raw).java_frames(vec![place.clone(), place])
        };
        let frames = java("com.shop.Cart");
        assert!(frames[0].in_app && frames[0].resolved);
        assert_eq!(frames[0].raw_id, super::RawFrame(&raw).id());
        assert!(frames[1].raw_id.ends_with("/1"));
        assert!(!java("com.shopping.Cart")[0].in_app);
    }

    #[test]
    fn the_code_around_a_frame_keeps_its_numbers() {
        let frame = frame(
            json!({"platform": "ruby", "filename": "a.rb", "function": "f",
            "lineno": 10, "context_line": "c", "pre_context": ["a", "b"], "post_context": ["d"]}),
        );
        let context = frame.context.unwrap();
        let numbers = |lines: &[Line]| lines.iter().map(|l| l.number).collect::<Vec<_>>();
        assert_eq!(numbers(&context.before), [8, 9]);
        assert_eq!(context.before[1].line, "b");
        assert_eq!(numbers(&context.after), [11]);
    }

    #[test]
    fn old_sdks_sent_another_order() {
        let list = json!([{"type": "Cause"}, {"type": "Outer"}]);
        let order = |lib: &str, version: Option<&str>| {
            let mut list = parse(&list).unwrap();
            super::order(&mut list, Some(lib), version);
            list[0].kind.clone()
        };
        assert_eq!(order("posthog-python", Some("7.30.9")), "Outer");
        assert_eq!(order("posthog-python", None), "Outer");
        assert_eq!(order("posthog-python", Some("v7.31")), "Cause");
        assert_eq!(order("posthog-node", None), "Cause");
    }

    #[test]
    fn what_is_not_a_list_of_exceptions() {
        assert!(parse(&json!("x")).is_err());
        assert!(parse(&json!([])).is_err());
        assert!(parse(&json!([{"value": "no type"}])).is_err());
        let odd = parse(&json!([{"type": "E", "value": {"a": 1}, "stacktrace": {"frames": 5}}]));
        assert_eq!(odd.unwrap()[0].value, r#"{"a":1}"#);
        let long = parse(&json!([{"type": "🦔".repeat(100)}])).unwrap();
        assert!(long[0].kind.len() <= MAX_TYPE);
    }

    #[test]
    fn addresses_of_scripts() {
        let url = |text: &str| script_url(text);
        let expected = Some("https://a.com/x.js".to_owned());
        assert_eq!(url("https://a.com/x.js:1:20"), expected);
        assert_eq!(url("https://a.com/x.js"), expected);
        assert_eq!(url("https://a.com:80/x"), Some("https://a.com:80/x".into()));
        assert_eq!(url("webpack:///x.js"), None);
    }
}
