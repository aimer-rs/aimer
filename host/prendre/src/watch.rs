//! Following a running app from away from the thread that draws.

use std::io;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use crate::{Endpoint, Frames, InspectorLink, Tree, Vitals};

/// Says where the app is now, or why it cannot be reached.
pub type Locate = Box<dyn Fn() -> Result<Endpoint, String> + Send>;

/// How often to look whether the app is somewhere else: it was started again,
/// or had not started yet.
#[cfg(not(test))]
const POLL: Duration = Duration::from_secs(1);
#[cfg(test)]
const POLL: Duration = Duration::from_millis(30);

/// How often to ask the app how things stand, which costs it next to nothing.
#[cfg(not(test))]
const TICK: Duration = Duration::from_millis(250);
#[cfg(test)]
const TICK: Duration = Duration::from_millis(10);

/// The least time between two readings made because the app changed, so one that
/// rebuilds all the time does not spend it all on being read.
#[cfg(not(test))]
const REREAD: Duration = Duration::from_millis(500);
#[cfg(test)]
const REREAD: Duration = Duration::from_millis(20);

/// What an inspector wants of the app.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InspectorRequest {
    /// The tree as it is now.
    Update,
    /// A box over this element, or over nothing.
    Highlight(Option<u64>),
    /// Presses to pick elements instead of acting on the app, or not.
    Pick(bool),
    /// The timings of its frames as it draws them, or no more of them. Off to
    /// begin with, since only then does the app time nothing. While on, a change
    /// in the app does not have its tree read again: that would take its time out
    /// of the very frames being timed.
    Frames(bool),
    /// What it costs and runs on, twice a second, or no more of it. Off to begin
    /// with.
    Vitals(bool),
}

/// What the app had to say.
#[derive(Debug, PartialEq)]
pub enum InspectorEvent {
    /// Its tree, or why there is none.
    Tree(Result<Tree, String>),
    /// An element was picked in it.
    Picked(u64),
    /// Its presses now pick elements, or act on it again.
    Picking(bool),
    /// Frames it drew since the last of these, never none.
    Frames(Frames),
    /// It cannot say how long its frames take: it is older than that.
    NoFrames,
    /// What it costs and runs on now.
    Vitals(Vitals),
}

/// A thread that holds an inspector's connection to the app for as long as this
/// lives. It reads the tree when asked, when the app has moved and when its
/// widgets changed, and says what was picked in the app.
///
/// # Examples
///
/// ```no_run
/// use aimer_prendre::{Endpoint, InspectorEvent, InspectorRequest, InspectorWatch};
///
/// let app: Endpoint = "127.0.0.1:4001 0123abcd".parse()?;
/// let watch = InspectorWatch::start(Box::new(move || Ok(app.clone())));
/// watch.ask(InspectorRequest::Pick(true));
/// let listener = watch.listener();
/// loop {
///     for event in listener.next() {
///         if let InspectorEvent::Picked(element) = event {
///             println!("picked {element}");
///             return Ok(());
///         }
///     }
/// }
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
pub struct InspectorWatch {
    ask: Sender<InspectorRequest>,
    events: InspectorListener,
}

/// The receiving end of an [`InspectorWatch`], for a thread that waits.
#[derive(Clone)]
pub struct InspectorListener {
    events: Arc<Mutex<Receiver<InspectorEvent>>>,
}

impl InspectorListener {
    /// Waits for something to arrive. Empty once the watch is gone.
    pub fn next(&self) -> Vec<InspectorEvent> {
        let events = self.events.lock().expect("no receive panics while holding the channel");
        let Ok(first) = events.recv() else {
            return Vec::new();
        };
        std::iter::once(first).chain(events.try_iter()).collect()
    }

    /// What has arrived, without waiting.
    fn arrived(&self) -> Vec<InspectorEvent> {
        // Someone waiting in `next` is given it instead.
        self.events
            .try_lock()
            .map_or_else(|_| Vec::new(), |events| events.try_iter().collect())
    }
}

impl InspectorWatch {
    /// Starts following the app `locate` leads to.
    pub fn start(locate: Locate) -> Self {
        let (ask, asked) = mpsc::channel();
        let (tell, events) = mpsc::channel();
        thread::spawn(move || watch(&locate, &asked, &tell));
        Self {
            ask,
            events: InspectorListener {
                events: Arc::new(Mutex::new(events)),
            },
        }
    }

    /// Passes `request` on to the app.
    pub fn ask(&self, request: InspectorRequest) {
        // The thread ends only when this is dropped.
        let _ = self.ask.send(request);
    }

    /// What arrived since last asked, oldest first, without waiting.
    pub fn seen(&self) -> Vec<InspectorEvent> {
        self.events.arrived()
    }

    /// A handle that waits for what arrives.
    pub fn listener(&self) -> InspectorListener {
        self.events.clone()
    }
}

fn watch(locate: &Locate, asked: &Receiver<InspectorRequest>, tell: &Sender<InspectorEvent>) {
    let mut reader = Reader::default();
    loop {
        for seen in reader.look(locate) {
            if tell.send(seen).is_err() {
                return;
            }
        }
        match asked.recv_timeout(TICK) {
            Ok(ask) => {
                for ask in std::iter::once(ask).chain(asked.try_iter()) {
                    reader.pass_on(ask);
                }
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return,
        }
    }
}

/// What the thread knows of the app.
#[derive(Default)]
struct Reader {
    /// Dropped with the thread, which tells the app the inspector is gone.
    link: InspectorLink,
    /// Where the app is, and when that was last looked up.
    endpoint: Option<Endpoint>,
    located: Option<Instant>,
    /// Whether the tree should be read at the next look.
    stale: bool,
    /// The revision of the tree last read, and when.
    read: Option<(u64, Instant)>,
    /// How many picks the app had made when last asked.
    picks: Option<u64>,
    picking: bool,
    /// Whether frame timings are wanted, and the last frame that was read.
    frames: bool,
    last_frame: Option<u64>,
    /// Whether its vitals are wanted, and when they were last read.
    vitals: bool,
    vitals_read: Option<Instant>,
    /// An app of another version will not change by asking again.
    refused: bool,
}

impl Reader {
    /// Asks the app how things stand, and reads its tree if it moved on.
    fn look(&mut self, locate: &Locate) -> Vec<InspectorEvent> {
        let mut seen = Vec::new();
        if self.located.is_none_or(|at| at.elapsed() >= POLL) {
            self.located = Some(Instant::now());
            match locate() {
                Ok(endpoint) if self.endpoint.as_ref() != Some(&endpoint) => {
                    // Another run of the app: nothing known of the last holds.
                    self.endpoint = Some(endpoint);
                    self.stale = true;
                    self.picks = None;
                    self.last_frame = None;
                    self.refused = false;
                }
                Ok(_) => {}
                Err(reason) => {
                    self.endpoint = None;
                    seen.push(InspectorEvent::Tree(Err(reason)));
                }
            }
        }
        let Some(endpoint) = self.endpoint.clone().filter(|_| !self.refused) else {
            return seen;
        };
        let revision = match self.link.status(&endpoint) {
            Ok(status) => {
                if self.picks.is_some_and(|picks| status.picks > picks)
                    && let Some(element) = status.picked
                {
                    seen.push(InspectorEvent::Picked(element));
                }
                self.picks = Some(status.picks);
                if status.picking != self.picking {
                    self.picking = status.picking;
                    seen.push(InspectorEvent::Picking(status.picking));
                }
                let moved_on = !self.frames
                    && self
                        .read
                        .is_some_and(|(revision, at)| revision != status.revision && at.elapsed() >= REREAD);
                self.stale |= moved_on;
                status.revision
            }
            // An app that does not say how things stand is still read.
            Err(error) if error.kind() == io::ErrorKind::InvalidInput => 0,
            Err(error) => {
                self.failed(&error, &mut seen);
                return seen;
            }
        };
        if self.frames {
            match self.link.frames(&endpoint, self.last_frame) {
                Ok(frames) => {
                    if let Some(last) = frames.frames.last() {
                        self.last_frame = Some(last.index);
                        seen.push(InspectorEvent::Frames(frames));
                    }
                }
                Err(error) if error.kind() == io::ErrorKind::InvalidInput => {
                    self.frames = false;
                    seen.push(InspectorEvent::NoFrames);
                }
                Err(error) => {
                    self.failed(&error, &mut seen);
                    return seen;
                }
            }
        }
        if self.vitals && self.vitals_read.is_none_or(|at| at.elapsed() >= REREAD) {
            self.vitals_read = Some(Instant::now());
            match self.link.vitals(&endpoint) {
                Ok(vitals) => seen.push(InspectorEvent::Vitals(vitals)),
                // An app older than the request: there is nothing to show.
                Err(error) if error.kind() == io::ErrorKind::InvalidInput => self.vitals = false,
                Err(error) => {
                    self.failed(&error, &mut seen);
                    return seen;
                }
            }
        }
        if self.stale {
            // The revision asked for first, so a change made during the reading
            // has it read again.
            match self.link.tree(&endpoint) {
                Ok(tree) => {
                    self.stale = false;
                    self.read = Some((revision, Instant::now()));
                    seen.push(InspectorEvent::Tree(Ok(tree)));
                }
                Err(error) => self.failed(&error, &mut seen),
            }
        }
        seen
    }

    /// Notes that the app could not be asked: it is looked for again at once,
    /// since it may have been started somewhere else.
    fn failed(&mut self, error: &io::Error, seen: &mut Vec<InspectorEvent>) {
        self.refused = error.kind() == io::ErrorKind::Unsupported;
        self.stale = !self.refused;
        self.located = None;
        seen.push(InspectorEvent::Tree(Err(format!("could not read the tree: {error}"))));
    }

    fn pass_on(&mut self, ask: InspectorRequest) {
        if ask == InspectorRequest::Update {
            self.stale = true;
            self.refused = false;
            return;
        }
        if let InspectorRequest::Vitals(wanted) = ask {
            self.vitals = wanted;
            self.vitals_read = None;
            return;
        }
        if let InspectorRequest::Frames(wanted) = ask {
            // The next look asks for them, and asking is what starts them.
            self.frames = wanted;
            if wanted {
                return;
            }
        }
        let Some(endpoint) = &self.endpoint else {
            return;
        };
        // A failure shows in the next look, which says why.
        let _ = match ask {
            InspectorRequest::Highlight(element) => self.link.highlight(endpoint, element),
            InspectorRequest::Pick(picking) => self.link.pick(endpoint, picking),
            InspectorRequest::Frames(_) => self.link.stop_frames(endpoint),
            InspectorRequest::Update | InspectorRequest::Vitals(_) => Ok(()),
        };
    }
}

#[cfg(test)]
mod tests {
    use std::io::{BufRead, BufReader, Write};
    use std::net::TcpListener;
    use std::sync::{Arc, Mutex};

    use crate::{Node, Status};

    use super::*;

    /// What a stand-in app is showing, and what it was asked to do.
    #[derive(Default)]
    struct App {
        name: &'static str,
        status: Status,
        asked: Vec<String>,
        /// The number of the last frame, when it times them.
        frames: Option<u64>,
    }

    fn app(name: &'static str) -> (Endpoint, Arc<Mutex<App>>) {
        let listener = TcpListener::bind(("127.0.0.1", 0)).expect("a port");
        let address = listener.local_addr().expect("an address");
        let shared = Arc::new(Mutex::new(App { name, ..App::default() }));
        let app = shared.clone();
        thread::spawn(move || {
            for stream in listener.incoming() {
                let stream = stream.expect("a client");
                let mut writer = stream.try_clone().expect("a writer");
                for line in BufReader::new(stream).lines() {
                    let Ok(line) = line else { break };
                    let reply = {
                        let mut app = app.lock().unwrap();
                        match line.as_str() {
                            "version" => "ok version 1\n".to_owned(),
                            "watch" => format!("ok watch {}\n", app.status),
                            "tree" => {
                                let tree = Tree {
                                    nodes: vec![Node {
                                        name: app.name.into(),
                                        ..Node::default()
                                    }],
                                }
                                .encode();
                                format!("ok tree {}\n{tree}", tree.len())
                            }
                            "vitals" => "ok vitals 7\nheap=5\n".to_owned(),
                            request if request.starts_with("frames ") && !request.ends_with("off") => {
                                match app.frames {
                                    Some(last) => {
                                        let seen = request["frames ".len()..].parse().unwrap_or(0);
                                        let text: String =
                                            (seen + 1..=last).map(|n| format!("{n} 0 1 1 1 1 0\n")).collect();
                                        format!("ok frames {}\n{text}", text.len())
                                    }
                                    None => "err unknown command\n".to_owned(),
                                }
                            }
                            other => {
                                if !other.starts_with("hello ") {
                                    app.asked.push(other.to_owned());
                                }
                                "ok\n".to_owned()
                            }
                        }
                    };
                    if writer.write_all(reply.as_bytes()).is_err() {
                        break;
                    }
                }
            }
        });
        (Endpoint::new(address, "token").expect("an endpoint"), shared)
    }

    fn watching(endpoint: Endpoint) -> InspectorWatch {
        InspectorWatch::start(Box::new(move || Ok(endpoint.clone())))
    }

    /// Waits for the first thing seen that `wanted` accepts.
    fn until<T>(watch: &InspectorWatch, mut wanted: impl FnMut(InspectorEvent) -> Option<T>) -> T {
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            if let Some(found) = watch.seen().into_iter().find_map(&mut wanted) {
                return found;
            }
            assert!(Instant::now() < deadline, "nothing arrived");
            thread::sleep(Duration::from_millis(10));
        }
    }

    fn name(watch: &InspectorWatch) -> String {
        until(watch, |seen| match seen {
            InspectorEvent::Tree(Ok(tree)) => Some(tree.nodes[0].name.clone()),
            _ => None,
        })
    }

    #[test]
    fn the_tree_is_read_and_read_again_when_the_app_has_moved() {
        let now = Arc::new(Mutex::new(app("First").0));
        let at = now.clone();
        let watch = InspectorWatch::start(Box::new(move || Ok(at.lock().unwrap().clone())));
        assert_eq!(name(&watch), "First");
        thread::sleep(POLL * 6);
        assert!(watch.seen().is_empty(), "not read again while nothing changes");

        *now.lock().unwrap() = app("Second").0;
        assert_eq!(name(&watch), "Second");
    }

    #[test]
    fn a_rebuild_in_the_app_reads_the_tree_again() {
        let (endpoint, app) = app("Before");
        let watch = watching(endpoint);
        assert_eq!(name(&watch), "Before");

        let mut shown = app.lock().unwrap();
        shown.name = "After";
        shown.status.revision += 1;
        drop(shown);

        assert_eq!(name(&watch), "After");
    }

    #[test]
    fn highlights_and_picks_go_to_the_app_and_what_was_picked_comes_back() {
        let (endpoint, app) = app("App");
        // Picked before this inspector came: not news to it.
        app.lock().unwrap().status = Status {
            picks: 3,
            picked: Some(1),
            ..Status::default()
        };
        let watch = watching(endpoint);
        name(&watch);

        watch.ask(InspectorRequest::Highlight(Some(4)));
        watch.ask(InspectorRequest::Pick(true));
        let deadline = Instant::now() + Duration::from_secs(5);
        while app.lock().unwrap().asked != ["highlight 4", "pick on"] {
            assert!(Instant::now() < deadline, "{:?}", app.lock().unwrap().asked);
            thread::sleep(Duration::from_millis(10));
        }

        app.lock().unwrap().status.picking = true;
        assert!(until(&watch, |seen| if let InspectorEvent::Picking(on) = seen {
            Some(on)
        } else {
            None
        }));
        app.lock().unwrap().status = Status {
            picks: 4,
            picked: Some(9),
            ..Status::default()
        };
        let picked = until(&watch, |seen| {
            if let InspectorEvent::Picked(id) = seen {
                Some(id)
            } else {
                None
            }
        });
        assert_eq!(picked, 9, "and the pick from before was never reported");
    }

    #[test]
    fn frames_come_once_each_from_when_they_are_wanted() {
        let (endpoint, app) = app("App");
        app.lock().unwrap().frames = Some(2);
        let watch = watching(endpoint);
        name(&watch);
        thread::sleep(TICK * 5);
        assert!(watch.seen().is_empty(), "none before they are asked for");

        let next = |watch: &InspectorWatch| {
            until(watch, |seen| match seen {
                InspectorEvent::Frames(frames) => {
                    Some(frames.frames.iter().map(|frame| frame.index).collect::<Vec<_>>())
                }
                _ => None,
            })
        };
        watch.ask(InspectorRequest::Frames(true));
        assert_eq!(next(&watch), [1, 2]);
        app.lock().unwrap().frames = Some(3);
        assert_eq!(next(&watch), [3]);

        app.lock().unwrap().status.revision += 1;
        thread::sleep(REREAD * 3);
        assert!(watch.seen().is_empty(), "the tree is left alone meanwhile");

        watch.ask(InspectorRequest::Frames(false));
        assert_eq!(name(&watch), "App", "and read once it is over");
        let deadline = Instant::now() + Duration::from_secs(5);
        while app.lock().unwrap().asked != ["frames off"] {
            assert!(Instant::now() < deadline, "{:?}", app.lock().unwrap().asked);
            thread::sleep(Duration::from_millis(10));
        }
    }

    #[test]
    fn vitals_come_again_and_again_while_they_are_wanted() {
        let watch = watching(app("App").0);
        name(&watch);
        let heap = |watch: &InspectorWatch| {
            until(watch, |seen| {
                if let InspectorEvent::Vitals(vitals) = seen {
                    vitals.heap
                } else {
                    None
                }
            })
        };
        watch.ask(InspectorRequest::Vitals(true));
        assert_eq!((heap(&watch), heap(&watch)), (5, 5));

        watch.ask(InspectorRequest::Vitals(false));
        thread::sleep(REREAD * 3);
        watch.seen();
        thread::sleep(REREAD * 3);
        assert!(watch.seen().is_empty());
    }

    #[test]
    fn an_app_that_cannot_time_frames_is_still_inspected() {
        let (endpoint, app) = app("Before");
        let watch = watching(endpoint);
        name(&watch);
        watch.ask(InspectorRequest::Frames(true));
        until(&watch, |seen| (seen == InspectorEvent::NoFrames).then_some(()));

        let mut shown = app.lock().unwrap();
        shown.name = "After";
        shown.status.revision += 1;
        drop(shown);
        assert_eq!(name(&watch), "After");
    }

    #[test]
    fn a_listener_is_woken_by_what_arrives_and_let_go_with_the_watch() {
        let watch = watching(app("App").0);
        let listener = watch.listener();
        assert!(matches!(listener.next().first(), Some(InspectorEvent::Tree(Ok(_)))));
        drop(watch);
        assert!(listener.next().is_empty());
    }

    #[test]
    fn an_app_that_cannot_be_reached_says_why() {
        let watch = InspectorWatch::start(Box::new(|| Err("still starting".to_owned())));
        let why = until(&watch, |seen| match seen {
            InspectorEvent::Tree(Err(why)) => Some(why),
            _ => None,
        });
        assert_eq!(why, "still starting");
    }
}
