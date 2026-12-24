use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::time::Duration;

use aimer_inspect::Tree;

use crate::{Command, Endpoint, Role};

/// How long a picture may take: capturing it waits for a frame, and it is then
/// shrunk, encoded and sent.
const PICTURE_TIMEOUT: Duration = Duration::from_secs(20);

/// A picture of the app's window, as the app encoded it.
#[derive(Clone, Debug, PartialEq)]
pub struct Screenshot {
    /// The MIME type of `bytes`: `image/png` or `image/jpeg`.
    pub mime: String,
    /// The picture's width in pixels.
    pub width: u32,
    /// The picture's height in pixels.
    pub height: u32,
    /// How many of the picture's pixels make a logical pixel of the window: `1`
    /// for the default, where a point in the picture is a point to click, and less
    /// when it was asked to be smaller.
    pub scale: f32,
    /// The encoded picture, ready to write to a file.
    pub bytes: Vec<u8>,
}

/// How long a connect, a write or a reply may take before the call fails.
const TIMEOUT: Duration = Duration::from_secs(5);

/// Sends synthetic input to an app running a [`Server`](crate::Server).
///
/// Each [`send`](Client::send) waits for the server's answer, so a command that
/// returned `Ok` has been handed to the application's event loop, and one the
/// server refused comes back as an error rather than being lost.
///
/// # Examples
///
/// ```no_run
/// use aimer_prendre::{Client, Command, Endpoint};
///
/// let endpoint = Endpoint::load("aimer-prendre.endpoint")?;
/// let mut app = Client::connect(&endpoint)?;
/// app.send(&"down 120 48".parse::<Command>().expect("valid command"))?;
/// app.send(&Command::Text("hello".into()))?;
/// # Ok::<(), std::io::Error>(())
/// ```
pub struct Client {
    reader: BufReader<TcpStream>,
    writer: TcpStream,
}

impl Client {
    /// Connects and proves knowledge of the endpoint's token.
    ///
    /// # Errors
    ///
    /// [`io::ErrorKind::PermissionDenied`] when the token is wrong, and
    /// [`io::ErrorKind::ConnectionRefused`] when the server is full.
    pub fn connect(endpoint: &Endpoint) -> io::Result<Self> {
        Self::open(endpoint, None, Role::Agent)
    }

    /// Connects like [`Client::connect`], and tells the app who is attached.
    ///
    /// The app shows `name` for as long as this client stays connected, so give
    /// it the tool's name (`aimer-cli`, `mcp:claude`) and keep the client alive
    /// for as long as the tool is attached. A name is one to 32 characters from
    /// letters, digits and `. _ : / @ + -`.
    ///
    /// # Errors
    ///
    /// [`io::ErrorKind::InvalidInput`] for a name that is not one, and those of
    /// [`Client::connect`].
    pub fn connect_as(endpoint: &Endpoint, name: &str) -> io::Result<Self> {
        Self::connect_with(endpoint, name, Role::Agent)
    }

    /// Connects, naming this client and saying what it is for.
    ///
    /// The tool that launched the app and holds a connection for the whole run
    /// says [`Role::Launcher`], so the app does not take its presence for someone
    /// controlling it; an agent says [`Role::Agent`], which is what
    /// [`Client::connect_as`] does.
    ///
    /// # Errors
    ///
    /// [`io::ErrorKind::InvalidInput`] for a name that is not one, and those of
    /// [`Client::connect`].
    pub fn connect_with(endpoint: &Endpoint, name: &str, role: Role) -> io::Result<Self> {
        if !crate::hello::is_valid_name(name) {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "not a valid client name"));
        }
        Self::open(endpoint, Some(name), role)
    }

    fn open(endpoint: &Endpoint, name: Option<&str>, role: Role) -> io::Result<Self> {
        let writer = TcpStream::connect_timeout(&endpoint.addr(), TIMEOUT)?;
        writer.set_nodelay(true)?;
        writer.set_read_timeout(Some(TIMEOUT))?;
        writer.set_write_timeout(Some(TIMEOUT))?;
        let mut client = Self {
            reader: BufReader::new(writer.try_clone()?),
            writer,
        };
        let hello = crate::hello::line(endpoint.token(), name, role);
        client.writer.write_all(format!("{hello}\n").as_bytes())?;
        match client.reply()?.as_str() {
            "ok" => Ok(client),
            "err busy" => Err(io::Error::new(io::ErrorKind::ConnectionRefused, "server is busy")),
            // An app from before this role answers the same way as to a bad token.
            _ if role == Role::Inspector => Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "refused: the token is wrong, or the app's `aimer` is older than the inspector",
            )),
            _ => Err(io::Error::new(io::ErrorKind::PermissionDenied, "the token was refused")),
        }
    }

    /// Sends one command and waits for the app to take it.
    ///
    /// # Errors
    ///
    /// [`io::ErrorKind::InvalidInput`] when the server refused the command (it
    /// was malformed, or the app is not running its event loop yet), carrying the
    /// server's reason; any other kind means the connection failed.
    pub fn send(&mut self, command: &Command) -> io::Result<()> {
        self.writer.write_all(format!("{command}\n").as_bytes())?;
        match self.reply()? {
            ok if ok == "ok" => Ok(()),
            err => Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                err.strip_prefix("err ").unwrap_or(&err).to_owned(),
            )),
        }
    }

    /// Asks for a picture of the app's window and reads it.
    ///
    /// `width` is the widest it may be; without it the picture is the window's
    /// logical width, so a point in it is a point that can be clicked, and `0`
    /// keeps the real pixels. `jpeg` is a quality from 1 to 100 for a much smaller
    /// JPEG; without it the picture is a lossless PNG.
    ///
    /// # Errors
    ///
    /// [`io::ErrorKind::InvalidInput`] with the server's reason when it could not
    /// take the picture — the renderer cannot capture, the window is hidden, or
    /// the picture is too big — and any other kind when the connection failed.
    pub fn screenshot(&mut self, width: Option<u32>, jpeg: Option<u8>) -> io::Result<Screenshot> {
        let line = Command::Screenshot { width, jpeg }.to_string();
        self.writer.write_all(format!("{line}\n").as_bytes())?;
        // A picture is drawn, shrunk, encoded and sent: longer than an input.
        self.writer.set_read_timeout(Some(PICTURE_TIMEOUT))?;
        let outcome = self.read_picture();
        self.writer.set_read_timeout(Some(TIMEOUT))?;
        outcome
    }

    /// Asks for a snapshot of the app's widget tree.
    ///
    /// # Errors
    ///
    /// [`io::ErrorKind::InvalidInput`] with the server's reason when the app
    /// could not answer — its window is hidden, or the server is older than this
    /// command — and any other kind when the connection failed or the reply was
    /// not a tree.
    pub fn tree(&mut self) -> io::Result<Tree> {
        self.writer.write_all(format!("{}\n", Command::Tree).as_bytes())?;
        // The app answers as it ends a frame, and may be slow to get to one.
        self.writer.set_read_timeout(Some(PICTURE_TIMEOUT))?;
        let outcome = self.read_tree();
        self.writer.set_read_timeout(Some(TIMEOUT))?;
        outcome
    }

    fn read_tree(&mut self) -> io::Result<Tree> {
        let header = self.reply()?;
        let bad = |why: &str| io::Error::new(io::ErrorKind::InvalidData, why.to_owned());
        let Some(length) = header.strip_prefix("ok tree ") else {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                header.strip_prefix("err ").unwrap_or(&header).to_owned(),
            ));
        };
        let length: usize = length.parse().map_err(|_| bad("a malformed tree header"))?;
        if length > crate::command::MAX_TREE_BYTES {
            return Err(bad("a tree larger than the limit"));
        }
        let mut bytes = vec![0u8; length];
        self.reader.read_exact(&mut bytes)?;
        let text = String::from_utf8(bytes).map_err(|_| bad("a tree that is not text"))?;
        text.parse().map_err(|e: aimer_inspect::ParseError| bad(&e.to_string()))
    }

    fn read_picture(&mut self) -> io::Result<Screenshot> {
        let header = self.reply()?;
        let bad = || io::Error::new(io::ErrorKind::InvalidData, "a malformed screenshot header");
        let mut words = header.split_ascii_whitespace();
        let (Some("ok"), Some("image")) = (words.next(), words.next()) else {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                header.strip_prefix("err ").unwrap_or(&header).to_owned(),
            ));
        };
        let mime = words.next().ok_or_else(bad)?.to_owned();
        let length: usize = words.next().and_then(|w| w.parse().ok()).ok_or_else(bad)?;
        let width: u32 = words.next().and_then(|w| w.parse().ok()).ok_or_else(bad)?;
        let height: u32 = words.next().and_then(|w| w.parse().ok()).ok_or_else(bad)?;
        let scale: f32 = words.next().and_then(|w| w.parse().ok()).ok_or_else(bad)?;
        if length > crate::command::MAX_IMAGE_BYTES {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "a screenshot larger than the limit",
            ));
        }
        let mut bytes = vec![0u8; length];
        self.reader.read_exact(&mut bytes)?;
        Ok(Screenshot {
            mime,
            width,
            height,
            scale,
            bytes,
        })
    }

    /// The [`PROTOCOL_VERSION`](crate::PROTOCOL_VERSION) the app speaks, or `0`
    /// for an app from before there was one.
    ///
    /// # Errors
    ///
    /// When the connection fails or the reply is not one an app gives.
    pub fn protocol_version(&mut self) -> io::Result<u32> {
        self.writer.write_all(b"version\n")?;
        let reply = self.reply()?;
        // An app from before versions takes it for a command it does not have.
        if reply.starts_with("err ") {
            return Ok(0);
        }
        reply
            .strip_prefix("ok version ")
            .and_then(|version| version.parse().ok())
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "not a version"))
    }

    /// How things stand in the app: whether its tree changed, and what was
    /// picked in it.
    ///
    /// # Errors
    ///
    /// When the connection fails or the reply is not a status.
    pub fn status(&mut self) -> io::Result<crate::Status> {
        let reply = self.request("watch")?;
        reply
            .strip_prefix("ok watch ")
            .and_then(|status| status.parse().ok())
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "not a status"))
    }

    /// Has the app draw a box over `element`, or over nothing.
    ///
    /// Only a client that connected as [`Role::Inspector`] may ask.
    ///
    /// # Errors
    ///
    /// [`io::ErrorKind::InvalidInput`] when the app refused, and any other kind
    /// when the connection failed.
    pub fn highlight(&mut self, element: Option<u64>) -> io::Result<()> {
        let line = match element {
            Some(element) => format!("highlight {element}"),
            None => "highlight off".to_owned(),
        };
        self.done(&line)
    }

    /// Makes the app's presses pick elements instead of acting on them, or gives
    /// it its presses back. This is on from the moment an inspector connects.
    /// [`Client::status`] then says what was picked.
    ///
    /// Only a client that connected as [`Role::Inspector`] may ask.
    ///
    /// # Errors
    ///
    /// Those of [`Client::highlight`].
    pub fn pick(&mut self, picking: bool) -> io::Result<()> {
        self.done(if picking { "pick on" } else { "pick off" })
    }

    /// The timings of the frames after the one numbered `since`, or of every one
    /// the app kept. The app times its frames from the first time this is asked
    /// until [`Client::stop_frames`] or the last inspector leaves, so the first
    /// answer is usually empty.
    ///
    /// Only a client that connected as [`Role::Inspector`] may ask.
    ///
    /// # Errors
    ///
    /// Those of [`Client::highlight`], the refusal also coming from an app older
    /// than this request, and [`io::ErrorKind::InvalidData`] when the reply is
    /// not frames.
    pub fn frames(&mut self, since: Option<u64>) -> io::Result<aimer_inspect::Frames> {
        let reply = match since {
            Some(index) => self.request(&format!("frames {index}")),
            None => self.request("frames all"),
        }?;
        self.body(&reply, "ok frames ")
    }

    /// What the app costs its machine, and what it runs on.
    ///
    /// Only a client that connected as [`Role::Inspector`] may ask.
    ///
    /// # Errors
    ///
    /// Those of [`Client::frames`].
    pub fn vitals(&mut self) -> io::Result<aimer_inspect::Vitals> {
        let reply = self.request("vitals")?;
        self.body(&reply, "ok vitals ")
    }

    /// Reads what follows `reply`, a line of `header` and the length of it.
    fn body<T: std::str::FromStr<Err: std::fmt::Display>>(&mut self, reply: &str, header: &str) -> io::Result<T> {
        let bad = |why: String| io::Error::new(io::ErrorKind::InvalidData, why);
        let length: usize = reply
            .strip_prefix(header)
            .and_then(|length| length.parse().ok())
            .ok_or_else(|| bad(format!("a malformed header: {reply}")))?;
        if length > crate::command::MAX_TREE_BYTES {
            return Err(bad("a reply larger than the limit".to_owned()));
        }
        let mut bytes = vec![0u8; length];
        self.reader.read_exact(&mut bytes)?;
        let text = String::from_utf8(bytes).map_err(|_| bad("a reply that is not text".to_owned()))?;
        text.parse().map_err(|error: T::Err| bad(error.to_string()))
    }

    /// Has the app stop timing its frames.
    ///
    /// # Errors
    ///
    /// Those of [`Client::highlight`].
    pub fn stop_frames(&mut self) -> io::Result<()> {
        self.done("frames off")
    }

    /// Sends `line` and reads the line that answers it.
    fn request(&mut self, line: &str) -> io::Result<String> {
        self.writer.write_all(format!("{line}\n").as_bytes())?;
        let reply = self.reply()?;
        match reply.strip_prefix("err ") {
            Some(reason) => Err(io::Error::new(io::ErrorKind::InvalidInput, reason.to_owned())),
            None => Ok(reply),
        }
    }

    fn done(&mut self, line: &str) -> io::Result<()> {
        self.request(line).map(|_| ())
    }

    fn reply(&mut self) -> io::Result<String> {
        let mut reply = String::new();
        if self.reader.read_line(&mut reply)? == 0 {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        reply.truncate(reply.trim_end().len());
        Ok(reply)
    }
}
