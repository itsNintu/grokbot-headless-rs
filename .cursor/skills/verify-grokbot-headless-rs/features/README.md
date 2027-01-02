# grokbot-headless-rs verification map

Use this index to pick what to drive, then follow the matching file.

## Baseline preconditions

- `binary` holds the absolute path of the binary under test.
- `drive.mjs` needs the official Grok Bot app in `/opt/Grok Bot`, an Electron runtime, OpenSSL, `script` from util-linux, and Node.js 20 or later. Electron can stand in for Node.js, as the script's header shows.
- `box.py` needs rootless podman, Python 3, an SSH client and network access. The first `up` builds an image, which takes about a minute.
- Box names are yours to choose. Use a fresh box for every install method, so that one can't hide a gap in another.

## Driving conventions

- `box.py paste NAME "Heading:N"` runs the Nth `sh` block under that README heading, unchanged. Blocks in one `paste` call share a shell, which the README's `$binary` variable relies on.
- Set `LIMIT` to a longer timeout in seconds for builds. The default is 60.
- A pass needs status 0 and no failed command along the way.
- "Release binary:1" downloads the published release. To test your own build, send the binary and `grokbot-headless-rs.service` to the box with `box.py copy`. Then replace that block with a file that contains `cd /tmp && binary=grokbot-headless-rs`.

## Features

- [Install](install.md) covers the release binary, the Arch package and source builds.
- [Sign in and register](sign-in-and-register.md) covers login, policy and the full check.
- [Supervise the daemon](supervise-daemon.md) covers running, status, a clean stop and logout.
- [Start at boot](start-at-boot.md) covers the user unit, lingering, the last logout and a restart with no login.
