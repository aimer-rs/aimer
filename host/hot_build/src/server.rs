use aimer_bytecode::Program;
use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{IpAddr, Shutdown, SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Mutex};
use std::thread;

/// Stands in place of the length of a program when an asset follows.
const ASSET: [u8; 4] = (u32::MAX - 1).to_le_bytes();

/// What happens on a [`Server`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
    /// An app is there.
    Connected,
    /// An app says something to people, usually what it did with new code.
    Said(String),
    /// This many bytes are on their way to an app: the whole program, or only what changed.
    Sent { bytes: usize, whole: bool },
    /// An app runs the newest program now.
    Current,
    /// An app could not use the newest program, not even the whole of it. It says why before.
    Refused,
    /// An app reads this asset from what [`Server::replace_asset`] sent now.
    AssetReplaced(String),
    /// An app is gone.
    Disconnected,
}
/// Sends an app's bytecode to its running copies. See `aimer_hot_reload::Source::Network` for what is said.
///
/// Every app gets one thing at a time, and the next one is worked out from what it runs then. So a phone that is slow
/// or in the background never has to catch up with more than the newest program. Dropping the server ends all
/// connections.
///
/// # Examples
///
/// ```no_run
/// use aimer_bytecode::Program;
/// use aimer_hot_build::Server;
///
/// let server = Server::start(&["127.0.0.1".parse().unwrap()], "secret".into(), |event| println!("{event:?}")).unwrap();
/// println!("start the app with RELOAD={}", server.address());
/// server.publish(Program::new(std::fs::read("app.abc").unwrap()).unwrap());
/// ```
pub struct Server {
    shared: Arc<Shared>,
    addresses: Vec<SocketAddr>,
    secret: String,
}
struct Shared {
    apps: Mutex<Apps>,
    tell: Box<dyn Fn(Event) + Send + Sync>,
    closed: AtomicBool,
}
#[derive(Default)]
struct Apps {
    /// The newest program, last, and older ones that an app may still run.
    programs: Vec<Arc<Program>>,
    apps: Vec<App>,
    last: usize,
    /// The messages with the assets that are newer than the packaged ones, by key.
    assets: BTreeMap<String, Vec<u8>>,
}
struct App {
    id: usize,
    /// Written to by a thread of its own, since a suspended app stops reading.
    send: Sender<Vec<u8>>,
    stream: TcpStream,
    state: State,
    /// It said that it can replace assets. An older one would take them for a program.
    takes_assets: bool,
}
/// What is known about an app. Versions are the ones of [`Program::version`].
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct State {
    runs: u64,
    /// The last thing sent, and whether it was whole.
    sent: Option<(u64, bool)>,
    /// It has not been answered.
    waiting: bool,
}
#[derive(Debug, PartialEq)]
enum Next {
    Nothing,
    Whole,
    Change,
}
impl State {
    /// What to send to an app so that it runs `newest`. `known` tells whether a change from its version can be made.
    fn next(&self, newest: u64, known: bool) -> Next {
        if self.waiting || self.runs == newest || self.sent == Some((newest, true)) {
            // Also when it could not use the whole program: only another one can help then.
            Next::Nothing
        } else if known && self.sent != Some((newest, false)) {
            Next::Change
        } else {
            Next::Whole
        }
    }
}

impl Server {
    /// Waits for apps at free ports of these addresses. Only apps that know `secret` get anything.
    /// `tell` is called from other threads and must not call the server.
    pub fn start(
        addresses: &[IpAddr],
        secret: String,
        tell: impl Fn(Event) + Send + Sync + 'static,
    ) -> std::io::Result<Server> {
        let listeners = addresses
            .iter()
            .map(|a| TcpListener::bind((*a, 0)))
            .collect::<Result<Vec<_>, _>>()?;
        let mut server = Server {
            shared: Arc::new(Shared {
                apps: Mutex::default(),
                tell: Box::new(tell),
                closed: AtomicBool::new(false),
            }),
            addresses: vec![],
            secret,
        };
        for l in listeners {
            server.addresses.push(l.local_addr()?);
            let (shared, secret) = (server.shared.clone(), server.secret.clone());
            thread::spawn(move || {
                for stream in l.incoming().flatten() {
                    if shared.closed.load(SeqCst) {
                        return;
                    }
                    let (shared, secret) = (shared.clone(), secret.clone());
                    // An error only means that the app is gone.
                    thread::spawn(move || drop(serve(&shared, stream, &secret)));
                }
            });
        }
        Ok(server)
    }
    /// What the app needs in its environment variable `RELOAD`. It holds the secret.
    pub fn address(&self) -> String {
        let all: Vec<String> = self.addresses.iter().map(SocketAddr::to_string).collect();
        format!("{}@{}", self.secret, all.join(","))
    }
    /// Makes this the newest program, which all apps get.
    pub fn publish(&self, program: Program) {
        let mut apps = self.shared.lock();
        let program = Arc::new(program);
        // Going back to an older program must not leave it in here twice.
        apps.programs.retain(|p| p.version() != program.version());
        apps.programs.push(program);
        for i in 0..apps.apps.len() {
            advance(&mut apps, i, &self.shared)
        }
        let Apps { programs, apps, .. } = &mut *apps;
        let newest = programs.len() - 1;
        let mut i = 0;
        programs.retain(|p| {
            i += 1;
            let of = |s: &State| s.runs == p.version() || s.sent.is_some_and(|x| x.0 == p.version());
            i > newest || apps.iter().any(|a| of(&a.state))
        });
    }
    /// Gives all apps new contents for the asset `key`, also those that connect later: what was packaged with them is
    /// older. Returns whether every app that is connected can take it. One built with an older Aimer cannot.
    ///
    /// # Errors
    ///
    /// When it is too large to be sent.
    pub fn replace_asset(&self, key: &str, contents: &[u8]) -> Result<bool, String> {
        let message = asset_message(key, contents).ok_or_else(|| format!("{key} is too large to be sent"))?;
        let mut apps = self.shared.lock();
        for a in apps.apps.iter().filter(|a| a.takes_assets) {
            // An error means that the app is gone, which its reader notices.
            let _ = a.send.send(message.clone());
        }
        apps.assets.insert(key.to_owned(), message);
        Ok(apps.apps.iter().all(|a| a.takes_assets))
    }
    /// Asks all apps for a click at this point.
    pub fn click(&self, x: f64, y: f64) {
        let message = [&[255; 4][..], &x.to_le_bytes(), &y.to_le_bytes()].concat();
        for a in &self.shared.lock().apps {
            let _ = a.send.send(message.clone());
        }
    }
}
impl Drop for Server {
    fn drop(&mut self) {
        self.shared.closed.store(true, SeqCst);
        for a in &self.addresses {
            // Wakes the thread that waits for connections.
            let _ = TcpStream::connect_timeout(a, std::time::Duration::from_secs(1));
        }
        for a in &self.shared.lock().apps {
            let _ = a.stream.shutdown(Shutdown::Both);
        }
    }
}
impl Shared {
    fn lock(&self) -> std::sync::MutexGuard<'_, Apps> {
        self.apps.lock().expect("nothing panics while holding it")
    }
}
/// What `aimer_hot_reload::Source::Network` says about an asset. `None` when a length does not fit.
fn asset_message(key: &str, contents: &[u8]) -> Option<Vec<u8>> {
    let length = |b: &[u8]| u32::try_from(b.len()).ok().map(u32::to_le_bytes);
    Some(
        [
            &ASSET[..],
            &length(key.as_bytes())?,
            key.as_bytes(),
            &length(contents)?,
            contents,
        ]
        .concat(),
    )
}
/// Sends the app at `i` what it lacks, if anything.
fn advance(apps: &mut Apps, i: usize, shared: &Shared) {
    let Some(newest) = apps.programs.last() else { return };
    let app = &mut apps.apps[i];
    let old = apps.programs.iter().find(|p| p.version() == app.state.runs);
    let (bytes, whole) = match (app.state.next(newest.version(), old.is_some()), old) {
        (Next::Nothing, _) => return,
        (Next::Change, Some(old)) => (newest.since(old), false),
        _ => (newest.bytes().to_vec(), true),
    };
    app.state.sent = Some((newest.version(), whole));
    app.state.waiting = true;
    (shared.tell)(Event::Sent {
        bytes: bytes.len(),
        whole,
    });
    let length = u32::try_from(bytes.len()).expect("a program is smaller than 4 GB");
    // An error means that the app is gone, which its reader notices.
    let _ = app.send.send(length.to_le_bytes().to_vec());
    let _ = app.send.send(bytes);
}
fn serve(shared: &Shared, stream: TcpStream, secret: &str) -> std::io::Result<()> {
    let _ = stream.set_nodelay(true);
    let mut lines = BufReader::new(stream.try_clone()?);
    let mut first = String::new();
    // Whoever does not know the secret gets no chance to fill the memory either.
    lines.by_ref().take(secret.len() as u64 + 1).read_line(&mut first)?;
    if first.strip_suffix('\n') != Some(secret) {
        return stream.shutdown(Shutdown::Both);
    }
    let (send, receive) = channel::<Vec<u8>>();
    let mut out = stream.try_clone()?;
    thread::spawn(move || receive.iter().try_for_each(|b| out.write_all(&b)));
    let id = {
        let mut apps = shared.lock();
        apps.last += 1;
        let id = apps.last;
        // Nothing is sent before the app said what it runs.
        let state = State {
            waiting: true,
            ..State::default()
        };
        apps.apps.push(App {
            id,
            send,
            stream,
            state,
            takes_assets: false,
        });
        id
    };
    (shared.tell)(Event::Connected);
    for line in lines.lines().map_while(Result::ok) {
        if let Some(version) = line.strip_prefix("v ").and_then(|v| u64::from_str_radix(v, 16).ok()) {
            let mut apps = shared.lock();
            let Some(i) = apps.apps.iter().position(|a| a.id == id) else {
                break;
            };
            let state = &mut apps.apps[i].state;
            (state.runs, state.waiting) = (version, false);
            if apps.programs.last().is_some_and(|p| p.version() == version) {
                (shared.tell)(Event::Current)
            } else if apps
                .programs
                .last()
                .is_some_and(|p| apps.apps[i].state.sent == Some((p.version(), true)))
            {
                (shared.tell)(Event::Refused)
            }
            advance(&mut apps, i, shared)
        } else if line == "a" {
            let mut apps = shared.lock();
            let Apps { apps, assets, .. } = &mut *apps;
            let Some(app) = apps.iter_mut().find(|a| a.id == id) else {
                break;
            };
            app.takes_assets = true;
            for message in assets.values() {
                let _ = app.send.send(message.clone());
            }
        } else if let Some(key) = line.strip_prefix("a ") {
            (shared.tell)(Event::AssetReplaced(key.to_owned()))
        } else {
            (shared.tell)(Event::Said(line.strip_prefix("t ").unwrap_or(&line).to_owned()))
        }
    }
    shared.lock().apps.retain(|a| a.id != id);
    (shared.tell)(Event::Disconnected);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use aimer_bytecode::{Module, Ser, Update, open, seal};
    use std::sync::mpsc::Receiver;
    use std::time::Duration;

    fn program(n: u64) -> Program {
        let mut body = vec![];
        let types = vec![("app::State".to_owned(), n), ("app::Same".to_owned(), 0)];
        Module {
            types,
            ..Module::default()
        }
        .w(&mut body);
        Program::new(seal("", &body)).unwrap()
    }
    fn start() -> (Server, Receiver<Event>) {
        let (tell, events) = channel();
        let tell = Mutex::new(tell);
        let tell = move |e| drop(tell.lock().unwrap().send(e));
        (
            Server::start(&["127.0.0.1".parse().unwrap()], "secret".into(), tell).unwrap(),
            events,
        )
    }
    /// Stands in for the app.
    struct Phone(TcpStream);
    impl Phone {
        fn connect(server: &Server, secret: &str) -> Phone {
            let mut s = TcpStream::connect(server.addresses[0]).unwrap();
            s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
            writeln!(s, "{secret}").unwrap();
            Phone(s)
        }
        fn runs(&mut self, version: u64) {
            writeln!(self.0, "v {version:x}").unwrap()
        }
        fn receive(&mut self) -> Update {
            let mut n = [0; 4];
            self.0.read_exact(&mut n).unwrap();
            let mut b = vec![0; u32::from_le_bytes(n) as usize];
            self.0.read_exact(&mut b).unwrap();
            open(&b, "").unwrap()
        }
        fn hears_nothing(&mut self) {
            self.0.set_read_timeout(Some(Duration::from_millis(100))).unwrap();
            let e = self.0.read(&mut [0]).unwrap_err();
            assert!(
                matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut),
                "{e}"
            );
            self.0.set_read_timeout(Some(Duration::from_secs(5))).unwrap()
        }
    }

    #[test]
    fn an_app_gets_the_program_and_then_only_changes() {
        let (server, _events) = start();
        let mut phone = Phone::connect(&server, "secret");
        server.publish(program(1));
        phone.hears_nothing();
        phone.runs(0);
        let u = phone.receive();
        assert_eq!((u.base, u.module.types.len()), (None, 2));
        phone.runs(u.version);
        server.publish(program(2));
        let change = phone.receive();
        assert_eq!((change.base, change.module.types.len()), (Some(u.version), 1));
    }

    #[test]
    fn a_change_that_does_not_fit_is_followed_by_the_whole_program_once() {
        let (server, _events) = start();
        server.publish(program(1));
        let mut phone = Phone::connect(&server, "secret");
        phone.runs(program(1).version());
        phone.hears_nothing();
        server.publish(program(2));
        assert!(phone.receive().base.is_some());
        phone.runs(program(1).version());
        assert!(phone.receive().base.is_none());
        phone.runs(program(1).version());
        phone.hears_nothing();
        server.publish(program(3));
        assert!(phone.receive().base.is_some());
    }

    #[test]
    fn a_busy_app_skips_what_became_old_meanwhile() {
        let (server, _events) = start();
        server.publish(program(1));
        let mut phone = Phone::connect(&server, "secret");
        phone.runs(0);
        assert_eq!(phone.receive().version, program(1).version());
        for n in 2..=5 {
            server.publish(program(n))
        }
        phone.hears_nothing();
        phone.runs(program(1).version());
        let u = phone.receive();
        assert_eq!((u.base, u.version), (Some(program(1).version()), program(5).version()));
    }

    #[test]
    fn an_app_of_another_server_gets_everything() {
        let (server, _events) = start();
        server.publish(program(1));
        let mut phone = Phone::connect(&server, "secret");
        phone.runs(77);
        assert!(phone.receive().base.is_none());
    }

    #[test]
    fn a_wrong_secret_gets_nothing() {
        let (server, events) = start();
        server.publish(program(1));
        for wrong in ["", "wrong!", "secretsecret"] {
            let mut phone = Phone::connect(&server, wrong);
            let _ = writeln!(phone.0, "v 0");
            // Closed, with or without unread input on the other side.
            assert!(matches!(phone.0.read(&mut [0]), Ok(0) | Err(_)), "{wrong}");
        }
        assert!(events.try_recv().is_err());
    }

    #[test]
    fn people_hear_what_the_app_says_and_when_it_leaves() {
        let (server, events) = start();
        let next = || events.recv_timeout(Duration::from_secs(5)).unwrap();
        let mut phone = Phone::connect(&server, "secret");
        assert_eq!(next(), Event::Connected);
        writeln!(phone.0, "t 3 replaced").unwrap();
        assert_eq!(next(), Event::Said("3 replaced".into()));
        drop(phone);
        assert_eq!(next(), Event::Disconnected);
        let mut phone = Phone::connect(&server, "secret");
        assert_eq!(next(), Event::Connected);
        drop(server);
        assert_eq!(phone.0.read(&mut [0]).unwrap(), 0);
    }

    #[test]
    fn a_click_says_where() {
        let (server, events) = start();
        let mut phone = Phone::connect(&server, "secret");
        events.recv_timeout(Duration::from_secs(5)).unwrap();
        server.click(1.5, -2.0);
        let mut b = [0; 20];
        phone.0.read_exact(&mut b).unwrap();
        assert_eq!(b[..4], [255; 4]);
        assert_eq!(f64::from_le_bytes(b[4..12].try_into().unwrap()), 1.5);
        assert_eq!(f64::from_le_bytes(b[12..].try_into().unwrap()), -2.0);
    }

    #[test]
    fn a_replaced_asset_goes_to_apps_that_take_it_now_or_connect_later() {
        let (server, events) = start();
        let next = || events.recv_timeout(Duration::from_secs(5)).unwrap();
        let expected = [&[254, 255, 255, 255, 3, 0, 0, 0][..], b"a/b", &[2, 0, 0, 0], b"hi"].concat();
        let hears = |phone: &mut Phone| {
            let mut b = vec![0; expected.len()];
            phone.0.read_exact(&mut b).unwrap();
            assert_eq!(b, expected);
        };
        let mut phone = Phone::connect(&server, "secret");
        assert_eq!(next(), Event::Connected);
        writeln!(phone.0, "a\nt ready").unwrap();
        assert_eq!(next(), Event::Said("ready".into()));
        assert_eq!(server.replace_asset("a/b", b"old"), Ok(true));
        let mut old = vec![0; expected.len() + 1];
        phone.0.read_exact(&mut old).unwrap();
        assert_eq!(server.replace_asset("a/b", b"hi"), Ok(true));
        hears(&mut phone);
        writeln!(phone.0, "a a/b").unwrap();
        assert_eq!(next(), Event::AssetReplaced("a/b".into()));

        let mut later = Phone::connect(&server, "secret");
        writeln!(later.0, "a").unwrap();
        hears(&mut later);
    }

    #[test]
    fn an_app_that_knows_no_assets_only_gets_programs() {
        let (server, events) = start();
        let mut phone = Phone::connect(&server, "secret");
        assert_eq!(events.recv_timeout(Duration::from_secs(5)), Ok(Event::Connected));
        assert_eq!(server.replace_asset("a/b", b"hi"), Ok(false));
        server.publish(program(1));
        phone.runs(0);
        assert_eq!(phone.receive().version, program(1).version());
    }

    /// An app that takes some changes and refuses others, while programs come in any order, ends with the newest.
    #[test]
    fn any_order_of_events_ends_with_the_newest_program() {
        for seed in 1..=500u64 {
            let mut random = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
            let mut next = |n: u64| {
                random ^= random << 13;
                random ^= random >> 7;
                random ^= random << 17;
                random % n
            };
            let (mut state, mut newest, mut runs) = (State::default(), 1, 0);
            for step in 0..60 {
                if step < 50 && next(3) == 0 {
                    newest = 1 + next(4)
                }
                if state.waiting && (next(2) == 0 || step >= 50) {
                    let (version, whole) = state.sent.expect("something is on its way");
                    if whole || next(2) == 0 {
                        runs = version
                    }
                    (state.runs, state.waiting) = (runs, false);
                }
                let what = state.next(newest, state.runs != 0);
                if what != Next::Nothing {
                    state.sent = Some((newest, what == Next::Whole));
                    state.waiting = true
                }
            }
            assert_eq!(runs, newest, "seed {seed}");
        }
    }
}
