use crate::error::UpdaterError;
#[cfg(target_os = "windows")]
use sha2::{Digest, Sha256};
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

/// Resolve an HTTP `Location` header against the URL that produced it.
///
/// `WinHTTP` returns the header verbatim, which may be absolute (GitHub's
/// convention), scheme-relative (`//host/path`), or path-relative
/// (`/path`, `../path`) when a mirror or proxy is involved.
#[cfg(target_os = "windows")]
fn resolve_redirect(base: &str, location: &str) -> Result<String, UpdaterError> {
    if location.starts_with("http://") || location.starts_with("https://") {
        return Ok(location.to_string());
    }

    let (scheme, rest) = if let Some(rest) = base.strip_prefix("https://") {
        ("https", rest)
    } else if let Some(rest) = base.strip_prefix("http://") {
        ("http", rest)
    } else {
        return Err(UpdaterError::Http(format!("Invalid base URL '{base}'")));
    };

    let (authority, path) = match rest.find('/') {
        Some(idx) => (&rest[..idx], &rest[idx..]),
        None => (rest, "/"),
    };

    if let Some(location) = location.strip_prefix("//") {
        return Ok(format!("{scheme}://{location}"));
    }

    let resolved_path = if location.starts_with('/') {
        location.to_string()
    } else {
        // Resolve against the base path's directory (including the slash).
        let dir = path.rfind('/').map_or("", |idx| &path[..=idx]);
        format!("{dir}{location}")
    };

    Ok(format!("{scheme}://{authority}{resolved_path}"))
}

#[cfg(target_os = "windows")]
fn to_wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

#[cfg(target_os = "windows")]
const MAX_REDIRECTS: usize = 5;
#[cfg(target_os = "windows")]
const MAX_RESPONSE_BYTES: u64 = 256 * 1024 * 1024;
#[cfg(target_os = "windows")]
const READ_BUF_SIZE: usize = 64 * 1024;

#[cfg(target_os = "windows")]
enum FetchResult {
    Success(Vec<u8>),
    Redirect(String),
}

#[cfg(target_os = "windows")]
enum DownloadResult {
    Done([u8; 32]),
    Redirect(String),
}

/// Fetch URL bytes via HTTP/HTTPS. Uses `WinHTTP` on Windows.
#[cfg(target_os = "windows")]
pub fn fetch_url(url: &str) -> Result<Vec<u8>, UpdaterError> {
    let mut current_url = url.to_string();
    let mut redirects = 0;

    loop {
        if redirects > MAX_REDIRECTS {
            return Err(UpdaterError::Http("Too many HTTP redirects".into()));
        }

        match fetch_url_single_request(&current_url)? {
            FetchResult::Success(data) => return Ok(data),
            FetchResult::Redirect(location) => {
                current_url = resolve_redirect(&current_url, &location)?;
                redirects += 1;
            }
        }
    }
}

/// Stream a URL body into `dest`, returning the SHA-256 digest of the body.
///
/// The response is written in fixed-size chunks so that large downloads
/// (release archives) never allocate the whole payload in RAM; the shared
/// `MAX_RESPONSE_BYTES` cap still applies.
#[cfg(target_os = "windows")]
pub fn download_to_file(url: &str, dest: &Path) -> Result<[u8; 32], UpdaterError> {
    let mut current_url = url.to_string();
    let mut redirects = 0;

    loop {
        if redirects > MAX_REDIRECTS {
            return Err(UpdaterError::Http("Too many HTTP redirects".into()));
        }

        match download_single_request(&current_url, dest)? {
            DownloadResult::Done(digest) => return Ok(digest),
            DownloadResult::Redirect(location) => {
                current_url = resolve_redirect(&current_url, &location)?;
                redirects += 1;
            }
        }
    }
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

#[cfg(target_os = "windows")]
fn read_response_chunks(
    request: *mut std::ffi::c_void,
    mut on_chunk: impl FnMut(&[u8]) -> Result<(), UpdaterError>,
) -> Result<(), UpdaterError> {
    use windows_sys::Win32::Networking::WinHttp::{WinHttpQueryDataAvailable, WinHttpReadData};

    let mut buf = vec![0u8; READ_BUF_SIZE];
    let mut total = 0u64;
    loop {
        let mut bytes_avail: u32 = 0;
        // SAFETY: `request` is a live WinHTTP request handle owned by the
        // caller's `WinHandles`; `bytes_avail` is a valid 4-byte buffer.
        if unsafe { WinHttpQueryDataAvailable(request, &raw mut bytes_avail) } == 0 {
            break;
        }
        if bytes_avail == 0 {
            break;
        }
        let mut bytes_read: u32 = 0;
        let to_read = (buf.len() as u32).min(bytes_avail);
        // SAFETY: `buf` is a valid 64 KiB writable buffer, `to_read` does not
        // exceed its length, and `bytes_read` is a valid 4-byte buffer.
        let read_res = unsafe {
            WinHttpReadData(
                request,
                buf.as_mut_ptr().cast(),
                to_read,
                &raw mut bytes_read,
            )
        };
        if read_res == 0 || bytes_read == 0 {
            break;
        }
        total += u64::from(bytes_read);
        if total > MAX_RESPONSE_BYTES {
            return Err(UpdaterError::Http(format!(
                "Response exceeds {MAX_RESPONSE_BYTES} byte limit"
            )));
        }
        on_chunk(&buf[..bytes_read as usize])?;
    }
    Ok(())
}

#[cfg(target_os = "windows")]
fn read_response_bytes(request: *mut std::ffi::c_void) -> Result<Vec<u8>, UpdaterError> {
    let mut response_data = Vec::new();
    read_response_chunks(request, |chunk| {
        response_data.extend_from_slice(chunk);
        Ok(())
    })?;
    Ok(response_data)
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
        WINHTTP_ACCESS_TYPE_DEFAULT_PROXY, WINHTTP_ADDREQ_FLAG_ADD, WINHTTP_ADDREQ_FLAG_REPLACE,
        WINHTTP_FLAG_SECURE, WinHttpAddRequestHeaders, WinHttpCloseHandle, WinHttpConnect,
        WinHttpOpen, WinHttpOpenRequest,
    };

    let (is_https, host, port, path) = parse_url(url)?;

    let session = unsafe {
        // SAFETY: `to_wide(..)` produces a temporary, NUL-terminated wide
        // buffer that outlives this WinHttpOpen call; all other arguments are
        // null or zero per the API contract for default proxy settings.
        WinHttpOpen(
            to_wide("Lumos-Updater/1.0").as_ptr(),
            WINHTTP_ACCESS_TYPE_DEFAULT_PROXY,
            std::ptr::null(),
            std::ptr::null(),
            0,
        )
    };
    if session.is_null() {
        return Err(UpdaterError::Http("WinHttpOpen failed".into()));
    }

    // SAFETY: `session` was just returned non-null by WinHttpOpen and the
    // NUL-terminated wide host buffer outlives this call.
    let connect = unsafe { WinHttpConnect(session, to_wide(&host).as_ptr(), port, 0) };
    if connect.is_null() {
        unsafe {
            WinHttpCloseHandle(session);
        }
        return Err(UpdaterError::Http(format!(
            "WinHttpConnect failed for '{host}'"
        )));
    }

    let flags = if is_https { WINHTTP_FLAG_SECURE } else { 0 };
    let request = unsafe {
        // SAFETY: `connect` is non-null and still open; the GET verb and path
        // are NUL-terminated wide buffers that outlive this call; remaining
        // arguments are null/zero for a default request.
        WinHttpOpenRequest(
            connect,
            to_wide("GET").as_ptr(),
            to_wide(&path).as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            std::ptr::null(),
            flags,
        )
    };
    if request.is_null() {
        unsafe {
            WinHttpCloseHandle(connect);
            WinHttpCloseHandle(session);
        }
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
            request,
            wide_headers.as_ptr(),
            u32::MAX,
            WINHTTP_ADDREQ_FLAG_ADD | WINHTTP_ADDREQ_FLAG_REPLACE,
        );
    }

    Ok(WinHandles {
        session,
        connect,
        request,
    })
}

#[cfg(target_os = "windows")]
enum RequestOutcome {
    /// Status 200, headers validated; the response body is ready to read.
    Ready(WinHandles),
    Redirect(String),
}

/// Send a GET and prepare the response for body reading.
///
/// Handles everything that must happen before the body is consumed: redirect
/// extraction, the 200 check, and the `Content-Length` cap. Shared by the
/// in-memory fetch and the streaming file download so both paths behave
/// identically.
#[cfg(target_os = "windows")]
fn send_request_and_parse_headers(url: &str) -> Result<RequestOutcome, UpdaterError> {
    use windows_sys::Win32::Networking::WinHttp::{
        WINHTTP_QUERY_LOCATION, WinHttpQueryHeaders, WinHttpReceiveResponse, WinHttpSendRequest,
    };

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

    if (301..=308).contains(&status_code) {
        let mut loc_buf = vec![0u16; 1024];
        let mut loc_size = (loc_buf.len() * 2) as u32;
        // SAFETY: `loc_buf` is a valid, writable 1024-element buffer for the
        // duration of the call and `loc_size` is set to its byte size before
        // the call, per WinHttpQueryHeaders' contract.
        let header_res = unsafe {
            WinHttpQueryHeaders(
                handles.request,
                WINHTTP_QUERY_LOCATION,
                std::ptr::null(),
                loc_buf.as_mut_ptr().cast(),
                &raw mut loc_size,
                std::ptr::null_mut(),
            )
        };
        if header_res != 0 {
            let location = String::from_utf16_lossy(&loc_buf[..(loc_size as usize / 2)]);
            let location = location.trim_matches('\0').trim().to_string();
            return Ok(RequestOutcome::Redirect(location));
        }
        return Err(UpdaterError::Http(format!(
            "HTTP {status_code} redirect missing Location header"
        )));
    }

    if status_code != 200 {
        return Err(UpdaterError::Http(format!(
            "HTTP status {status_code} for '{url}'"
        )));
    }

    if let Some(length) = query_content_length(handles.request)
        && length > MAX_RESPONSE_BYTES
    {
        return Err(UpdaterError::Http(format!(
            "Content-Length {length} exceeds {MAX_RESPONSE_BYTES} byte limit"
        )));
    }

    Ok(RequestOutcome::Ready(handles))
}

#[cfg(target_os = "windows")]
fn fetch_url_single_request(url: &str) -> Result<FetchResult, UpdaterError> {
    match send_request_and_parse_headers(url)? {
        RequestOutcome::Ready(handles) => {
            let response_data = read_response_bytes(handles.request)?;
            Ok(FetchResult::Success(response_data))
        }
        RequestOutcome::Redirect(location) => Ok(FetchResult::Redirect(location)),
    }
}

#[cfg(target_os = "windows")]
fn download_single_request(url: &str, dest: &Path) -> Result<DownloadResult, UpdaterError> {
    match send_request_and_parse_headers(url)? {
        RequestOutcome::Ready(handles) => {
            let mut file = fs::File::create(dest)?;
            let mut hasher = Sha256::new();
            read_response_chunks(handles.request, |chunk| {
                use std::io::Write;
                hasher.update(chunk);
                file.write_all(chunk)?;
                Ok(())
            })?;
            Ok(DownloadResult::Done(hasher.finalize().into()))
        }
        RequestOutcome::Redirect(location) => Ok(DownloadResult::Redirect(location)),
    }
}

#[cfg(not(target_os = "windows"))]
pub fn fetch_url(_url: &str) -> Result<Vec<u8>, UpdaterError> {
    Err(UpdaterError::System(
        "Auto-update HTTP client is currently only supported on Windows".into(),
    ))
}

#[cfg(not(target_os = "windows"))]
pub fn download_to_file(_url: &str, _dest: &Path) -> Result<[u8; 32], UpdaterError> {
    Err(UpdaterError::System(
        "Auto-update HTTP client is currently only supported on Windows".into(),
    ))
}

#[cfg(test)]
mod tests {
    #[cfg(target_os = "windows")]
    use super::*;

    #[cfg(target_os = "windows")]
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

    #[cfg(target_os = "windows")]
    #[test]
    fn test_resolve_redirect_absolute() {
        let resolved = resolve_redirect(
            "https://api.github.com/repos/owner/repo/releases/latest",
            "https://objects.githubusercontent.com/asset.zip",
        )
        .unwrap();
        assert_eq!(resolved, "https://objects.githubusercontent.com/asset.zip");
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn test_resolve_redirect_scheme_relative() {
        let resolved =
            resolve_redirect("https://api.github.com/releases", "//mirror.example/x.zip").unwrap();
        assert_eq!(resolved, "https://mirror.example/x.zip");
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn test_resolve_redirect_root_relative() {
        let resolved = resolve_redirect(
            "https://api.github.com/repos/owner/repo/releases/latest",
            "/repos/owner/repo/releases/download/v1.0/lumos.zip",
        )
        .unwrap();
        assert_eq!(
            resolved,
            "https://api.github.com/repos/owner/repo/releases/download/v1.0/lumos.zip"
        );
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn test_resolve_redirect_path_relative() {
        let resolved = resolve_redirect(
            "https://api.github.com/repos/owner/repo/releases/latest",
            "downloads/v1.0/lumos.zip",
        )
        .unwrap();
        assert_eq!(
            resolved,
            "https://api.github.com/repos/owner/repo/releases/downloads/v1.0/lumos.zip"
        );
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn test_resolve_redirect_no_path_segment() {
        let resolved = resolve_redirect("https://example.com", "https://other.example/").unwrap();
        assert_eq!(resolved, "https://other.example/");
    }
}
