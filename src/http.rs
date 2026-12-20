use crate::ffi;
use std::ffi::{CStr, CString, c_char, c_long, c_void};
use std::sync::Once;

const MAX_RESPONSE: usize = 16 * 1024 * 1024;

pub struct Response {
    pub status: u16,
    pub body: Vec<u8>,
}

extern "C" fn write_cb(
    ptr: *mut c_char,
    size: usize,
    nmemb: usize,
    userdata: *mut c_void,
) -> usize {
    let total = size.saturating_mul(nmemb);
    let buf = unsafe { &mut *(userdata as *mut Vec<u8>) };

    if buf.len().saturating_add(total) > MAX_RESPONSE {
        return 0;
    }

    buf.extend_from_slice(unsafe { std::slice::from_raw_parts(ptr as *const u8, total) });
    total
}

fn init() {
    static INIT: Once = Once::new();
    INIT.call_once(|| unsafe {
        ffi::curl_global_init(ffi::CURL_GLOBAL_DEFAULT as c_long);
    });
}

/// Performs one HTTP request authenticated by an access token, with an optional JSON body.
pub fn request(
    method: &str,
    url: &str,
    token: &str,
    body: Option<&str>,
) -> Result<Response, String> {
    init();

    let url = CString::new(url).map_err(|_| "URL contains NUL".to_string())?;
    let method = CString::new(method).map_err(|_| "method contains NUL".to_string())?;
    let auth = CString::new(format!("Authorization: Bearer {token}"))
        .map_err(|_| "token contains NUL".to_string())?;
    let mut response = Vec::<u8>::new();

    unsafe {
        let easy = ffi::curl_easy_init();

        if easy.is_null() {
            return Err("curl_easy_init failed".into());
        }

        let mut headers: *mut ffi::curl_slist = std::ptr::null_mut();
        headers = ffi::curl_slist_append(headers, auth.as_ptr());
        headers = ffi::curl_slist_append(headers, c"Accept: application/json".as_ptr());

        if body.is_some() {
            headers = ffi::curl_slist_append(headers, c"Content-Type: application/json".as_ptr());
        }

        ffi::curl_easy_setopt(easy, ffi::CURLOPT_URL, url.as_ptr());
        ffi::curl_easy_setopt(easy, ffi::CURLOPT_CUSTOMREQUEST, method.as_ptr());
        ffi::curl_easy_setopt(easy, ffi::CURLOPT_HTTPHEADER, headers);
        ffi::curl_easy_setopt(easy, ffi::CURLOPT_CONNECTTIMEOUT, 30 as c_long);
        ffi::curl_easy_setopt(easy, ffi::CURLOPT_TIMEOUT, 120 as c_long);
        ffi::curl_easy_setopt(easy, ffi::CURLOPT_NOSIGNAL, 1 as c_long);
        ffi::curl_easy_setopt(
            easy,
            ffi::CURLOPT_WRITEFUNCTION,
            write_cb as extern "C" fn(*mut c_char, usize, usize, *mut c_void) -> usize,
        );
        ffi::curl_easy_setopt(
            easy,
            ffi::CURLOPT_WRITEDATA,
            &mut response as *mut Vec<u8> as *mut c_void,
        );

        if let Some(body) = body {
            ffi::curl_easy_setopt(
                easy,
                ffi::CURLOPT_POSTFIELDS,
                body.as_ptr() as *const c_char,
            );
            ffi::curl_easy_setopt(
                easy,
                ffi::CURLOPT_POSTFIELDSIZE_LARGE,
                body.len() as ffi::curl_off_t,
            );
        }

        let code = ffi::curl_easy_perform(easy);
        let mut status: c_long = 0;

        if code == ffi::CURLE_OK {
            ffi::curl_easy_getinfo(
                easy,
                ffi::CURLINFO_RESPONSE_CODE,
                &mut status as *mut c_long,
            );
        }

        ffi::curl_slist_free_all(headers);
        ffi::curl_easy_cleanup(easy);

        if code != ffi::CURLE_OK {
            let msg = CStr::from_ptr(ffi::curl_easy_strerror(code)).to_string_lossy();
            return Err(format!("HTTP request failed: {msg}"));
        }

        Ok(Response {
            status: status as u16,
            body: response,
        })
    }
}
