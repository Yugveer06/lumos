//! Web requests of plugins.

use crate::permissions::{Permissions, missing};

#[cfg(windows)]
const MAX_REDIRECTS: usize = 5;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WebRequest {
    pub method: String,
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WebResponse {
    pub status: u32,
    pub body: Vec<u8>,
}

#[derive(Debug, PartialEq, Eq)]
struct Address<'a> {
    host: &'a str,
    port: u16,
    /// With the query.
    path: String,
}

impl WebRequest {
    /// Says what is wrong before anything is sent.
    pub fn check(&self, permissions: &Permissions) -> Result<(), String> {
        let address = Address::parse(&self.url)?;
        if !permissions.allows_host(address.host) {
            return Err(missing(&format!("network:{}", address.host)));
        }
        let has_break = |text: &str| text.contains(['\r', '\n', '\0']);
        if !self.method.chars().all(|c| c.is_ascii_uppercase()) || self.method.is_empty() {
            return Err(format!("{} is not a method", self.method));
        }
        let is_name = |c: char| c.is_ascii_alphanumeric() || matches!(c, '-' | '_');
        for (name, value) in &self.headers {
            if name.is_empty() || !name.chars().all(is_name) || has_break(value) {
                return Err("a header is not valid".to_string());
            }
            // Servers for many hosts would answer as the one named here.
            if name.eq_ignore_ascii_case("host") {
                return Err("the header Host cannot be set".to_string());
            }
        }
        Ok(())
    }

    #[cfg(not(windows))]
    pub fn send(self, permissions: &Permissions) -> Result<WebResponse, String> {
        self.check(permissions)?;
        let Address { host, port, path } = Address::parse(&self.url)?;
        Err(format!("connecting to {host}:{port}{path} needs Windows"))
    }

    /// Follows redirects as long as the user allowed where they lead.
    #[cfg(windows)]
    pub fn send(mut self, permissions: &Permissions) -> Result<WebResponse, String> {
        for _ in 0..=MAX_REDIRECTS {
            self.check(permissions)?;
            let address = Address::parse(&self.url)?;
            let host = address.host.to_string();
            match send_once(&self, &address)? {
                Answer::Final(response) => return Ok(response),
                Answer::Redirect { status, target } => {
                    let next = redirected(&address, &target);
                    if Address::parse(&next)?.host != host {
                        // Whatever proves who the user is was meant for the first host.
                        self.headers.retain(|(name, _)| {
                            !["authorization", "cookie"]
                                .contains(&name.to_ascii_lowercase().as_str())
                        });
                    }
                    if status == 303 || (status < 303 && self.method == "POST") {
                        self.method = "GET".to_string();
                        self.body.clear();
                    }
                    self.url = next;
                }
            }
        }
        Err("too many redirects".to_string())
    }
}

#[cfg(windows)]
enum Answer {
    Final(WebResponse),
    Redirect { status: u32, target: String },
}

impl<'a> Address<'a> {
    fn parse(url: &'a str) -> Result<Self, String> {
        let invalid = || format!("{url} is not a web address that starts with https://");
        let rest = url.strip_prefix("https://").ok_or_else(invalid)?;
        let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
        let (authority, path) = rest.split_at(end);
        let (host, port) = match authority.split_once(':') {
            Some((host, port)) => (host, port.parse().map_err(|_| invalid())?),
            None => (authority, 443),
        };
        // Anything else, such as `@`, may mean another host to someone else.
        let is_plain = host
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-'));
        if host.is_empty() || !is_plain || path.contains(char::is_whitespace) {
            return Err(invalid());
        }
        let path = path.split('#').next().unwrap_or_default();
        let path = if path.starts_with('/') {
            path.to_string()
        } else {
            format!("/{path}")
        };
        Ok(Self { host, port, path })
    }
}

#[cfg(windows)]
fn redirected(from: &Address, target: &str) -> String {
    let scheme = target.split_once("://").map(|(scheme, _)| scheme);
    if scheme.is_some_and(|scheme| scheme.chars().all(|c| c.is_ascii_alphanumeric())) {
        return target.to_string();
    }
    if let Some(rest) = target.strip_prefix("//") {
        return format!("https://{rest}");
    }
    let origin = format!("https://{}:{}", from.host, from.port);
    if target.starts_with('/') {
        return format!("{origin}{target}");
    }
    let path = from.path.split('?').next().unwrap_or_default();
    if target.starts_with('?') {
        return format!("{origin}{path}{target}");
    }
    let folder = path.rfind('/').map_or("/", |end| &path[..=end]);
    format!("{origin}{folder}{target}")
}

/// Percent-encodes everything that means something in an address.
#[must_use]
pub fn encoded(text: &str) -> String {
    use std::fmt::Write;
    let mut encoded = String::with_capacity(text.len());
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || b"-._~".contains(&byte) {
            encoded.push(char::from(byte));
        } else {
            let _ = write!(encoded, "%{byte:02X}");
        }
    }
    encoded
}

#[cfg(windows)]
use native::send_once;

#[cfg(windows)]
mod native {
    use super::{Address, Answer, WebRequest, WebResponse};
    use std::ffi::c_void;
    use std::ptr;
    use windows_sys::Win32::Foundation::GetLastError;
    use windows_sys::Win32::Networking::WinHttp::{
        WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, WINHTTP_DECOMPRESSION_FLAG_DEFLATE,
        WINHTTP_DECOMPRESSION_FLAG_GZIP, WINHTTP_FLAG_SECURE, WINHTTP_OPTION_DECOMPRESSION,
        WINHTTP_OPTION_REDIRECT_POLICY, WINHTTP_OPTION_REDIRECT_POLICY_NEVER,
        WINHTTP_QUERY_FLAG_NUMBER, WINHTTP_QUERY_LOCATION, WINHTTP_QUERY_STATUS_CODE,
        WinHttpCloseHandle, WinHttpConnect, WinHttpOpen, WinHttpOpenRequest, WinHttpQueryHeaders,
        WinHttpReadData, WinHttpReceiveResponse, WinHttpSendRequest, WinHttpSetOption,
        WinHttpSetTimeouts,
    };

    const TIMEOUT_MS: i32 = 10_000;
    const MAX_BYTES: usize = 8 * 1024 * 1024;

    struct Handle(*mut c_void);

    impl Handle {
        fn new(handle: *mut c_void) -> Result<Self, String> {
            if handle.is_null() {
                Err(failure())
            } else {
                Ok(Self(handle))
            }
        }
    }

    impl Drop for Handle {
        fn drop(&mut self) {
            // SAFETY: Never null, and closed only here.
            unsafe { WinHttpCloseHandle(self.0) };
        }
    }

    fn failure() -> String {
        // SAFETY: Only reads the calling thread's last error.
        match unsafe { GetLastError() } {
            12002 => "the website took too long to answer".to_string(),
            12007 => "the website was not found, or there is no internet".to_string(),
            12029 | 12030 => "the website could not be reached".to_string(),
            12175 => "the connection to the website is not safe".to_string(),
            code => format!("the request failed (error {code})"),
        }
    }

    fn check(succeeded: i32) -> Result<(), String> {
        if succeeded == 0 {
            Err(failure())
        } else {
            Ok(())
        }
    }

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain([0]).collect()
    }

    pub fn send_once(request: &WebRequest, address: &Address) -> Result<Answer, String> {
        let agent = wide("Lumos");
        // SAFETY: Every text ends in a null character and outlives its call, and
        // every handle stays open while those made from it are in use.
        unsafe {
            let session = Handle::new(WinHttpOpen(
                agent.as_ptr(),
                WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
                ptr::null(),
                ptr::null(),
                0,
            ))?;
            check(WinHttpSetTimeouts(
                session.0, TIMEOUT_MS, TIMEOUT_MS, TIMEOUT_MS, TIMEOUT_MS,
            ))?;
            let host = wide(address.host);
            let connection =
                Handle::new(WinHttpConnect(session.0, host.as_ptr(), address.port, 0))?;
            let (method, path) = (wide(&request.method), wide(&address.path));
            let sent = Handle::new(WinHttpOpenRequest(
                connection.0,
                method.as_ptr(),
                path.as_ptr(),
                ptr::null(),
                ptr::null(),
                ptr::null(),
                WINHTTP_FLAG_SECURE,
            ))?;
            set_option(
                &sent,
                WINHTTP_OPTION_REDIRECT_POLICY,
                WINHTTP_OPTION_REDIRECT_POLICY_NEVER,
            )?;
            // Older versions of Windows cannot, and then get plain answers.
            let _ = set_option(
                &sent,
                WINHTTP_OPTION_DECOMPRESSION,
                WINHTTP_DECOMPRESSION_FLAG_GZIP | WINHTTP_DECOMPRESSION_FLAG_DEFLATE,
            );
            let mut headers = String::new();
            for (name, value) in &request.headers {
                headers.extend([name, ": ", value, "\r\n"]);
            }
            let headers = wide(&headers);
            let length = u32::try_from(request.body.len()).map_err(|_| "the body is too long")?;
            check(WinHttpSendRequest(
                sent.0,
                if headers.len() > 1 {
                    headers.as_ptr()
                } else {
                    ptr::null()
                },
                if headers.len() > 1 { u32::MAX } else { 0 },
                request.body.as_ptr().cast(),
                length,
                length,
                0,
            ))?;
            check(WinHttpReceiveResponse(sent.0, ptr::null_mut()))?;
            let status = status(&sent)?;
            if matches!(status, 301 | 302 | 303 | 307 | 308)
                && let Some(target) = location(&sent)
            {
                return Ok(Answer::Redirect { status, target });
            }
            let body = body(&sent)?;
            Ok(Answer::Final(WebResponse { status, body }))
        }
    }

    unsafe fn set_option(request: &Handle, option: u32, value: u32) -> Result<(), String> {
        // SAFETY: Both options used here take a 32-bit number.
        check(unsafe { WinHttpSetOption(request.0, option, (&raw const value).cast(), 4) })
    }

    unsafe fn status(request: &Handle) -> Result<u32, String> {
        let (mut status, mut size) = (0u32, 4u32);
        // SAFETY: The size matches the number that is written.
        check(unsafe {
            WinHttpQueryHeaders(
                request.0,
                WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
                ptr::null(),
                (&raw mut status).cast(),
                &raw mut size,
                ptr::null_mut(),
            )
        })?;
        Ok(status)
    }

    unsafe fn location(request: &Handle) -> Option<String> {
        let mut text = vec![0u16; 4096];
        let mut size = (text.len() * 2) as u32;
        // SAFETY: The size is that of the buffer in bytes.
        let found = unsafe {
            WinHttpQueryHeaders(
                request.0,
                WINHTTP_QUERY_LOCATION,
                ptr::null(),
                text.as_mut_ptr().cast(),
                &raw mut size,
                ptr::null_mut(),
            )
        };
        (found != 0).then(|| String::from_utf16_lossy(&text[..size as usize / 2]))
    }

    unsafe fn body(request: &Handle) -> Result<Vec<u8>, String> {
        let mut body = Vec::new();
        let mut chunk = vec![0u8; 64 * 1024];
        loop {
            let mut read = 0;
            // SAFETY: Reads at most as much as fits.
            check(unsafe {
                WinHttpReadData(
                    request.0,
                    chunk.as_mut_ptr().cast(),
                    chunk.len() as u32,
                    &raw mut read,
                )
            })?;
            if read == 0 {
                return Ok(body);
            }
            body.extend_from_slice(&chunk[..read as usize]);
            if body.len() > MAX_BYTES {
                return Err("the answer is larger than 8 MB".to_string());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(url: &str) -> WebRequest {
        WebRequest {
            method: "GET".into(),
            url: url.into(),
            headers: Vec::new(),
            body: Vec::new(),
        }
    }

    #[test]
    fn only_plain_https_addresses_of_allowed_hosts() {
        let allowed = Permissions::parse(&["network:api.github.com".into()]).unwrap();
        for url in ["https://api.github.com", "https://API.github.com:443/a?b=c"] {
            assert_eq!(request(url).check(&allowed), Ok(()), "{url}");
        }
        for url in [
            "http://api.github.com/",
            "https://evil.net/",
            "https://api.github.com@evil.net/",
            "https://api.github.com\\@evil.net/",
            "https://evil.net/api.github.com",
            "https://api.github.com/a b",
            "https://",
            "file:///C:/x",
        ] {
            assert!(request(url).check(&allowed).is_err(), "{url}");
        }
        let mut sneaky = request("https://api.github.com/");
        sneaky.headers = vec![("A".into(), "b\r\nHost: evil.net".into())];
        assert!(sneaky.check(&allowed).is_err());
        for name in ["Host", "host", "Host ", "A: b", ""] {
            sneaky.headers = vec![(name.into(), "evil.net".into())];
            assert!(sneaky.check(&allowed).is_err(), "{name}");
        }
        sneaky.headers = vec![("X-Api_Key".into(), "a b".into())];
        assert_eq!(sneaky.check(&allowed), Ok(()));
    }

    #[cfg(windows)]
    #[test]
    fn redirects_are_resolved_against_the_page() {
        let from = Address::parse("https://a.org/x/y?q=1").unwrap();
        for (target, expected) in [
            ("https://b.org/z", "https://b.org/z"),
            ("//b.org/z", "https://b.org/z"),
            ("/z", "https://a.org:443/z"),
            ("z", "https://a.org:443/x/z"),
            ("?page=2", "https://a.org:443/x/y?page=2"),
            (
                "/login?next=https://b.org/",
                "https://a.org:443/login?next=https://b.org/",
            ),
        ] {
            assert_eq!(redirected(&from, target), expected);
        }
    }

    #[test]
    fn encodes_for_addresses() {
        assert_eq!(encoded("a b&c=\u{e4}"), "a%20b%26c%3D%C3%A4");
    }
}
