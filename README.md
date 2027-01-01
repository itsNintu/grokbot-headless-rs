# grokbot-headless-rs

Run the official Grok Bot local-computer daemon at boot on a Linux host with no
display or desktop session. A native Rust supervisor handles browser sign-in,
machine registration, credential renewal and process restarts. It starts the
installed daemon in Electron's Node mode and sends it
its bootstrap over Node IPC. No Electron window, renderer, X11, Wayland, Xvfb
or separately installed Node.js runtime is needed for operation.

**Compatibility is experimental.** This uses an internal protocol. The
[MIT-licensed Node reference](https://github.com/andreanjos/grokbot-headless/tree/1e3e666cef9799627ed00cad6e08f540d916fd56)
reports testing Grok Bot **0.30.0**. The Rust implementation has been tested
with a loopback HTTPS server and a fake daemon using real Node IPC.
On x86_64 Linux, the official **1.15.1** daemon started, published its PID
and stopped in an offline test with system Electron **43.8.9**. Live account
access and reconnect after reboot still need verification. Local checks cannot
detect changes in the remote protocol.

## Requirements

- Linux with systemd user services, a persistent home available at boot, and
  network access. Use a dedicated, unprivileged Linux account when possible.
- The official Grok Bot Linux app, normally in `/opt/Grok Bot`. Omarchy's
  [grok-bot package](https://github.com/omacom/omarchy-pkgs/tree/master/pkgbuilds/grok-bot)
  installs it there. The supervisor contains no proprietary app code.
- An Electron runtime with Node mode and ASAR support. Grok Bot 1.15.1's
  launcher tries to start a desktop even with `ELECTRON_RUN_AS_NODE=1`.
  On Arch, use an installed versioned Electron or install `electron`.
  The supervisor reads the official archive in place.
- A Grok Bot account with local-computer access and a browser on any device.
- An up-to-date system CA certificate store for HTTPS. The CLI uses Rustls.

The binary, package and user unit are all named `grokbot-headless-rs`. This
keeps them separate from the reference's `grok-bot-headless` command and
state. Stop any existing controller before setting this one up.

## Install

### Arch and Omarchy packages

The recipes are staged for submission. Until published, use the source
instructions below. Once available, choose **one** installation method.

| Source | Command |
| --- | --- |
| Omarchy repository | `sudo pacman -S grok-bot electron grokbot-headless-rs` |
| AUR | `yay -S grokbot-headless-rs` or `paru -S grokbot-headless-rs` |

The AUR package lists `grok-bot` as an optional dependency so a separate
official installation works too. Install the app before the local check.
The package provides `/usr/bin/grokbot-headless-rs` and
`/usr/lib/systemd/user/grokbot-headless-rs.service`. Enable it for the
intended Linux user after sign-in. No other account is enrolled.

### From source

Use current stable Rust, a C toolchain and Git. On Arch, install
`base-devel git ca-certificates` and choose either `rustup` for cross-target
builds or the distribution's `rust` package for a native build. As the service
user, clone the repository and choose one build below.

```sh
git clone https://github.com/itsNintu/grokbot-headless-rs.git
cd grokbot-headless-rs
```

**Static x86_64 Linux build.** Use a rustup-managed toolchain and install
`musl` on Arch or `musl-tools` on Debian/Ubuntu to provide `musl-gcc`.

```sh
rustup toolchain install stable --profile minimal --target x86_64-unknown-linux-musl
cargo +stable build --locked --release --target x86_64-unknown-linux-musl
binary=target/x86_64-unknown-linux-musl/release/grokbot-headless-rs
```

**Native build.** Use this for the distribution toolchain or another CPU
architecture. Both Arch package recipes use the native Rust target.

```sh
cargo build --release --locked
binary=target/release/grokbot-headless-rs
```

**Install either build.** In the same shell, install the binary and the
per-user unit.

```sh
install -Dm755 "$binary" "$HOME/.local/bin/grokbot-headless-rs"
install -d "$HOME/.config/systemd/user"
sed 's|/usr/bin/grokbot-headless-rs|%h/.local/bin/grokbot-headless-rs|g' \
  grokbot-headless-rs.service > "$HOME/.config/systemd/user/grokbot-headless-rs.service"
export PATH="$HOME/.local/bin:$PATH"
systemctl --user daemon-reload
```

Keep `~/.local/bin` on your shell's PATH for future CLI use. If switching to
the package later, remove the per-user binary and unit first to avoid
shadowing the packaged files.

## First sign-in and boot

Run the following **as the user that will execute approved actions**. Use a
private interactive terminal, for example over SSH with a TTY.

```sh
grokbot-headless-rs check --local
grokbot-headless-rs login
```

Open the one-time link in a browser, finish signing in, and wait for the CLI
to confirm authorization. Login uses OAuth with PKCE. Redirected output is
refused to keep the link out of logs. Avoid recorded terminal sessions.

**Register the machine** by setting its policy. Only the `policy` command
registers the computer and synchronizes the backend permission. Then check
that the service can issue both runtime credentials.

```sh
grokbot-headless-rs policy ask
grokbot-headless-rs check
```

After both commands succeed, enable the unit and lingering. Lingering starts
your user manager at boot and keeps it running after logout.

```sh
systemctl --user daemon-reload
systemctl --user enable --now grokbot-headless-rs.service
sudo loginctl enable-linger "$USER"
loginctl show-user "$USER" -p Linger
grokbot-headless-rs status
```

Expect `Linger=yes`, `serviceState` of `active`, and `daemonAlive` of `true`
once the daemon publishes its PID. After reboot, check the service start
time in the journal to confirm startup before an interactive login.

## Operations

| Command | What it does |
| --- | --- |
| `grokbot-headless-rs check --local` | Checks the executable and archive, resolves the daemon entry point and reads the actual installed version. No account or network required. |
| `grokbot-headless-rs check` | Also validates account credentials, refreshes them as needed and writes a fresh pair of runtime credentials. Sends no tool request. |
| `grokbot-headless-rs run` | Supervises the daemon in the foreground. Stop the unit first. Ctrl-C or SIGTERM shuts it down. |
| `grokbot-headless-rs status` | Prints JSON with machine label and ID, discovered PID and liveness, policy, credential expiries in Unix milliseconds, data root and systemd state. |
| `grokbot-headless-rs logout` | Stops the user service and deletes local credentials and runtime discovery files. Identity and policy remain. Stop a foreground supervisor first. |

```sh
systemctl --user status grokbot-headless-rs --no-pager
journalctl --user -b -u grokbot-headless-rs --no-pager
journalctl --user -u grokbot-headless-rs -f
systemctl --user restart grokbot-headless-rs
systemctl --user stop grokbot-headless-rs
```

The supervisor uses a single-threaded event loop. It sleeps until a timer,
signal, child exit or I/O event wakes it. It writes an atomic heartbeat every
20 seconds without forcing a disk flush. It renews runtime
credentials at half the shorter remaining lifetime or after 60 seconds,
whichever comes first. Account tokens enter the refresh window five minutes
before expiry. A failed renewal leaves the last complete descriptor in place.
After a daemon exit, restart delays grow from 2 to 60 seconds. A stable
minute resets the delay. Shutdown allows five seconds for the daemon to
handle SIGTERM before forced termination.

`status` checks the discovered PID's script argument in `/proc` to reject
stale records after PID reuse. Confirm the computer shows **Connected** in
Grok Bot separately. `serviceState` can be
`unknown` if the systemd user manager is unavailable. For sign-in problems,
stop the unit, run `login` again and repeat registration and the full check.

**Before switching accounts**, run
`systemctl --user disable --now grokbot-headless-rs` and then `logout`.
The previous policy, including `always`, survives logout. Complete
`policy ask` with the new account before enabling the unit again.

## Policy and security

| Policy | Effect |
| --- | --- |
| `ask` (default) | Request approval for local actions. Start here on a shared host. |
| `never` | Reject local actions. |
| `always` | Allow local actions without individual approval. |

Change a policy with `grokbot-headless-rs policy never` (or `ask` or
`always`) and then `systemctl --user restart grokbot-headless-rs`.
A rejected backend permission change leaves local settings unchanged.

**Commands and file operations run with the Linux user's permissions.** On a
shared host, processes using the same UID can also read that user's files.
Keep unrelated agents under separate accounts. Avoid passwordless sudo.
The `always` policy can grant remote access to everything this user can
access, including root privileges if configured.

- `~/.config/grokbot-headless-rs/` holds `credentials.json`, `machine.json`
  and an optional `environment` file.
- `~/.local/share/grokbot-headless-rs/` holds `settings.json`, the daemon
  credential descriptor, heartbeat and discovery files.
- Credentials are plaintext for unattended startup. The controller creates
  private directories (0700), writes files atomically (0600) and locks
  concurrent account operations. Protect the home directory and backups.
- Keep one-time links, credentials and authorization headers private. Inspect
  diagnostics before sharing them and remove machine identifiers. The
  supervisor discards child output and excludes server error bodies from logs.
  Logout removes local files. Review active devices and sessions in the
  account separately when decommissioning a host.

## Custom paths and development

With default paths the supervisor selects the highest installed
`/usr/lib/electron<major>/electron`, falling back to the app's own binary
for older packages. `check --local` reports the selected `runtime`. Setting
`GROK_BOT_BINARY` explicitly selects that launcher and locates its archive.
`GROK_BOT_RUNTIME` takes precedence for probing and running the daemon while
keeping the archive location unchanged. Use the actual executable, since
desktop wrappers can inject flags before the daemon script.

For a nonstandard install, export the same variables in your CLI shell and
set them in the unit's optional environment file. Use absolute paths. For
example, put these lines in `~/.config/grokbot-headless-rs/environment`
with mode 0600, substitute the actual paths and restart the unit.

```ini
GROK_BOT_BINARY="/opt/Grok Bot/grok-bot"
GROK_BOT_RUNTIME="/usr/lib/electron43/electron"
GROK_BOT_DAEMON_SCRIPT="/opt/Grok Bot/resources/app.asar/dist/local-exec-daemon/main.cjs"
```

The default archive is `resources/app.asar` beside the executable. Override
the manifest with `GROK_BOT_PACKAGE_JSON`. Development runs may isolate
state with `GROK_BOT_HEADLESS_CONFIG_DIR` and `SAND_DATA_ROOT`. If moving the
config directory for the unit, also adjust its `ConditionPathExists` and
`EnvironmentFile` paths.

The reference uses `https://api2.cursor.sh` and `https://cursor.com`. The
API and website overrides are `CURSOR_API_BASE_URL` and `CURSOR_WEBSITE_URL`
(or higher-priority `SAND_BACKEND_URL` and `SAND_CURSOR_WEBSITE_URL`).
**Use only trusted HTTPS endpoints.** The backend receives account
credentials. HTTP, embedded credentials, URL queries, fragments and API
redirects are rejected. Stored credentials are tied to the chosen backend.
For development, `SAND_AUTH_CLIENT_ID` overrides the OAuth client ID and
`SAND_CLIENT_APP_VERSION` overrides the advertised version. The local check
always probes the installed version.

## Updates

After updating the official app or replacing the controller binary, run

```sh
systemctl --user daemon-reload
grokbot-headless-rs check &&
  systemctl --user restart grokbot-headless-rs &&
  grokbot-headless-rs status
```

`testedVersion` means the exact version appears in the Node reference's
compatibility list. Other versions are allowed if the structural checks
succeed. The service skips startup without credentials or if the local
check fails. An incompatible installation found during a restart causes
exit 78, which suppresses further systemd restarts. Rejected authorization,
missing protocol routes and invalid credential responses also require
attention. Check the installed version, custom paths, account access and
journal. Fix compatibility before starting again.

## Tests and resource usage

The default tests need Node.js 20+, OpenSSL and `script` from util-linux. They use
a temporary home, a disposable TLS certificate, a fake backend bound to
loopback, a fake systemctl and a fake daemon. They never need a Grok Bot
installation, account or live service.

```sh
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test --locked
```

An opt-in smoke test starts the installed daemon, verifies discovery and
stops it without signing in. Run the test binary in a temporary home with
network access restricted to Unix sockets. This example needs Bash, jq and
a systemd user manager with namespace support.

```sh
(
  set -eo pipefail
  dir=$(mktemp -d)
  trap 'rm -rf "$dir"' EXIT
  testbin=$(cargo test --locked --bin grokbot-headless-rs --no-run --message-format=json |
    jq -r 'select(.executable != null) | .executable')
  install -m755 "$testbin" "$dir/test"
  systemd-run --user --pipe --wait --collect -p RuntimeMaxSec=40s \
    -p RestrictAddressFamilies=AF_UNIX -p ProtectHome=tmpfs -p NoNewPrivileges=yes \
    -p "WorkingDirectory=$dir" /usr/bin/env -i HOME="$dir" PATH=/usr/bin \
    "$dir/test" --ignored --exact app::tests::installed_daemon_startup
)
```

The release profile optimizes for size with full LTO, one code generation
unit, stripped symbols and abort-on-panic. CI verifies that the musl ELF has
no interpreter or shared library dependencies and runs the same lifecycle
fixture on that release binary. The installed Grok Bot application still
needs its own runtime libraries.

To measure a build, set `binary` as above and run

```sh
stat -c '%s bytes' "$binary"
node tests/fixtures/lifecycle.mjs "$binary" --measure-idle
```

This samples only the Rust supervisor in `/proc` for 65 seconds after a
two-second warm-up. It checks that three heartbeats and a credential renewal
occurred while the same fake daemon stayed alive. RSS excludes the daemon
and server. CPU is expressed as a percentage of one core. The fixture uses
a temporary CA and loopback networking, so production memory and CPU vary.

## Packaging

Run `packaging/stage-aur.sh /path/to/new-directory` on Arch to generate a
checksummed PKGBUILD and .SRCINFO for the current commit. Verify them against
the release tag before submission. The Omarchy recipe also needs its upstream
watch and the generated entry in `release/owners.json`.

See the [release and submission guide](packaging/README.md) for the
[AUR recipe](packaging/aur), [Omarchy recipe](packaging/omarchy/grokbot-headless-rs),
checksum generation and pre-submission checks.

## Uninstall

```sh
systemctl --user disable --now grokbot-headless-rs.service
grokbot-headless-rs logout
```

For a package install, run `sudo pacman -R grokbot-headless-rs`. For a source
install, remove `~/.local/bin/grokbot-headless-rs` and
`~/.config/systemd/user/grokbot-headless-rs.service`. Then run
`systemctl --user daemon-reload`. To purge identity, policy and residual
state too, remove the two controller directories listed above. Only run
`sudo loginctl disable-linger "$USER"` if no other service needs lingering.
The official Grok Bot application remains installed.

## License and affiliation

This independent, unofficial project is licensed under [MIT](LICENSE).
The protocol and lifecycle logic were ported from Andre Anjos's
[andreanjos/grokbot-headless](https://github.com/andreanjos/grokbot-headless)
under its [MIT license](https://github.com/andreanjos/grokbot-headless/blob/1e3e666cef9799627ed00cad6e08f540d916fd56/LICENSE).
It is unaffiliated with xAI, Cursor and Anysphere. Grok Bot and related
names belong to their respective owners. Use the official app and service
under their applicable terms.
