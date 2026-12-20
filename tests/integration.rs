use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::process::{Command, Output};
use std::sync::{Arc, Mutex};

type Handler = dyn FnMut(&str, &str, &str) -> (u16, String) + Send;

struct Mock {
    url: String,
    log: Arc<Mutex<Vec<(String, String, String)>>>,
}

impl Mock {
    fn start(mut handler: Box<Handler>) -> Mock {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let log = Arc::new(Mutex::new(Vec::new()));
        let log2 = log.clone();

        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { break };
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut line = String::new();

                if reader.read_line(&mut line).unwrap_or(0) == 0 {
                    continue;
                }

                let mut parts = line.split_whitespace();
                let method = parts.next().unwrap().to_string();
                let path = parts.next().unwrap().to_string();
                let mut len = 0usize;

                loop {
                    let mut h = String::new();
                    reader.read_line(&mut h).unwrap();

                    if h.trim().is_empty() {
                        break;
                    }

                    if let Some((k, v)) = h.split_once(':') {
                        if k.eq_ignore_ascii_case("content-length") {
                            len = v.trim().parse().unwrap();
                        }
                    }
                }

                let mut body = vec![0u8; len];
                reader.read_exact(&mut body).unwrap();
                let body = String::from_utf8(body).unwrap();

                log2.lock()
                    .unwrap()
                    .push((method.clone(), path.clone(), body.clone()));
                let (status, resp) = handler(&method, &path, &body);

                write!(
                    stream,
                    "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{resp}",
                    resp.len()
                )
                .unwrap();
            }
        });

        Mock { url, log }
    }

    fn calls(&self) -> Vec<String> {
        self.log
            .lock()
            .unwrap()
            .iter()
            .map(|(m, p, _)| format!("{m} {p}"))
            .collect()
    }
}

fn run(url: &str, extra: &[(&str, &str)]) -> Output {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_env_notify_matrix"));
    cmd.env_clear()
        .env("ENVNOTIFYMATRIX_SERVER", url)
        .env("ENVNOTIFYMATRIX_TOKEN", "tok")
        .env("ENVNOTIFYMATRIX_RECIPIENT", "@bob:example.org")
        .env("ENVNOTIFYMATRIX_MESSAGE", "hello");

    for (k, v) in extra {
        cmd.env(k, v);
    }

    cmd.output().unwrap()
}

fn err(code: &str, msg: &str) -> String {
    format!(r#"{{"errcode":"{code}","error":"{msg}"}}"#)
}

struct State {
    room_exists: bool,
    encrypted: bool,
    bob: Option<&'static str>,
    bot_joined: bool,
    limit_first_send: bool,
    in_use_once: bool,
}

fn homeserver(mut st: State) -> Box<Handler> {
    Box::new(move |method, path, _body| {
        let path = path.strip_prefix("/_matrix/client/v3").unwrap_or(path);

        match (method, path) {
            ("GET", "/account/whoami") => (200, r#"{"user_id":"@bot:example.org"}"#.into()),
            ("GET", p)
                if p.starts_with("/directory/room/%23envnotifymatrix_")
                    && p.ends_with("%3Aexample.org") =>
            {
                if st.room_exists {
                    (200, r#"{"room_id":"!r:example.org"}"#.into())
                } else {
                    (404, err("M_NOT_FOUND", "no"))
                }
            }
            ("POST", "/createRoom") => {
                if st.in_use_once {
                    st.in_use_once = false;
                    st.room_exists = true;
                    st.bot_joined = false;
                    (400, err("M_ROOM_IN_USE", "taken"))
                } else {
                    st.room_exists = true;
                    st.bot_joined = true;
                    (200, r#"{"room_id":"!r:example.org"}"#.into())
                }
            }
            ("GET", "/rooms/%21r%3Aexample.org/state/m.room.member/%40bot%3Aexample.org") => {
                if st.bot_joined {
                    (200, r#"{"membership":"join"}"#.into())
                } else {
                    (404, err("M_NOT_FOUND", "no"))
                }
            }
            ("POST", "/join/%21r%3Aexample.org") => {
                st.bot_joined = true;
                (200, r#"{"room_id":"!r:example.org"}"#.into())
            }
            ("GET", "/rooms/%21r%3Aexample.org/state/m.room.encryption") => {
                if st.encrypted {
                    (200, r#"{"algorithm":"m.megolm.v1.aes-sha2"}"#.into())
                } else {
                    (404, err("M_NOT_FOUND", "no"))
                }
            }
            ("GET", "/rooms/%21r%3Aexample.org/state/m.room.member/%40bob%3Aexample.org") => {
                match st.bob {
                    Some(m) => (200, format!(r#"{{"membership":"{m}"}}"#)),
                    None => (404, err("M_NOT_FOUND", "no")),
                }
            }
            ("POST", "/rooms/%21r%3Aexample.org/invite") => {
                st.bob = Some("invite");
                (200, "{}".into())
            }
            ("PUT", p) if p.starts_with("/rooms/%21r%3Aexample.org/send/m.room.message/") => {
                if st.limit_first_send {
                    st.limit_first_send = false;
                    (
                        429,
                        r#"{"errcode":"M_LIMIT_EXCEEDED","retry_after_ms":10}"#.into(),
                    )
                } else {
                    (200, r#"{"event_id":"$e"}"#.into())
                }
            }
            _ => (500, err("M_UNKNOWN", "unexpected")),
        }
    })
}

fn state() -> State {
    State {
        room_exists: false,
        encrypted: false,
        bob: None,
        bot_joined: false,
        limit_first_send: false,
        in_use_once: false,
    }
}

#[test]
fn creates_room_invites_and_sends() {
    let mock = Mock::start(homeserver(state()));
    let out = run(&mock.url, &[("ENVNOTIFYMATRIX_SERVICE", "svc")]);
    assert_eq!(
        out.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );

    let calls = mock.calls();
    assert!(calls[0].ends_with("/account/whoami"));
    assert!(
        calls
            .iter()
            .any(|c| c.contains("POST") && c.ends_with("/createRoom"))
    );
    assert!(calls.iter().any(|c| c.ends_with("/invite")));
    assert!(calls.last().unwrap().starts_with("PUT "));

    let log = mock.log.lock().unwrap();
    let create = log
        .iter()
        .find(|(_, p, _)| p.ends_with("/createRoom"))
        .unwrap();
    assert!(create.2.contains(r#""preset":"private_chat""#));
    assert!(create.2.contains(r#""is_direct":true"#));
    assert!(create.2.contains(r#""name":"svc""#));
    assert!(!create.2.contains("invite"));
    let send = log.last().unwrap();
    assert!(send.2.contains(r#""msgtype":"m.text""#) && send.2.contains(r#""body":"hello""#));
}

#[test]
fn existing_room_and_member_needs_no_create_or_invite() {
    let mut st = state();
    st.room_exists = true;
    st.bot_joined = true;
    st.bob = Some("join");

    let mock = Mock::start(homeserver(st));
    let out = run(&mock.url, &[]);
    assert_eq!(out.status.code(), Some(0));

    let calls = mock.calls();
    assert!(
        !calls
            .iter()
            .any(|c| c.ends_with("/createRoom") || c.ends_with("/invite") || c.contains("/join/"))
    );
    assert!(calls.last().unwrap().starts_with("PUT "));
}

#[test]
fn joins_when_not_a_member() {
    let mut st = state();
    st.room_exists = true;
    st.bob = Some("invite");

    let mock = Mock::start(homeserver(st));
    assert_eq!(run(&mock.url, &[]).status.code(), Some(0));
    assert!(
        mock.calls()
            .iter()
            .any(|c| c.starts_with("POST /_matrix/client/v3/join/"))
    );
}

#[test]
fn room_in_use_race_repeats_lookup() {
    let mut st = state();
    st.in_use_once = true;

    let mock = Mock::start(homeserver(st));
    assert_eq!(run(&mock.url, &[]).status.code(), Some(0));
    assert_eq!(
        mock.calls()
            .iter()
            .filter(|c| c.contains("/directory/room/"))
            .count(),
        2
    );
}

#[test]
fn encrypted_room_aborts() {
    let mut st = state();
    st.room_exists = true;
    st.bot_joined = true;
    st.encrypted = true;

    let mock = Mock::start(homeserver(st));
    assert_eq!(run(&mock.url, &[]).status.code(), Some(2));
    assert!(!mock.calls().iter().any(|c| c.starts_with("PUT ")));
}

#[test]
fn rate_limit_is_retried_with_same_txn_id() {
    let mut st = state();
    st.limit_first_send = true;

    let mock = Mock::start(homeserver(st));
    assert_eq!(run(&mock.url, &[]).status.code(), Some(0));

    let log = mock.log.lock().unwrap();
    let puts: Vec<_> = log.iter().filter(|(m, _, _)| m == "PUT").collect();
    assert_eq!(puts.len(), 2);
    assert_eq!(puts[0].1, puts[1].1);
}

#[test]
fn rate_limit_exhaustion_fails() {
    let mock = Mock::start(Box::new(|_, _, _| {
        (
            429,
            r#"{"errcode":"M_LIMIT_EXCEEDED","retry_after_ms":1}"#.into(),
        )
    }));
    assert_eq!(run(&mock.url, &[]).status.code(), Some(2));
    assert_eq!(mock.calls().len(), 8);
}

#[test]
fn invalid_token_fails() {
    let mock = Mock::start(Box::new(|_, _, _| (401, err("M_UNKNOWN_TOKEN", "bad"))));
    assert_eq!(run(&mock.url, &[]).status.code(), Some(2));
}

#[test]
fn unreachable_server_fails() {
    assert_eq!(run("http://127.0.0.1:1", &[]).status.code(), Some(2));
}

#[test]
fn long_message_is_split() {
    let mut st = state();
    st.room_exists = true;
    st.bot_joined = true;
    st.bob = Some("join");

    let mock = Mock::start(homeserver(st));
    let long = "x".repeat(130000);
    assert_eq!(
        run(&mock.url, &[("ENVNOTIFYMATRIX_MESSAGE", &long)])
            .status
            .code(),
        Some(0)
    );

    let log = mock.log.lock().unwrap();
    let puts: Vec<_> = log.iter().filter(|(m, _, _)| m == "PUT").collect();
    assert_eq!(puts.len(), 3);
    assert!(puts.iter().all(|p| p.2.len() < 65536));
    assert_ne!(puts[0].1, puts[1].1);
}

#[test]
fn missing_variables_are_usage_errors() {
    let out = Command::new(env!("CARGO_BIN_EXE_env_notify_matrix"))
        .env_clear()
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(3));
}
