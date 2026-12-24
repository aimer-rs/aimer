//! Turning a link the platform hands the app into a path a [`Route`] can parse.
//!
//! This reads only what a route needs out of a URL, the path and the query, and
//! follows the WHATWG URL standard for those two so that a link keeps meaning
//! what it means in a browser. Hosts are not resolved: a web link's host is
//! discarded, so it is checked for forbidden characters but not as a domain name
//! or an IPv4 address.
//!
//! [`Route`]: crate::Route

use std::net::Ipv6Addr;

/// The route path a link addresses: the part of the URL a route's
/// [`parse`](crate::Route::parse) is written against, including its query.
///
/// For a web link (`https://example.com/topic/42?ref=a`) that is the URL's path
/// and query. A custom-scheme link has no site to name, so its host is the first
/// segment of the path: `myapp://topic/42` addresses `/topic/42`, exactly as
/// `myapp:///topic/42` does. A fragment is dropped, and a bare path
/// (`/topic/42`) is taken as it is. Anything else, including an empty string or
/// a relative path with no scheme, addresses nothing.
pub(crate) fn route_path(url: &str) -> Option<String> {
    if url.starts_with('/') && !url.starts_with("//") {
        return Some(url.split('#').next().unwrap_or(url).to_owned());
    }
    let url = url.trim_matches(|c: char| c <= ' ');
    let cleaned;
    let url = if url.contains(['\t', '\n', '\r']) {
        cleaned = url.replace(['\t', '\n', '\r'], "");
        &cleaned
    } else {
        url
    };

    let (scheme, rest) = url.split_once(':')?;
    if !is_scheme(scheme) {
        return None;
    }
    let is_web = scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https");
    let rest = rest.split_once('#').map_or(rest, |(before, _)| before);
    let (rest, query) = match rest.split_once('?') {
        Some((rest, query)) => (rest, Some(query)),
        None => (rest, None),
    };

    let mut path = String::with_capacity(url.len());
    // A backslash separates the parts of a web link, and is data in any other.
    let separator = move |c: char| c == '/' || (is_web && c == '\\');
    if is_web {
        // Any number of slashes leads to the host, which is not part of a route.
        let rest = rest.trim_start_matches(separator);
        let end = rest.find(separator).unwrap_or(rest.len());
        let (authority, rest) = rest.split_at(end);
        if !is_web_host(host(authority)?) {
            return None;
        }
        push_segments(&mut path, rest.strip_prefix(separator).unwrap_or(rest), separator);
    } else if let Some(rest) = rest.strip_prefix("//") {
        let end = rest.find('/').unwrap_or(rest.len());
        let (authority, rest) = rest.split_at(end);
        // A custom scheme's host is where its path begins.
        let host = host(authority)?;
        if !host.is_empty() {
            path.push('/');
            match host.strip_prefix('[').and_then(|host| host.strip_suffix(']')) {
                Some(address) => {
                    let address: Ipv6Addr = address.parse().ok()?;
                    path.push_str(&format!("[{address}]"));
                }
                None => encode(&mut path, host, |byte| !is_control(byte)),
            }
        }
        if let Some(rest) = rest.strip_prefix('/') {
            push_segments(&mut path, rest, separator);
        }
    } else if let Some(rest) = rest.strip_prefix('/') {
        push_segments(&mut path, rest, separator);
    } else {
        // `myapp:topic/42` is opaque: its path has no leading slash and no
        // segments to resolve.
        path.push('/');
        encode(&mut path, rest, |byte| !is_control(byte));
    }
    if path.is_empty() {
        path.push('/');
    }
    if let Some(query) = query {
        path.push('?');
        encode(&mut path, query, |byte| {
            !is_control(byte) && !matches!(byte, b' ' | b'"' | b'#' | b'<' | b'>') && !(is_web && byte == b'\'')
        });
    }
    Some(path)
}

fn is_scheme(scheme: &str) -> bool {
    scheme.starts_with(|c: char| c.is_ascii_alphabetic())
        && scheme
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'+' | b'-' | b'.'))
}

/// The host of `[user[:password]@]host[:port]`, or `None` when the authority is
/// not one. An IPv6 address keeps its brackets.
fn host(authority: &str) -> Option<&str> {
    let (has_user, authority) = match authority.rsplit_once('@') {
        Some((_, authority)) => (true, authority),
        None => (false, authority),
    };
    // The colons inside an IPv6 address do not start a port.
    let end = if authority.starts_with('[') {
        authority.find(']')? + 1
    } else {
        authority.find(':').unwrap_or(authority.len())
    };
    let (host, port) = authority.split_at(end);
    let has_port = !port.is_empty();
    if let Some(port) = port.strip_prefix(':') {
        if !port.is_empty() && (!port.bytes().all(|byte| byte.is_ascii_digit()) || port.parse::<u16>().is_err()) {
            return None;
        }
    } else if has_port {
        return None;
    }
    // A user or a port belongs to a host.
    if host.is_empty() && (has_user || has_port) {
        return None;
    }
    if !host.starts_with('[') && host.contains(['\0', ' ', '<', '>', '[', '\\', ']', '^', '|']) {
        return None;
    }
    Some(host)
}

/// Whether a web link can name `host`, once its percent-encoding is undone. The
/// host is then dropped, so it is only checked for what no domain may contain.
fn is_web_host(host: &str) -> bool {
    if let Some(address) = host.strip_prefix('[').and_then(|host| host.strip_suffix(']')) {
        return address.parse::<Ipv6Addr>().is_ok();
    }
    let hex = |byte: u8| char::from(byte).to_digit(16);
    let mut rest = host.as_bytes();
    while let Some((&first, tail)) = rest.split_first() {
        let decoded = match (first, tail) {
            (b'%', [high, low, tail @ ..]) if hex(*high).is_some() && hex(*low).is_some() => {
                rest = tail;
                (hex(*high).unwrap_or(0) * 16 + hex(*low).unwrap_or(0)) as u8
            }
            _ => {
                rest = tail;
                first
            }
        };
        if decoded <= b' '
            || matches!(
                decoded,
                0x7F | b'#' | b'%' | b'/' | b':' | b'<' | b'>' | b'?' | b'@' | b'[' | b'\\' | b']' | b'^' | b'|'
            )
        {
            return false;
        }
    }
    !host.is_empty()
}

/// Appends the segments of a hierarchical path, resolving `.` and `..`.
fn push_segments(path: &mut String, rest: &str, separator: impl Fn(char) -> bool + Copy) {
    let start = path.len();
    let mut segments = rest.split(separator).peekable();
    // No segments at all is different from one empty segment: `myapp:/` has the
    // latter, and the caller only asks when there was a slash.
    while let Some(segment) = segments.next() {
        let is_last = segments.peek().is_none();
        match dots(segment) {
            Some(2) => {
                if let Some(parent) = path[start..].rfind('/') {
                    path.truncate(start + parent);
                }
                if is_last {
                    path.push('/');
                }
            }
            Some(_) => {
                if is_last {
                    path.push('/');
                }
            }
            None => {
                path.push('/');
                encode(path, segment, |byte| {
                    !is_control(byte)
                        && !matches!(
                            byte,
                            b' ' | b'"' | b'#' | b'<' | b'>' | b'?' | b'`' | b'{' | b'}' | b'^'
                        )
                });
            }
        }
    }
}

/// How many dots `segment` stands for when it is `.` or `..`, either of which may
/// be written as `%2e`.
fn dots(segment: &str) -> Option<u8> {
    let mut rest = segment.as_bytes();
    let mut count = 0;
    while !rest.is_empty() {
        rest = match rest {
            [b'.', rest @ ..] => rest,
            [b'%', b'2', b'e' | b'E', rest @ ..] => rest,
            _ => return None,
        };
        count += 1;
        if count > 2 {
            return None;
        }
    }
    (count > 0).then_some(count)
}

fn is_control(byte: u8) -> bool {
    !(0x20..0x7F).contains(&byte)
}

/// Appends `part`, percent-encoding every byte `keep` rejects. An existing `%` is
/// left alone, so what is already encoded stays as it was written.
fn encode(path: &mut String, part: &str, keep: impl Fn(u8) -> bool) {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    for &byte in part.as_bytes() {
        if keep(byte) {
            path.push(byte as char);
        } else {
            path.push('%');
            path.push(HEX[usize::from(byte >> 4)] as char);
            path.push(HEX[usize::from(byte & 0xF)] as char);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_custom_scheme_makes_its_host_the_first_segment() {
        assert_eq!(route_path("myapp://topic/42").as_deref(), Some("/topic/42"));
        assert_eq!(route_path("myapp://topic").as_deref(), Some("/topic"));
        assert_eq!(
            route_path("myapp:///topic/42").as_deref(),
            Some("/topic/42"),
            "an empty host is the same address"
        );
    }

    #[test]
    fn a_web_link_is_its_path_and_the_host_names_the_site_not_a_segment() {
        assert_eq!(route_path("https://example.com/topic/42").as_deref(), Some("/topic/42"));
        assert_eq!(route_path("http://example.com").as_deref(), Some("/"));
        assert_eq!(route_path("https://example.com/").as_deref(), Some("/"));
    }

    #[test]
    fn the_query_is_kept_and_the_fragment_is_dropped() {
        assert_eq!(
            route_path("myapp://topic/42?ref=a&b=c#top").as_deref(),
            Some("/topic/42?ref=a&b=c")
        );
        assert_eq!(
            route_path("https://example.com/search?q=x#r").as_deref(),
            Some("/search?q=x")
        );
        assert_eq!(route_path("/topic/42?x=1#frag").as_deref(), Some("/topic/42?x=1"));
    }

    #[test]
    fn a_scheme_with_no_slashes_is_still_a_path() {
        assert_eq!(route_path("myapp:topic/42").as_deref(), Some("/topic/42"));
    }

    #[test]
    fn a_bare_absolute_path_is_taken_as_it_is() {
        assert_eq!(route_path("/topic/42").as_deref(), Some("/topic/42"));
        assert_eq!(route_path("/").as_deref(), Some("/"));
    }

    #[test]
    fn percent_encoding_is_left_for_the_route_to_decode() {
        assert_eq!(
            route_path("myapp://tag/rust%20lang").as_deref(),
            Some("/tag/rust%20lang")
        );
    }

    #[test]
    fn what_is_not_a_link_addresses_nothing() {
        for url in ["", "   ", "topic/42", "//host/path", "not a url", "://nope"] {
            assert_eq!(route_path(url), None, "{url:?}");
        }
    }

    /// Recorded from the WHATWG parser of the `url` crate, which this parser
    /// replaced; a link must keep addressing the same route. The one knowing
    /// difference is that `myapp://@`, a user with no host, is not a link.
    #[test]
    fn links_address_what_a_whatwg_parser_says_they_do() {
        for (url, expected) in [
            ("MYAPP://Topic/42", Some("/Topic/42")),
            ("HTTPS://Example.com/A/b", Some("/A/b")),
            // user, password and port are not part of the address
            ("myapp://me@topic/42", Some("/topic/42")),
            ("myapp://me:pw@topic:80/42", Some("/topic/42")),
            ("myapp://a@b@topic/42", Some("/topic/42")),
            ("myapp://topic:99999/x", None),
            ("myapp://topic:abc/x", None),
            ("myapp://topic:/x", Some("/topic/x")),
            ("https://user@example.com:8080/p?q#f", Some("/p?q")),
            ("https://example.com:443/x", Some("/x")),
            // a web link needs a host, however many slashes it wrote
            ("https://", None),
            ("http://", None),
            ("https://?q", None),
            ("https://@/x", None),
            ("myapp://@/x", None),
            ("myapp://@", None),
            ("https:///a/b", Some("/b")),
            ("https:example.com/a", Some("/a")),
            ("https:/example.com/a", Some("/a")),
            // a backslash is a slash in a web path, and nowhere else
            ("https:\\\\example.com\\a\\b?x=\\y", Some("/a/b?x=\\y")),
            ("myapp://a\\b/c", None),
            // schemes
            ("1app://x", None),
            ("my_app://x", None),
            ("my-app+x.y://h/p", Some("/h/p")),
            // surrounding blanks and embedded tabs or newlines are not part of a link
            ("  myapp://topic/42 \n", Some("/topic/42")),
            ("my\tapp://to\npic/4\r2", Some("/topic/42")),
            ("\u{1f} myapp://x \0", Some("/x")),
            // percent encoding
            ("myapp://tag/rust lang", Some("/tag/rust%20lang")),
            ("myapp://tag/é?q=é x#é", Some("/tag/%C3%A9?q=%C3%A9%20x")),
            ("myapp://a/\"<>`{}|^", Some("/a/%22%3C%3E%60%7B%7D|%5E")),
            ("myapp://a/x?\"<>`{}|^'", Some("/a/x?%22%3C%3E`{}|^'")),
            ("https://e.com/x?a='b'", Some("/x?a=%27b%27")),
            ("myapp://a/\u{1}b\u{7f}", Some("/a/%01b%7F")),
            ("myapp://topic/%zz%", Some("/topic/%zz%")),
            (
                "com.example.app://callback?code=a%2Fb&s=1+2",
                Some("/callback?code=a%2Fb&s=1+2"),
            ),
            // dot segments
            ("myapp://a/b/../c", Some("/a/c")),
            ("https://e.com/a/./b/..", Some("/a/")),
            ("https://e.com/../x", Some("/x")),
            ("myapp://a/b/%2e%2E/x", Some("/a/x")),
            ("myapp://a/b/.", Some("/a/b/")),
            ("myapp://a//b", Some("/a//b")),
            ("myapp://..", Some("/..")),
            ("myapp:/a/../b", Some("/b")),
            ("myapp:a/../b", Some("/a/../b")),
            ("myapp:/topic", Some("/topic")),
            // hosts
            ("myapp://[::1]:8/p", Some("/[::1]/p")),
            ("myapp://[bad/p", None),
            ("myapp://ho st/p", None),
            ("myapp://é/x", Some("/%C3%A9/x")),
            ("https://é.com/x", Some("/x")),
            ("https://exa mple.com/x", None),
            ("https://ex<a>/x", None),
            // a web host is checked, though it is then dropped
            ("https:%", None),
            ("https:[]", None),
            ("https:\u{1}2", None),
            ("https://ex%41mple.com/x", Some("/x")),
            ("https://ex%2Fmple.com/x", None),
            ("https://[::1]:80/x", Some("/x")),
            // empty parts
            ("myapp://topic?x", Some("/topic?x")),
            ("myapp://topic#f", Some("/topic")),
            ("myapp://topic/42?", Some("/topic/42?")),
            ("myapp://?x", Some("/?x")),
            ("myapp://", Some("/")),
            ("myapp:", Some("/")),
            ("myapp:?q", Some("/?q")),
            ("myapp:#f", Some("/")),
            ("myapp:a b c", Some("/a b c")),
            ("myapp:é?é", Some("/%C3%A9?%C3%A9")),
        ] {
            assert_eq!(route_path(url).as_deref(), expected, "{url:?}");
        }
    }
}
