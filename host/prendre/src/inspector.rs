//! An inspector's connection to a running app.

use std::io;
use std::sync::{Arc, Mutex};

use crate::{Client, Endpoint, Frames, PROTOCOL_VERSION, Role, Status, Tree, Vitals};

/// The connection an inspector reads and drives an app over.
///
/// It is held for as long as the link is, clones sharing it, which is what keeps
/// the app's inspector badge up. It is made again when the app is somewhere else
/// or was started again.
///
/// # Examples
///
/// ```no_run
/// use aimer_prendre::{Endpoint, InspectorLink};
///
/// let app: Endpoint = "127.0.0.1:4001 0123abcd".parse()?;
/// let link = InspectorLink::default();
/// println!("{} elements", link.tree(&app)?.nodes.len());
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[derive(Clone, Default)]
pub struct InspectorLink {
    held: Arc<Mutex<Option<(Endpoint, Client)>>>,
}

impl InspectorLink {
    /// The widget tree of the app at `endpoint` as it is now, over the held
    /// connection when there is a working one.
    ///
    /// It blocks, so call it off a UI thread.
    ///
    /// # Errors
    ///
    /// When the app cannot be reached or does not answer, and, with
    /// [`io::ErrorKind::Unsupported`], when it speaks another
    /// [`PROTOCOL_VERSION`]; the message says which side to update.
    pub fn tree(&self, endpoint: &Endpoint) -> io::Result<Tree> {
        self.over(endpoint, Client::tree)
    }

    /// How things stand in the app: whether its tree changed since it was read,
    /// and what was picked in it. Cheap for the app, so it can be polled.
    ///
    /// # Errors
    ///
    /// Those of [`InspectorLink::tree`].
    pub fn status(&self, endpoint: &Endpoint) -> io::Result<Status> {
        self.over(endpoint, Client::status)
    }

    /// Has the app draw a box over `element`, or over nothing. The box goes
    /// when the inspector does.
    ///
    /// # Errors
    ///
    /// Those of [`InspectorLink::tree`].
    pub fn highlight(&self, endpoint: &Endpoint, element: Option<u64>) -> io::Result<()> {
        self.over(endpoint, |client| client.highlight(element))
    }

    /// Makes the app's presses pick elements instead of acting on them, or not.
    ///
    /// # Errors
    ///
    /// Those of [`InspectorLink::tree`].
    pub fn pick(&self, endpoint: &Endpoint, picking: bool) -> io::Result<()> {
        self.over(endpoint, |client| client.pick(picking))
    }

    /// The app's frame timings, as [`Client::frames`].
    ///
    /// # Errors
    ///
    /// Those of [`InspectorLink::tree`].
    pub fn frames(&self, endpoint: &Endpoint, since: Option<u64>) -> io::Result<Frames> {
        self.over(endpoint, |client| client.frames(since))
    }

    /// What the app costs and runs on, as [`Client::vitals`].
    ///
    /// # Errors
    ///
    /// Those of [`InspectorLink::tree`].
    pub fn vitals(&self, endpoint: &Endpoint) -> io::Result<Vitals> {
        self.over(endpoint, Client::vitals)
    }

    /// Has the app stop timing its frames.
    ///
    /// # Errors
    ///
    /// Those of [`InspectorLink::tree`].
    pub fn stop_frames(&self, endpoint: &Endpoint) -> io::Result<()> {
        self.over(endpoint, Client::stop_frames)
    }

    /// Asks over the held connection, making it first if there is none for
    /// `endpoint`.
    fn over<T>(&self, endpoint: &Endpoint, mut ask: impl FnMut(&mut Client) -> io::Result<T>) -> io::Result<T> {
        let mut held = self
            .held
            .lock()
            .expect("no request panics while holding the connection");
        if let Some((at, client)) = held.as_mut()
            && at == endpoint
        {
            match ask(client) {
                Ok(answer) => return Ok(answer),
                // The app answered, so the connection is fine.
                Err(error) if error.kind() == io::ErrorKind::InvalidInput => return Err(error),
                Err(_) => {}
            }
        }
        // Another app, or one that was started again: the old connection goes
        // first, so the old app stops saying it is inspected.
        *held = None;
        let mut client = Client::connect_with(endpoint, "inspector", Role::Inspector)?;
        check_version(client.protocol_version()?)?;
        let (_, client) = held.insert((endpoint.clone(), client));
        let answer = ask(client);
        // A reply that never came may still arrive, and would be read as the
        // next one's.
        if answer
            .as_ref()
            .is_err_and(|error| matches!(error.kind(), io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock))
        {
            *held = None;
        }
        answer
    }
}

/// Refuses an app that speaks another version, saying which side to update.
fn check_version(app: u32) -> io::Result<()> {
    let update = match app.cmp(&PROTOCOL_VERSION) {
        std::cmp::Ordering::Equal => return Ok(()),
        std::cmp::Ordering::Less => "older than the inspector: update `aimer` in the app",
        std::cmp::Ordering::Greater => "newer than the inspector: update it with `aimer inspect --install`",
    };
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        format!("this app's `aimer` is {update} (app protocol {app}, inspector {PROTOCOL_VERSION})"),
    ))
}

#[cfg(test)]
mod tests {
    use std::io::{BufRead, BufReader, Write};
    use std::net::TcpListener;

    use super::*;

    /// An app that says `answer` when asked its version.
    fn app_answering(answer: &'static str) -> Endpoint {
        let listener = TcpListener::bind(("127.0.0.1", 0)).expect("a port");
        let endpoint = Endpoint::new(listener.local_addr().expect("an address"), "token").expect("an endpoint");
        std::thread::spawn(move || {
            let (stream, _) = listener.accept().expect("a client");
            let mut writer = stream.try_clone().expect("a writer");
            for line in BufReader::new(stream).lines() {
                let reply = match line.expect("a line").as_str() {
                    "version" => answer,
                    "tree" => "ok tree 0",
                    _ => "ok",
                };
                if writeln!(writer, "{reply}").is_err() {
                    break;
                }
            }
        });
        endpoint
    }

    #[test]
    fn an_app_of_the_same_version_is_read() {
        InspectorLink::default()
            .tree(&app_answering("ok version 1"))
            .expect("read");
    }

    #[test]
    fn an_app_from_before_versions_is_told_to_update() {
        let error = InspectorLink::default()
            .tree(&app_answering("err unknown command"))
            .expect_err("too old");
        assert_eq!(error.kind(), io::ErrorKind::Unsupported);
        assert!(error.to_string().contains("update `aimer` in the app"), "{error}");
    }

    #[test]
    fn a_newer_app_says_to_update_the_inspector() {
        let error = InspectorLink::default()
            .tree(&app_answering("ok version 99"))
            .expect_err("too new");
        assert_eq!(error.kind(), io::ErrorKind::Unsupported);
        assert!(error.to_string().contains("aimer inspect --install"), "{error}");
    }

    #[cfg(feature = "host")]
    mod with_a_server {
        use crate::{Attached, Config, Server};

        use super::*;

        type Heard = Arc<Mutex<Vec<Vec<(String, Role)>>>>;

        /// A stand-in app that notes who is attached, each time that changes.
        fn app(config: Config) -> (Server, Heard) {
            let heard = Heard::default();
            let note = heard.clone();
            let server = Server::start_with_sources(
                config,
                |_| true,
                move |attached: &[Attached]| {
                    let who = attached.iter().map(|a| (a.name.clone(), a.role)).collect();
                    note.lock().expect("heard").push(who);
                },
                || Err(aimer_capture::CaptureError::Unsupported),
                || Ok(Arc::new(Tree::default())),
            )
            .expect("a stand-in app");
            (server, heard)
        }

        fn attached_once() -> Vec<Vec<(String, Role)>> {
            vec![vec![("inspector".to_owned(), Role::Inspector)]]
        }

        #[test]
        fn it_stays_attached_as_an_inspector_from_one_read_to_the_next() {
            let (server, heard) = app(Config::new());
            let link = InspectorLink::default();
            link.tree(server.endpoint()).expect("first read");
            link.tree(server.endpoint()).expect("second read");
            std::thread::sleep(std::time::Duration::from_millis(300));
            assert_eq!(
                *heard.lock().expect("heard"),
                attached_once(),
                "one connection, still open"
            );
        }

        #[test]
        fn an_app_started_again_at_the_same_endpoint_is_attached_to_again() {
            let (first, _) = app(Config::new());
            let endpoint = first.endpoint().clone();
            let link = InspectorLink::default();
            link.tree(&endpoint).expect("first run");
            drop(first);
            std::thread::sleep(std::time::Duration::from_millis(300));

            let (_second, heard) = app(Config::new().port(endpoint.addr().port()).token(endpoint.token()));
            link.tree(&endpoint).expect("second run");
            assert_eq!(*heard.lock().expect("heard"), attached_once());
        }

        #[test]
        fn an_inspector_highlights_picks_and_asks_how_things_stand() {
            let (server, _) = app(Config::new());
            let endpoint = server.endpoint();
            let link = InspectorLink::default();

            link.highlight(endpoint, Some(7)).expect("highlight");
            link.pick(endpoint, true).expect("pick");
            assert_eq!(aimer_platform::inspect::highlight(), Some(7));
            assert!(link.status(endpoint).expect("a status").picking);

            aimer_platform::inspect::record_pick(9);
            let status = link.status(endpoint).expect("a status");
            assert_eq!((status.picked, status.picking), (Some(9), true));
            link.pick(endpoint, false).expect("let go");
            assert!(!link.status(endpoint).expect("a status").picking);

            link.highlight(endpoint, None).expect("no highlight");
            assert_eq!(aimer_platform::inspect::highlight(), None);
        }

        #[test]
        fn nobody_but_an_inspector_may_make_the_app_draw_or_take_its_clicks() {
            let (server, _) = app(Config::new());
            let mut agent = Client::connect(server.endpoint()).expect("connect");
            for refused in [agent.pick(true), agent.highlight(Some(3))] {
                assert_eq!(refused.expect_err("refused").kind(), io::ErrorKind::InvalidInput);
            }
            assert!(agent.status().is_ok(), "asking changes nothing");
        }

        #[test]
        fn a_server_says_which_version_it_speaks() {
            let (server, _) = app(Config::new());
            let mut client = Client::connect(server.endpoint()).expect("connect");
            assert_eq!(client.protocol_version().expect("a version"), PROTOCOL_VERSION);
        }
    }
}
