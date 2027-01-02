#!/usr/bin/env bash
# Run inside a box as its user, after `box.py copy NAME scripts/drive.mjs`. Serves the fake backend now and
# after every restart, and points the CLI and the user service at it.  usage: fake-backend.sh ELECTRON
set -euo pipefail
electron=${1:?usage: fake-backend.sh ELECTRON}
install -Dm644 /tmp/drive.mjs ~/fake/drive.mjs
install -Dm644 /dev/stdin ~/.config/systemd/user/fake-backend.service <<UNIT
[Service]
Environment=ELECTRON_RUN_AS_NODE=1
ExecStart="$electron" %h/fake/drive.mjs --serve %h/fake
[Install]
WantedBy=default.target
UNIT
systemctl --user daemon-reload
systemctl --user enable --now fake-backend.service
until curl -s --cacert ~/fake/ca.pem https://127.0.0.1:8443/ >/dev/null; do sleep 0.2; done
# Add the test CA to the system's. Replacing the store would break curl in the same shell.
cat /etc/ssl/certs/ca-certificates.crt ~/fake/ca.pem > ~/fake/bundle.pem
install -d -m700 ~/.config/grokbot-headless-rs
install -m600 /dev/stdin ~/.config/grokbot-headless-rs/environment <<ENV
GROK_BOT_RUNTIME="$electron"
CURSOR_API_BASE_URL="https://127.0.0.1:8443"
CURSOR_WEBSITE_URL="https://127.0.0.1:8443"
SSL_CERT_FILE="$HOME/fake/bundle.pem"
NODE_EXTRA_CA_CERTS="$HOME/fake/ca.pem"
ENV
# New login shells use the same settings, as the README asks for a nonstandard install.
echo 'set -a; . ~/.config/grokbot-headless-rs/environment; set +a' | tee -a ~/.bashrc >/dev/null
echo "fake backend is ready"
