//! Where new bytecode comes from.
use crate::{assets, reload::submit};
use std::io::{Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::sync::Mutex;
use std::time::Duration;

/// Where a running app gets newer bytecode.
pub enum Source {
    /// Nowhere: the app stays as it was loaded.
    None,
    /// Another process, usually on another computer because a phone cannot compile. The app connects to
    /// `address` and keeps trying. There may be several addresses, separated by commas, of which the first that
    /// answers is used, and in front of them a password that ends with `@`: `secret@10.0.0.2:7878,[fd00::1]:7878`.
    ///
    /// The app sends lines of text. The first is the password. After that, a line `v` with a hexadecimal
    /// number names the version that runs: once at the beginning, 0 when there is none, and once after every
    /// module that arrived, whether it could be used or not. All other lines start with `t` and are for people.
    ///
    /// The other side sends modules, each after its length as a little-endian `u32`, and always waits for the
    /// answer to the last one. If the version is one it knows, it may send only the change from it, see
    /// `aimer_bytecode::Program`. When that does not fit, the answer is still the old version, and the whole module
    /// has to follow. In place of a module, the length `u32::MAX` and two `f64` ask for `click` at that point.
    ///
    /// A line `a` at the beginning says that the app can replace assets. Then the length `u32::MAX - 1` may come in
    /// place of a module, followed by the key of an asset and its contents, each after its own length. Once the widgets
    /// are about to be built with it, the app answers with a line of `a` and the key.
    Network {
        address: String,
        click: Option<fn(f64, f64)>,
    },
}
impl Source {
    /// The address in the environment variable `RELOAD`, or nowhere without it.
    ///
    /// Android starts apps without an environment of their own. There it is in the file `aimer_reload` among the app's
    /// files, which no other app can read. `adb shell run-as` can write it when the app is built for debugging.
    pub fn from_env() -> Source {
        given().map_or(Source::None, |address| Source::Network { address, click: None })
    }
    /// Sets what a click asked for by the other computer does. For tests that cannot touch the screen.
    pub fn on_click(mut self, f: fn(f64, f64)) -> Source {
        if let Source::Network { click, .. } = &mut self {
            *click = Some(f)
        }
        self
    }
}
#[cfg(not(target_os = "android"))]
fn given() -> Option<String> {
    std::env::var("RELOAD").ok()
}
#[cfg(target_os = "android")]
fn given() -> Option<String> {
    let app = aimer_quiver::aimer_app::ANDROID_APP.get()?;
    let text = std::fs::read_to_string(app.internal_data_path()?.join("aimer_reload")).ok()?;
    let address = text.trim();
    (!address.is_empty()).then(|| address.to_owned())
}
/// The other computer, while there is a connection.
static PEER: Mutex<Option<TcpStream>> = Mutex::new(None);
/// Shows a line in the app's own output and on the other computer.
pub(crate) fn say(s: &str) {
    eprintln!("[reload] {s}");
    tell(|p| s.lines().try_for_each(|l| writeln!(p, "t {l}")))
}
/// Answers a module with the version that runs now.
pub(crate) fn answer() {
    let version = aimer_vm::vm().version();
    tell(|p| writeln!(p, "v {version:x}"))
}
/// Says that an asset is replaced.
pub(crate) fn answer_asset(key: &str) {
    tell(|p| writeln!(p, "a {key}"))
}
fn tell(what: impl FnOnce(&mut TcpStream) -> std::io::Result<()>) {
    if let Some(p) = PEER.lock().expect("nothing panics while holding it").as_mut() {
        // An error means that the other side is gone, which `listen` notices.
        let _ = what(p);
    }
}
pub(crate) fn start(source: Source) {
    match source {
        Source::None => {}
        Source::Network { address, click } => {
            std::thread::spawn(move || listen(&address, click));
        }
    }
}
/// Splits off the password.
fn secret(address: &str) -> (&str, &str) {
    address.rsplit_once('@').unwrap_or(("", address))
}
/// Connects to the first of the addresses that answers.
fn connect(addresses: &str) -> Option<TcpStream> {
    let all = addresses
        .split(',')
        .filter_map(|a| a.trim().to_socket_addrs().ok())
        .flatten();
    all.into_iter()
        .find_map(|a| TcpStream::connect_timeout(&a, Duration::from_secs(2)).ok())
}
fn listen(address: &str, click: Option<fn(f64, f64)>) {
    let (secret, addresses) = secret(address);
    loop {
        if let Some(mut peer) = connect(addresses) {
            let _ = peer.set_nodelay(true);
            let _ = writeln!(peer, "{secret}");
            *PEER.lock().expect("nothing panics while holding it") = peer.try_clone().ok();
            tell(|p| writeln!(p, "a"));
            answer();
            // An error only means that the other side is gone.
            let _ = receive(peer, click);
            *PEER.lock().expect("nothing panics while holding it") = None;
        }
        std::thread::sleep(Duration::from_millis(500));
    }
}
/// Stands in place of the length of a module when an asset follows.
const ASSET: [u8; 4] = (u32::MAX - 1).to_le_bytes();
fn receive(mut peer: TcpStream, click: Option<fn(f64, f64)>) -> std::io::Result<()> {
    loop {
        let mut n = [0; 4];
        peer.read_exact(&mut n)?;
        if n == [255; 4] {
            let (mut x, mut y) = ([0; 8], [0; 8]);
            peer.read_exact(&mut x)?;
            peer.read_exact(&mut y)?;
            if let Some(f) = click {
                f(f64::from_le_bytes(x), f64::from_le_bytes(y))
            }
            continue;
        }
        if n == ASSET {
            let key = sized(&mut peer)?;
            let contents = sized(&mut peer)?;
            assets::replace(&String::from_utf8_lossy(&key), &contents);
            continue;
        }
        submit(rest(&mut peer, n)?, "")
    }
}
/// Reads a length and what it is the length of.
fn sized(from: &mut impl Read) -> std::io::Result<Vec<u8>> {
    let mut n = [0; 4];
    from.read_exact(&mut n)?;
    rest(from, n)
}
fn rest(from: &mut impl Read, length: [u8; 4]) -> std::io::Result<Vec<u8>> {
    let mut b = vec![0; u32::from_le_bytes(length) as usize];
    from.read_exact(&mut b)?;
    Ok(b)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;

    #[test]
    fn a_password_is_what_comes_before_the_last_at_sign() {
        assert_eq!(secret("abc@10.0.0.2:7878"), ("abc", "10.0.0.2:7878"));
        assert_eq!(secret("10.0.0.2:7878,[::1]:1"), ("", "10.0.0.2:7878,[::1]:1"));
    }

    #[test]
    fn an_asset_between_modules_is_replaced() {
        let other = TcpListener::bind("127.0.0.1:0").expect("a port");
        let app = TcpStream::connect(other.local_addr().expect("bound")).expect("it listens");
        let (mut server, _) = other.accept().expect("connected");
        let key = b"tests/received.txt";
        let message = [&ASSET[..], &(key.len() as u32).to_le_bytes(), key, &3u32.to_le_bytes(), b"new"].concat();
        server.write_all(&message).expect("sent");
        drop(server);
        receive(app, None).expect_err("the other side is gone");
        let file = aimer_live_assets::path("tests/received.txt").expect("replaced");
        assert_eq!(std::fs::read(file).expect("readable"), b"new");
    }

    #[test]
    fn the_first_address_that_answers_is_used() {
        let closed = TcpListener::bind("127.0.0.1:0")
            .expect("a port")
            .local_addr()
            .expect("bound");
        let open = TcpListener::bind("127.0.0.1:0").expect("a port");
        let address = open.local_addr().expect("bound");
        let peer = connect(&format!("nonsense, {closed},{address}")).expect("one is open");
        assert_eq!(peer.peer_addr().expect("connected"), address);
        assert!(connect(&closed.to_string()).is_none());
    }
}
