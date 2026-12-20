mod ffi;
mod http;
mod json;
mod matrix;

use std::ffi::OsString;
use std::process::ExitCode;

const EXIT_OK: u8 = 0;
const EXIT_FAILURE: u8 = 2;
const EXIT_USAGE: u8 = 3;

struct Config {
    server: String,
    token: String,
    recipient: String,
    message: String,
    service: String,
}

fn strict(name: &str, value: Option<OsString>, required: bool) -> Result<String, String> {
    match value {
        None if required => Err(format!("{name} is required")),
        None => Ok(String::new()),
        Some(v) => v
            .into_string()
            .map_err(|_| format!("{name} is not valid UTF-8")),
    }
}

fn config(get: impl Fn(&str) -> Option<OsString>) -> Result<Config, String> {
    let server = strict(
        "ENVNOTIFYMATRIX_SERVER",
        get("ENVNOTIFYMATRIX_SERVER"),
        true,
    )?;
    let token = strict("ENVNOTIFYMATRIX_TOKEN", get("ENVNOTIFYMATRIX_TOKEN"), true)?;
    let recipient = strict(
        "ENVNOTIFYMATRIX_RECIPIENT",
        get("ENVNOTIFYMATRIX_RECIPIENT"),
        true,
    )?;

    let message = get("ENVNOTIFYMATRIX_MESSAGE")
        .ok_or_else(|| "ENVNOTIFYMATRIX_MESSAGE is required".to_string())?
        .to_string_lossy()
        .into_owned();
    let service = get("ENVNOTIFYMATRIX_SERVICE")
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();

    if !(server.starts_with("https://") || server.starts_with("http://")) {
        return Err("ENVNOTIFYMATRIX_SERVER must be an http(s) URL".to_string());
    }

    if !recipient.starts_with('@') || !recipient.contains(':') {
        return Err("ENVNOTIFYMATRIX_RECIPIENT must look like @user:server".to_string());
    }

    Ok(Config {
        server,
        token,
        recipient,
        message,
        service,
    })
}

fn main() -> ExitCode {
    let cfg = match config(|k| std::env::var_os(k)) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("{e}");
            return ExitCode::from(EXIT_USAGE);
        }
    };

    match matrix::Client::new(&cfg.server, &cfg.token).notify(
        &cfg.recipient,
        &cfg.service,
        &cfg.message,
    ) {
        Ok(()) => ExitCode::from(EXIT_OK),
        Err(e) => {
            eprintln!("{e}");
            ExitCode::from(EXIT_FAILURE)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn env(pairs: &[(&str, &str)]) -> impl Fn(&str) -> Option<OsString> {
        let map: HashMap<String, OsString> = pairs
            .iter()
            .map(|(k, v)| (k.to_string(), OsString::from(v)))
            .collect();
        move |k| map.get(k).cloned()
    }

    const ALL: [(&str, &str); 4] = [
        ("ENVNOTIFYMATRIX_SERVER", "https://m.example.org"),
        ("ENVNOTIFYMATRIX_TOKEN", "t"),
        ("ENVNOTIFYMATRIX_RECIPIENT", "@u:example.org"),
        ("ENVNOTIFYMATRIX_MESSAGE", "hi"),
    ];

    #[test]
    fn accepts_minimal_config() {
        let cfg = config(env(&ALL)).ok().unwrap();
        assert_eq!(cfg.service, "");
        assert_eq!(cfg.message, "hi");
    }

    #[test]
    fn rejects_missing_and_malformed() {
        for i in 0..ALL.len() {
            let mut v = ALL.to_vec();
            v.remove(i);
            assert!(config(env(&v)).is_err());
        }

        let mut v = ALL.to_vec();
        v[2].1 = "user";
        assert!(config(env(&v)).is_err());

        let mut v = ALL.to_vec();
        v[0].1 = "ftp://x";
        assert!(config(env(&v)).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn invalid_utf8() {
        use std::os::unix::ffi::OsStringExt;

        let bad = OsString::from_vec(vec![0xff]);
        let get = |k: &str| match k {
            "ENVNOTIFYMATRIX_TOKEN" => Some(bad.clone()),
            "ENVNOTIFYMATRIX_MESSAGE" => Some(bad.clone()),
            _ => ALL
                .iter()
                .find(|(n, _)| *n == k)
                .map(|(_, v)| OsString::from(v)),
        };
        assert!(config(get).is_err());

        let get = |k: &str| match k {
            "ENVNOTIFYMATRIX_MESSAGE" => Some(bad.clone()),
            "ENVNOTIFYMATRIX_SERVICE" => Some(bad.clone()),
            _ => ALL
                .iter()
                .find(|(n, _)| *n == k)
                .map(|(_, v)| OsString::from(v)),
        };
        let cfg = config(get).ok().unwrap();
        assert_eq!(cfg.message, "\u{fffd}");
        assert_eq!(cfg.service, "\u{fffd}");
    }
}
