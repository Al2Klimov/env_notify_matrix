use crate::ffi;
use crate::http;
use crate::json::Json;
use std::ffi::c_void;
use std::thread::sleep;
use std::time::Duration;

const RATE_LIMIT_RETRIES: u32 = 7;
const DEFAULT_RETRY_AFTER_MS: i64 = 1000;
const ROOM_CREATE_ATTEMPTS: u32 = 7;
const ROOM_NAME_MAX_CHARS: usize = 100;
const ROOM_NAME_FALLBACK: &str = "N/A";

/// Maximum size of the JSON-encoded body part of one message,
/// well below the 64 KiB limit of a whole Matrix event.
const MAX_BODY_BYTES: usize = 60000;

pub struct Reply {
    pub status: u16,
    pub json: Option<Json>,
}

impl Reply {
    fn errcode(&self) -> Option<String> {
        self.json.as_ref().and_then(|j| j.get_str("errcode"))
    }

    fn describe(&self) -> String {
        match &self.json {
            Some(j) => format!(
                "HTTP {} {}: {}",
                self.status,
                j.get_str("errcode").unwrap_or_default(),
                j.get_str("error").unwrap_or_default()
            ),
            None => format!("HTTP {}", self.status),
        }
    }
}

pub struct Client {
    base: String,
    token: String,
}

fn percent_encode(s: &str) -> String {
    let mut out = String::new();

    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }

    out
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn sodium_init() {
    static INIT: std::sync::Once = std::sync::Once::new();
    INIT.call_once(|| {
        if unsafe { ffi::sodium_init() } < 0 {
            panic!("sodium_init failed");
        }
    });
}

/// Returns the room alias localpart for the given sender, recipient and service.
pub fn alias_localpart(sender: &str, recipient: &str, service: &str) -> String {
    sodium_init();

    let mut data = Vec::new();
    data.extend_from_slice(sender.as_bytes());
    data.push(0);
    data.extend_from_slice(recipient.as_bytes());
    data.push(0);
    data.extend_from_slice(service.as_bytes());

    let mut digest = [0u8; 32];
    unsafe { ffi::crypto_hash_sha256(digest.as_mut_ptr(), data.as_ptr(), data.len() as u64) };

    format!("envnotifymatrix_{}", hex(&digest))
}

/// Returns a random transaction ID prefix, unique per run.
pub fn random_txn_id() -> String {
    sodium_init();

    let mut buf = [0u8; 16];
    unsafe { ffi::randombytes_buf(buf.as_mut_ptr() as *mut c_void, buf.len()) };
    format!("envnotifymatrix{}", hex(&buf))
}

/// Splits a message so that every part fits into a Matrix event.
pub fn split_message(message: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut start = 0;
    let mut size = 0;

    for (i, c) in message.char_indices() {
        let encoded = match c {
            '"' | '\\' => 2,
            c if (c as u32) < 0x20 => 6,
            c => c.len_utf8(),
        };

        if size + encoded > MAX_BODY_BYTES {
            parts.push(&message[start..i]);
            start = i;
            size = 0;
        }

        size += encoded;
    }

    parts.push(&message[start..]);
    parts
}

impl Client {
    pub fn new(base: &str, token: &str) -> Client {
        Client {
            base: base.trim_end_matches('/').to_string(),
            token: token.to_string(),
        }
    }

    fn call(&self, method: &str, path: &str, body: Option<&Json>) -> Result<Reply, String> {
        let url = format!("{}/_matrix/client/v3{}", self.base, path);
        let body = body.map(|b| b.dump());

        for attempt in 0..=RATE_LIMIT_RETRIES {
            let resp = http::request(method, &url, &self.token, body.as_deref())?;
            let reply = Reply {
                status: resp.status,
                json: Json::parse(&resp.body),
            };

            if reply.status != 429 {
                return Ok(reply);
            }

            if attempt == RATE_LIMIT_RETRIES {
                break;
            }

            let ms = reply
                .json
                .as_ref()
                .and_then(|j| j.get_int("retry_after_ms"))
                .unwrap_or(DEFAULT_RETRY_AFTER_MS)
                .max(0) as u64;

            sleep(Duration::from_millis(ms));
        }

        Err(format!("rate limit exhausted for {method} {path}"))
    }

    fn whoami(&self) -> Result<String, String> {
        let reply = self.call("GET", "/account/whoami", None)?;

        match reply.json.as_ref().and_then(|j| j.get_str("user_id")) {
            Some(id) if reply.status == 200 => Ok(id),
            _ => Err(format!("whoami failed: {}", reply.describe())),
        }
    }

    fn find_or_create_room(
        &self,
        alias: &str,
        localpart: &str,
        service: &str,
    ) -> Result<String, String> {
        for _ in 0..ROOM_CREATE_ATTEMPTS {
            let reply = self.call(
                "GET",
                &format!("/directory/room/{}", percent_encode(alias)),
                None,
            )?;

            match reply.status {
                200 => {
                    return reply
                        .json
                        .as_ref()
                        .and_then(|j| j.get_str("room_id"))
                        .ok_or_else(|| "room directory returned no room_id".to_string());
                }
                404 if reply.errcode().as_deref() == Some("M_NOT_FOUND") => {}
                _ => return Err(format!("room lookup failed: {}", reply.describe())),
            }

            let name: String = service.chars().take(ROOM_NAME_MAX_CHARS).collect();
            let mut body = Json::object();
            body.set_str("room_alias_name", localpart);
            body.set_str("preset", "private_chat");
            body.set_bool("is_direct", true);
            body.set_str(
                "name",
                if name.is_empty() {
                    ROOM_NAME_FALLBACK
                } else {
                    &name
                },
            );

            let reply = self.call("POST", "/createRoom", Some(&body))?;

            match reply.status {
                200 => {
                    return reply
                        .json
                        .as_ref()
                        .and_then(|j| j.get_str("room_id"))
                        .ok_or_else(|| "room creation returned no room_id".to_string());
                }
                400 if reply.errcode().as_deref() == Some("M_ROOM_IN_USE") => {}
                _ => return Err(format!("room creation failed: {}", reply.describe())),
            }
        }

        Err("room creation kept racing with other runs".to_string())
    }

    fn membership(&self, room: &str, user: &str) -> Result<Option<String>, String> {
        let path = format!(
            "/rooms/{}/state/m.room.member/{}",
            percent_encode(room),
            percent_encode(user)
        );
        let reply = self.call("GET", &path, None)?;

        match reply.status {
            200 => Ok(reply.json.as_ref().and_then(|j| j.get_str("membership"))),
            403 | 404 => Ok(None),
            _ => Err(format!("membership lookup failed: {}", reply.describe())),
        }
    }

    pub fn notify(&self, recipient: &str, service: &str, message: &str) -> Result<(), String> {
        let sender = self.whoami()?;
        let server_name = sender
            .split_once(':')
            .map(|(_, s)| s)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| format!("invalid user ID from whoami: {sender}"))?;

        let localpart = alias_localpart(&sender, recipient, service);
        let alias = format!("#{localpart}:{server_name}");
        let room = self.find_or_create_room(&alias, &localpart, service)?;
        let room_path = percent_encode(&room);

        if self.membership(&room, &sender)?.as_deref() != Some("join") {
            let reply = self.call("POST", &format!("/join/{room_path}"), Some(&Json::object()))?;

            if reply.status != 200 {
                return Err(format!("joining room failed: {}", reply.describe()));
            }
        }

        let reply = self.call(
            "GET",
            &format!("/rooms/{room_path}/state/m.room.encryption"),
            None,
        )?;

        match reply.status {
            200 => return Err("room is encrypted, E2EE is not supported".to_string()),
            404 => {}
            _ => return Err(format!("encryption lookup failed: {}", reply.describe())),
        }

        if !matches!(
            self.membership(&room, recipient)?.as_deref(),
            Some("join" | "invite")
        ) {
            let mut body = Json::object();
            body.set_str("user_id", recipient);

            let reply = self.call("POST", &format!("/rooms/{room_path}/invite"), Some(&body))?;

            if reply.status != 200 {
                return Err(format!("inviting recipient failed: {}", reply.describe()));
            }
        }

        let txn = random_txn_id();

        for (i, part) in split_message(message).into_iter().enumerate() {
            let mut body = Json::object();
            body.set_str("msgtype", "m.text");
            body.set_str("body", part);

            let path = format!("/rooms/{room_path}/send/m.room.message/{txn}_{i}");
            let reply = self.call("PUT", &path, Some(&body))?;

            if reply.status != 200 {
                return Err(format!("sending message failed: {}", reply.describe()));
            }
        }

        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn alias_is_deterministic_and_fixed_length() {
        let a = alias_localpart("@a:s", "@b:s", "");
        assert_eq!(a, alias_localpart("@a:s", "@b:s", ""));
        assert_eq!(a.len(), "envnotifymatrix_".len() + 64);
        assert_eq!(
            alias_localpart("@a:s", "@b:s", &"x".repeat(9000)).len(),
            a.len()
        );
        assert_ne!(a, alias_localpart("@a:s", "@b:s", "x"));
        assert_ne!(a, alias_localpart("@a:s", "@c:s", ""));
        assert_ne!(a, alias_localpart("@c:s", "@b:s", ""));
    }

    #[test]
    fn alias_known_vector() {
        // sha256("a\0b\0c")
        assert_eq!(
            alias_localpart("a", "b", "c"),
            "envnotifymatrix_8badde10c760e9b702defb4b5e225de79c515b1d2a5cfb000e140f3c6fbb5629"
        );
    }

    #[test]
    fn encodes_path_segments() {
        assert_eq!(percent_encode("#a_b:s"), "%23a_b%3As");
        assert_eq!(percent_encode("!x/y@z"), "%21x%2Fy%40z");
    }

    #[test]
    fn splits_long_messages() {
        assert_eq!(split_message(""), vec![""]);
        assert_eq!(split_message("hi"), vec!["hi"]);

        let long = "\u{e4}".repeat(100000);
        let parts = split_message(&long);
        assert!(parts.len() > 1);
        assert!(parts.iter().all(|p| p.len() <= MAX_BODY_BYTES));
        assert_eq!(parts.concat(), long);

        let quotes = "\"".repeat(MAX_BODY_BYTES);
        assert!(
            split_message(&quotes)
                .iter()
                .all(|p| p.len() * 2 <= MAX_BODY_BYTES)
        );
    }
}
