## About

The notification plugin **env\_notify\_matrix** sends a Matrix message
from your bot account to any user as you wish.

For security reasons, its CLI uses environment variables
because they are invisible to other processes.

## Build

Requirements: Rust (1.85 or newer), `pkg-config`, libclang (for bindgen) and
the development files of libcurl, Jansson and libsodium
(e.g. `libcurl4-openssl-dev libjansson-dev libsodium-dev libclang-dev pkg-config` on Debian).

Compile like any other Rust program: `cargo build -r`

Find the resulting binary directly under `target/release/`.

Alternatively, build via Nix using `package.nix`.

## Usage

1. Create a Matrix account for your bot and obtain its access token
2. Run (e.g.) the following command to notify `@al2klimov:example.org`:

```bash
ENVNOTIFYMATRIX_SERVER=https://matrix.example.org \
  ENVNOTIFYMATRIX_TOKEN=syt_xxxxxxxx \
  ENVNOTIFYMATRIX_RECIPIENT=@al2klimov:example.org \
  ENVNOTIFYMATRIX_MESSAGE=test \
  env_notify_matrix
```

Finally, check your inbox:

![](demo.png)

Environment variables:

| Variable                    | Required | Description                                  |
|-----------------------------|----------|----------------------------------------------|
| `ENVNOTIFYMATRIX_SERVER`    | yes      | Homeserver `http(s)://` URL                  |
| `ENVNOTIFYMATRIX_TOKEN`     | yes      | The bot's access token                       |
| `ENVNOTIFYMATRIX_RECIPIENT` | yes      | Who to notify, like `@user:server`           |
| `ENVNOTIFYMATRIX_MESSAGE`   | yes      | The message text                             |
| `ENVNOTIFYMATRIX_SERVICE`   | no       | Service name, see below                      |

One bot can notify any number of recipients.
But when multiple senders don't trust each other, each should have an own bot.

### Separate rooms per service

If you monitor multiple distinct services, such as load and disk,
set `ENVNOTIFYMATRIX_SERVICE` to the service name the alert is about.
Each sender/recipient/service combination gets its own room (named after
the service), so you can mute individual services in your Matrix client.

### Limitations

End-to-end encrypted rooms are not supported.
