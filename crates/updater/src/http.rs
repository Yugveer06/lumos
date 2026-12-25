use crate::error::UpdaterError;
#[cfg(target_os = "windows")]
use sha2::Digest;
use sha2::Sha256;
use sha2::digest::Output;
#[cfg(target_os = "windows")]
use std::fs;
use std::path::Path;

#[cfg(target_os = "windows")]
fn parse_url(url: &str) -> Result<(bool, String, u16, String), UpdaterError> {
    let (is_https, rest) = if let Some(stripped) = url.strip_prefix("https://") {
        (true, stripped)
    } else if let Some(stripped) = url.strip_prefix("http://") {
        (false, stripped)
    } else {
        return Err(UpdaterError::Http(format!("Invalid URL scheme in '{url}'")));
    };

    let (host_port, path) = match rest.find('/') {
        Some(idx) => (&rest[..idx], &rest[idx..]),
        None => (rest, "/"),
    };

    let (host, port) = match host_port.find(':') {
        Some(idx) => {
            let port_str = &host_port[idx + 1..];
            let parsed_port = port_str
                .parse::<u16>()
                .map_err(|_| UpdaterError::Http(format!("Invalid port in '{url}'")))?;
            (host_port[..idx].to_string(), parsed_port)
        }
        None => (host_port.to_string(), if is_https { 443 } else { 80 }),
    };

    Ok((is_https, host, port, path.to_string()))
}

#[cfg(target_os = "windows")]
fn to_wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

#[cfg(target_os = "windows")]
const MAX_RESPONSE_BYTES: u64 = 256 * 1024 * 1024;
#[cfg(target_os = "windows")]
const READ_BUF_SIZE: usize = 64 * 1024;

/// Fetch URL bytes via HTTP/HTTPS. Uses `WinHTTP` on Windows.
#[cfg(target_os = "windows")]
pub fn fetch_url(url: &str) -> Result<Vec<u8>, UpdaterError> {
    let mut body = Vec::new();
    read_body(url, |chunk, _| {
        body.extend_from_slice(chunk);
        Ok(())
    })?;
    Ok(body)
}

/// Stream a URL body into `dest`, returning the SHA-256 digest of the body.
///
/// The response is written in fixed-size chunks so that large downloads
/// (release archives) never allocate the whole payload in RAM; the shared
/// `MAX_RESPONSE_BYTES` cap still applies. `on_progress` gets how
/// many percent have arrived.
#[cfg(target_os = "windows")]
pub fn download_to_file(
    url: &str,
    dest: &Path,
    on_progress: &mut dyn FnMut(u8),
) -> Result<Output<Sha256>, UpdaterError> {
    use std::io::Write;

    let mut file = fs::File::create(dest)?;
    let mut hasher = Sha256::new();
    read_body(url, |chunk, percent| {
        hasher.update(chunk);
        on_progress(percent);
        Ok(file.write_all(chunk)?)
    })?;
    Ok(hasher.finalize())
}

#[cfg(target_os = "windows")]
fn query_status_code(request: *mut std::ffi::c_void) -> Result<u32, UpdaterError> {
    use windows_sys::Win32::Networking::WinHttp::{
        WINHTTP_QUERY_FLAG_NUMBER, WINHTTP_QUERY_STATUS_CODE, WinHttpQueryHeaders,
    };

    let mut status_code: u32 = 0;
    let mut size = std::mem::size_of::<u32>() as u32;
    // SAFETY: `request` is a live WinHTTP request handle owned by the caller's
    // `WinHandles`, `status_code` is a valid 4-byte buffer for the duration of
    // the call, and `size` is set to the buffer size before the call.
    let status_res = unsafe {
        WinHttpQueryHeaders(
            request,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            std::ptr::null(),
            (&raw mut status_code).cast(),
            &raw mut size,
            std::ptr::null_mut(),
        )
    };

    if status_res == 0 {
        return Err(UpdaterError::Http(
            "Failed to query HTTP status code".into(),
        ));
    }
    Ok(status_code)
}

#[cfg(target_os = "windows")]
fn query_content_length(request: *mut std::ffi::c_void) -> Option<u64> {
    use windows_sys::Win32::Networking::WinHttp::{
        WINHTTP_QUERY_CONTENT_LENGTH, WINHTTP_QUERY_FLAG_NUMBER, WinHttpQueryHeaders,
    };

    let mut length: u64 = 0;
    let mut size = std::mem::size_of::<u64>() as u32;
    // SAFETY: `request` is a live WinHTTP request handle owned by the caller's
    // `WinHandles`, `length` is a valid 8-byte buffer for the duration of the
    // call, and `size` is set to the buffer size before the call.
    let result = unsafe {
        WinHttpQueryHeaders(
            request,
            WINHTTP_QUERY_CONTENT_LENGTH | WINHTTP_QUERY_FLAG_NUMBER,
            std::ptr::null(),
            (&raw mut length).cast(),
            &raw mut size,
            std::ptr::null_mut(),
        )
    };

    if result == 0 {
        // Missing Content-Length is not an error; the read loop enforces the cap.
        return None;
    }
    Some(length)
}

/// Sends a GET and passes on the body, which is an error if it is cut short,
/// together with how many percent have arrived, which stays 0 if the server
/// does not say how long it is.
///
/// `WinHTTP` follows redirects itself, but never from HTTPS to HTTP.
#[cfg(target_os = "windows")]
fn read_body(
    url: &str,
    mut on_chunk: impl FnMut(&[u8], u8) -> Result<(), UpdaterError>,
) -> Result<(), UpdaterError> {
    use windows_sys::Win32::Networking::WinHttp::WinHttpReadData;

    let handles = send_request(url)?;
    let length = query_content_length(handles.request);
    let too_long = || UpdaterError::Http(format!("Response exceeds {MAX_RESPONSE_BYTES} bytes"));
    if length.is_some_and(|length| length > MAX_RESPONSE_BYTES) {
        return Err(too_long());
    }

    let mut buf = vec![0u8; READ_BUF_SIZE];
    let mut total = 0u64;
    loop {
        let mut bytes_read: u32 = 0;
        // SAFETY: The request is live, and the buffer has the length passed.
        let read = unsafe {
            WinHttpReadData(
                handles.request,
                buf.as_mut_ptr().cast(),
                buf.len() as u32,
                &raw mut bytes_read,
            )
        };
        if read == 0 {
            return Err(UpdaterError::Http(format!("Connection lost to '{url}'")));
        }
        if bytes_read == 0 {
            break;
        }
        total += u64::from(bytes_read);
        if total > MAX_RESPONSE_BYTES {
            return Err(too_long());
        }
        let percent = length.map_or(0, |length| (total * 100 / length.max(1)).min(100) as u8);
        on_chunk(&buf[..bytes_read as usize], percent)?;
    }
    // A connection that closes early ends the body without any error.
    match length {
        Some(length) if total < length => Err(UpdaterError::Http(format!(
            "Only {total} of {length} bytes arrived from '{url}'"
        ))),
        _ => Ok(()),
    }
}

#[cfg(target_os = "windows")]
struct WinHandles {
    session: *mut std::ffi::c_void,
    connect: *mut std::ffi::c_void,
    request: *mut std::ffi::c_void,
}

#[cfg(target_os = "windows")]
impl Drop for WinHandles {
    fn drop(&mut self) {
        use windows_sys::Win32::Networking::WinHttp::WinHttpCloseHandle;
        unsafe {
            if !self.request.is_null() {
                WinHttpCloseHandle(self.request);
            }
            if !self.connect.is_null() {
                WinHttpCloseHandle(self.connect);
            }
            if !self.session.is_null() {
                WinHttpCloseHandle(self.session);
            }
        }
    }
}

#[cfg(target_os = "windows")]
fn open_http_request(url: &str) -> Result<WinHandles, UpdaterError> {
    use windows_sys::Win32::Networking::WinHttp::{
        WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, WINHTTP_ADDREQ_FLAG_ADD, WINHTTP_ADDREQ_FLAG_REPLACE,
        WINHTTP_FLAG_SECURE, WinHttpAddRequestHeaders, WinHttpConnect, WinHttpOpen,
        WinHttpOpenRequest,
    };

    let (is_https, host, port, path) = parse_url(url)?;

    let session = unsafe {
        // SAFETY: `to_wide(..)` produces a temporary, NUL-terminated wide
        // buffer that outlives this WinHttpOpen call; all other arguments are
        // null or zero per the API contract for automatic proxy settings.
        WinHttpOpen(
            to_wide("Lumos-Updater/1.0").as_ptr(),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            std::ptr::null(),
            std::ptr::null(),
            0,
        )
    };
    if session.is_null() {
        return Err(UpdaterError::Http("WinHttpOpen failed".into()));
    }
    let mut handles = WinHandles {
        session,
        connect: std::ptr::null_mut(),
        request: std::ptr::null_mut(),
    };

    // SAFETY: `session` was just returned non-null by WinHttpOpen and the
    // NUL-terminated wide host buffer outlives this call.
    handles.connect = unsafe { WinHttpConnect(session, to_wide(&host).as_ptr(), port, 0) };
    if handles.connect.is_null() {
        return Err(UpdaterError::Http(format!(
            "WinHttpConnect failed for '{host}'"
        )));
    }

    let flags = if is_https { WINHTTP_FLAG_SECURE } else { 0 };
    handles.request = unsafe {
        // SAFETY: `connect` is non-null and still open; the GET verb and path
        // are NUL-terminated wide buffers that outlive this call; remaining
        // arguments are null/zero for a default request.
        WinHttpOpenRequest(
            handles.connect,
            to_wide("GET").as_ptr(),
            to_wide(&path).as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            std::ptr::null(),
            flags,
        )
    };
    if handles.request.is_null() {
        return Err(UpdaterError::Http("WinHttpOpenRequest failed".into()));
    }

    let headers = "User-Agent: Lumos-Updater\r\nAccept: application/vnd.github.v3+json\r\n";
    let wide_headers = to_wide(headers);
    // SAFETY: `request` is a live WinHTTP request handle and `wide_headers` is
    // a NUL-terminated buffer that outlives the call. `u32::MAX` is the
    // documented length sentinel for null-terminated header strings; passing a
    // UTF-8 byte count instead would be wrong for any non-ASCII header.
    unsafe {
        WinHttpAddRequestHeaders(
            handles.request,
            wide_headers.as_ptr(),
            u32::MAX,
            WINHTTP_ADDREQ_FLAG_ADD | WINHTTP_ADDREQ_FLAG_REPLACE,
        );
    }

    Ok(handles)
}

/// Status 200 has arrived; the response body is ready to read.
#[cfg(target_os = "windows")]
fn send_request(url: &str) -> Result<WinHandles, UpdaterError> {
    use windows_sys::Win32::Networking::WinHttp::{WinHttpReceiveResponse, WinHttpSendRequest};

    let handles = open_http_request(url)?;

    // SAFETY: `handles.request` is a live WinHTTP request handle; all pointer
    // arguments are null or a valid empty buffer per WinHttpSendRequest's
    // contract for a bodyless GET request.
    let sent = unsafe {
        WinHttpSendRequest(
            handles.request,
            std::ptr::null(),
            0,
            std::ptr::null_mut(),
            0,
            0,
            0,
        )
    };
    if sent == 0 {
        return Err(UpdaterError::Http(format!(
            "WinHttpSendRequest failed for '{url}'"
        )));
    }

    // SAFETY: `handles.request` is a live WinHTTP request handle valid for
    // this call and the pointer argument is null, as required when no extra
    // headers need to be received.
    let recvd = unsafe { WinHttpReceiveResponse(handles.request, std::ptr::null_mut()) };
    if recvd == 0 {
        return Err(UpdaterError::Http("WinHttpReceiveResponse failed".into()));
    }

    let status_code = query_status_code(handles.request)?;

    if status_code != 200 {
        return Err(UpdaterError::Http(format!(
            "HTTP status {status_code} for '{url}'"
        )));
    }

    Ok(handles)
}

#[cfg(not(target_os = "windows"))]
pub fn fetch_url(_url: &str) -> Result<Vec<u8>, UpdaterError> {
    Err(UpdaterError::System(
        "Auto-update HTTP client is currently only supported on Windows".into(),
    ))
}

#[cfg(not(target_os = "windows"))]
pub fn download_to_file(
    _url: &str,
    _dest: &Path,
    _on_progress: &mut dyn FnMut(u8),
) -> Result<Output<Sha256>, UpdaterError> {
    Err(UpdaterError::System(
        "Auto-update HTTP client is currently only supported on Windows".into(),
    ))
}

#[cfg(all(test, target_os = "windows"))]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpListener;

    /// Answers one request after the other, each on a connection of its own.
    fn serve(answers: Vec<String>) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        std::thread::spawn(move || {
            for answer in answers {
                let (mut stream, _) = listener.accept().unwrap();
                let _ = stream.read(&mut [0; 4096]);
                let _ = stream.write_all(answer.as_bytes());
            }
        });
        format!("http://{address}/start")
    }

    fn answer(status: &str, length: usize, body: &str) -> String {
        format!("HTTP/1.1 {status}\r\nContent-Length: {length}\r\nConnection: close\r\n\r\n{body}")
    }

    #[test]
    fn test_parse_url() {
        let (is_https, host, port, path) =
            parse_url("https://api.github.com/repos/owner/repo/releases").unwrap();
        assert!(is_https);
        assert_eq!(host, "api.github.com");
        assert_eq!(port, 443);
        assert_eq!(path, "/repos/owner/repo/releases");

        let (is_https, host, port, path) = parse_url("http://example.com:8080/test").unwrap();
        assert!(!is_https);
        assert_eq!(host, "example.com");
        assert_eq!(port, 8080);
        assert_eq!(path, "/test");
    }

    #[test]
    fn follows_redirects_and_reads_the_whole_body() {
        let redirect = answer("302 Found\r\nLocation: /elsewhere", 0, "");
        let url = serve(vec![redirect, answer("200 OK", 5, "hello")]);
        assert_eq!(fetch_url(&url).unwrap(), b"hello");
    }

    #[test]
    fn a_download_says_how_far_it_is() {
        let file = std::env::temp_dir().join(format!("lumos-download-{}", std::process::id()));
        let url = serve(vec![answer("200 OK", 5, "hello")]);
        let mut percents = Vec::new();
        download_to_file(&url, &file, &mut |percent| percents.push(percent)).unwrap();
        assert_eq!(fs::read(&file).unwrap(), b"hello");
        fs::remove_file(&file).unwrap();
        assert_eq!(percents.last(), Some(&100));
    }

    #[test]
    fn a_body_that_is_cut_short_is_an_error() {
        let url = serve(vec![answer("200 OK", 1000, "only this")]);
        assert!(fetch_url(&url).is_err());
        let url = serve(vec![answer("404 Not Found", 4, "gone")]);
        assert!(fetch_url(&url).is_err());
    }
}
