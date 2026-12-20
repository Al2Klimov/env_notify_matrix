use crate::ffi;
use std::ffi::{CStr, CString, c_char, c_void};

unsafe extern "C" {
    fn free(ptr: *mut c_void);
}

/// Owned jansson value.
pub struct Json(*mut ffi::json_t);

impl Json {
    pub fn parse(data: &[u8]) -> Option<Json> {
        let mut err: ffi::json_error_t = unsafe { std::mem::zeroed() };
        let ptr =
            unsafe { ffi::json_loadb(data.as_ptr() as *const c_char, data.len(), 0, &mut err) };

        if ptr.is_null() { None } else { Some(Json(ptr)) }
    }

    pub fn object() -> Json {
        Json(unsafe { ffi::json_object() })
    }

    fn set(&mut self, key: &str, value: *mut ffi::json_t) {
        let key = CString::new(key).expect("JSON key with NUL");
        unsafe { ffi::json_object_set_new(self.0, key.as_ptr(), value) };
    }

    pub fn set_str(&mut self, key: &str, value: &str) {
        let value = unsafe { ffi::json_stringn(value.as_ptr() as *const c_char, value.len()) };
        self.set(key, value);
    }

    pub fn set_bool(&mut self, key: &str, value: bool) {
        let value = unsafe {
            if value {
                ffi::json_true()
            } else {
                ffi::json_false()
            }
        };
        self.set(key, value);
    }

    fn get(&self, key: &str) -> *const ffi::json_t {
        let Ok(key) = CString::new(key) else {
            return std::ptr::null();
        };

        if unsafe { (*self.0).type_ } != ffi::JSON_OBJECT {
            return std::ptr::null();
        }

        unsafe { ffi::json_object_get(self.0, key.as_ptr()) }
    }

    pub fn get_str(&self, key: &str) -> Option<String> {
        let value = self.get(key);

        if value.is_null() || unsafe { (*value).type_ } != ffi::JSON_STRING {
            return None;
        }

        let (ptr, len) = unsafe {
            (
                ffi::json_string_value(value),
                ffi::json_string_length(value),
            )
        };

        if ptr.is_null() {
            return None;
        }

        let bytes = unsafe { std::slice::from_raw_parts(ptr as *const u8, len) };
        Some(String::from_utf8_lossy(bytes).into_owned())
    }

    pub fn get_int(&self, key: &str) -> Option<i64> {
        let value = self.get(key);

        if value.is_null() || unsafe { (*value).type_ } != ffi::JSON_INTEGER {
            return None;
        }

        Some(unsafe { ffi::json_integer_value(value) } as i64)
    }

    pub fn dump(&self) -> String {
        let ptr = unsafe { ffi::json_dumps(self.0, ffi::JSON_COMPACT as usize) };
        assert!(!ptr.is_null(), "json_dumps failed");

        let out = unsafe { CStr::from_ptr(ptr) }
            .to_string_lossy()
            .into_owned();
        unsafe { free(ptr as *mut c_void) };
        out
    }
}

impl Drop for Json {
    fn drop(&mut self) {
        unsafe {
            if (*self.0).refcount != usize::MAX {
                (*self.0).refcount -= 1;

                if (*self.0).refcount == 0 {
                    ffi::json_delete(self.0);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip() {
        let mut obj = Json::object();
        obj.set_str("a", "b\"c\u{e4}\n");
        obj.set_bool("t", true);

        let parsed = Json::parse(obj.dump().as_bytes()).unwrap();
        assert_eq!(parsed.get_str("a").as_deref(), Some("b\"c\u{e4}\n"));
        assert_eq!(parsed.get_str("t"), None);
        assert_eq!(parsed.get_str("missing"), None);
    }

    #[test]
    fn ints_and_garbage() {
        let parsed = Json::parse(br#"{"n": 42, "s": "x"}"#).unwrap();
        assert_eq!(parsed.get_int("n"), Some(42));
        assert_eq!(parsed.get_int("s"), None);
        assert!(Json::parse(b"nope").is_none());
        assert_eq!(Json::parse(b"[1]").unwrap().get_str("a"), None);
    }
}
