#!/usr/bin/env python3
"""Run README commands verbatim on a clean, disposable systemd + SSH server in podman.

  box.py up NAME [ubuntu|omarchy]       build the image if needed, start the box, wait for SSH
  box.py paste NAME HEADING:N|FILE...   paste README sh blocks (or files) into one interactive shell
  box.py run NAME COMMAND               log in over SSH and run one command
  box.py peek NAME COMMAND              run one command as the same user without logging in
  box.py copy NAME FILE                 copy a local file to /tmp in the box
  box.py disconnect NAME                log in and out, wait 15 seconds, then report the user service
  box.py reboot NAME                    restart the box, then report the user service before anyone logs in
  box.py down NAME                      remove the box

`paste` sends each block with bracketed paste, as a terminal does, answers package prompts
and `[Y/n]` with Enter, and fails on a non-zero status or on any command that failed
along the way. Transcripts go to /tmp/verify-grokbot-headless-rs/NAME/ and survive `down`.
`disconnect` and `reboot` print PASS or FAIL and exit 1 on FAIL. Both fail while lingering is off.
Set ARCH=arm64 for `up` to test the ARM archive. On an x86_64 host that needs QEMU and is slow.
"""
import fcntl, os, platform, pty, re, select, signal, struct, subprocess, sys, termios, time
from pathlib import Path

REPO = Path(__file__).resolve().parents[4]
ROOT = Path("/tmp/verify-grokbot-headless-rs")
USER = "alice"
# Name the architecture everywhere. Podman's local tags follow whichever one was pulled last.
ARCH = os.environ.get("ARCH") or {"x86_64": "amd64", "aarch64": "arm64"}[platform.machine()]
ACCOUNT = f"""RUN useradd -m -s /bin/bash {USER} && install -d -m700 -o {USER} -g {USER} /home/{USER}/.ssh \\
 && echo '{USER} ALL=(ALL) NOPASSWD: ALL' > /etc/sudoers.d/{USER}
CMD ["/sbin/init"]
"""
IMAGES = {
    "ubuntu": """FROM docker.io/library/ubuntu:26.04
RUN apt-get update -qq && DEBIAN_FRONTEND=noninteractive apt-get install -y -qq systemd systemd-sysv \\
  libpam-systemd dbus-user-session openssh-server sudo curl ca-certificates >/dev/null && systemctl enable ssh
""" + ACCOUNT,
    # Arch with Omarchy's own repository. Rootless containers cannot use pacman's download sandbox.
    # Omarchy has polkit, which lets users turn on their own lingering without sudo.
    "omarchy": """FROM docker.io/library/archlinux:base
RUN base=https://raw.githubusercontent.com/omacom/omarchy/quattro/default/pacman \\
 && curl -fsSL $base/pacman-stable.conf | sed 's/^DownloadUser.*/DisableSandbox/' > /etc/pacman.conf \\
 && curl -fsSL $base/mirrorlist-stable > /etc/pacman.d/mirrorlist \\
 && pacman-key --init && pacman-key --populate archlinux \\
 && sed 's/^SigLevel.*/SigLevel = Never/' /etc/pacman.conf > /tmp/bootstrap.conf \\
 && pacman --config /tmp/bootstrap.conf -Sy --noconfirm omarchy-keyring && pacman-key --populate omarchy \\
 && pacman -Syu --noconfirm --needed sudo openssh polkit && ssh-keygen -A && systemctl enable sshd
""" + ACCOUNT,
}


def sh(*args, **kwargs):
    return subprocess.run(args, text=True, capture_output=True, **kwargs)


def container(name):
    return f"verify-gbh-{name}"


def ssh(name, tty=False):
    port = sh("podman", "port", container(name), "22").stdout.strip().rsplit(":", 1)[-1]
    if not port:
        sys.exit(f"no running box named {name}")
    return ["ssh", *(["-tt"] if tty else []), "-i", str(ROOT / name / "key"), "-p", port, "-o", "IdentitiesOnly=yes",
            "-o", "StrictHostKeyChecking=no", "-o", "UserKnownHostsFile=/dev/null", "-o", "LogLevel=ERROR",
            "-o", "ConnectTimeout=3", f"{USER}@127.0.0.1"]


def peek(name):
    # Every login starts the user manager, and with it the enabled service, even with lingering off.
    # `systemctl --user -M USER@` is a login too, and so is `su` or `runuser` on some distributions.
    return ["podman", "exec", "-u", USER, container(name), "bash", "-c", 'export XDG_RUNTIME_DIR=/run/user/$UID; eval "$1"', "bash"]


def up(name, kind="ubuntu"):
    # Each box has its own directory and key, so boxes can start side by side.
    key = ROOT / name / "key"
    key.parent.mkdir(mode=0o700, parents=True, exist_ok=True)
    key.unlink(missing_ok=True)
    subprocess.run(["ssh-keygen", "-q", "-t", "ed25519", "-N", "", "-f", str(key)], check=True)
    image = f"verify-gbh-{kind}-{ARCH}"
    subprocess.run(["podman", "build", "-q", "--arch", ARCH, "-t", image, "-"], input=IMAGES[kind], text=True,
                   check=True, stdout=subprocess.DEVNULL)
    # systemd services in the Arch image need these. Ubuntu works without them.
    extra = ["--cap-add", "AUDIT_WRITE,AUDIT_CONTROL,SYS_ADMIN,NET_ADMIN", "--security-opt", "seccomp=unconfined"] if kind == "omarchy" else []
    subprocess.run(["podman", "run", "-d", "--arch", ARCH, "--name", container(name), "--hostname", name, "--systemd=always",
                    *extra, "-p", "127.0.0.1::22", image], check=True, stdout=subprocess.DEVNULL)
    subprocess.run(["podman", "exec", "-i", container(name), "install", "-m600", "-o", USER, "-g", USER, "/dev/stdin",
                    f"/home/{USER}/.ssh/authorized_keys"], input=key.with_suffix(".pub").read_text(), text=True, check=True)
    for _ in range(60):
        if sh(*ssh(name), "systemctl --user is-system-running").stdout.strip() in ("running", "degraded"):
            return print(f"{name} is ready ({kind}, {ARCH})")
        time.sleep(0.5)
    sys.exit(f"{name} did not reach a working user session")


def block(spec):
    """Return a README block named `Heading:N`, or the text of a file."""
    if Path(spec).is_file():
        return Path(spec).read_text()
    heading, _, number = spec.rpartition(":")
    section = re.search(rf"^#+ {re.escape(heading)}\n(.*?)(?=^#{{1,3}} |\Z)", (REPO / "README.md").read_text(), re.M | re.S)
    blocks = re.findall(r"^```sh\n(.*?)^```", section.group(1), re.M | re.S) if section else []
    if not number.isdigit() or not 1 <= int(number) <= len(blocks):
        sys.exit(f"README has no sh block {spec!r}")
    return blocks[int(number) - 1]


def paste(name, *specs):
    texts = [(spec, block(spec)) for spec in specs]
    command = ssh(name, tty=True)
    pid, fd = pty.fork()
    if pid == 0:
        os.execvp(command[0], command)
    # A narrow terminal makes bash cut the prompt that marks completion.
    fcntl.ioctl(fd, termios.TIOCSWINSZ, struct.pack("HHHH", 50, 200, 0, 0))
    question = re.compile(rb"\[Y/n\]|Enter a (?:number|selection) \(default=\w+\)")
    buf = b""

    def wait(pattern, seconds):
        nonlocal buf
        deadline, scanned = time.time() + seconds, 0
        while time.time() < deadline:
            if select.select([fd], [], [], 0.2)[0]:
                try:
                    data = os.read(fd, 65536)
                except OSError:
                    break
                start, buf = len(buf), buf + data
                for match in question.finditer(buf, max(0, start - 64)):
                    if match.end() > start:
                        os.write(fd, b"\r")
            if match := re.compile(pattern).search(buf, max(0, scanned - 256)):
                return match
            scanned = len(buf)

    wait(rb"[$#] ", 15)
    # The prompt reports the status, so nothing is typed ahead of a command that reads input.
    # Omarchy's default .bashrc starts Starship, which would redraw it from PROMPT_COMMAND.
    os.write(fd, b"unset PROMPT_COMMAND; export TERM=dumb PAGER=cat; cd ~; trap 'echo \"__FAILED status=$? command: $BASH_COMMAND\"' ERR;"
                 b" PS1='__AT status=$? \\$ '; PS2=''\r")
    wait(rb"__AT status=\d+ [$#] ", 15)
    time.sleep(0.3)
    limit, good = float(os.environ.get("LIMIT", "60")), True
    for spec, text in texts:
        buf, began = b"", time.time()
        os.write(fd, b"\x1b[200~" + text.rstrip("\n").encode() + b"\x1b[201~\r")
        done = wait(rb"__AT status=(\d+) [$#] ", limit)
        out = re.sub(rb"\x1b\][^\x07\x1b]*(?:\x07|\x1b\\)|\x1b\[[0-9;?]*[A-Za-z]|\r", b"", buf).decode(errors="replace")
        out = re.sub(r"(loginDeepControl\?)\S+", r"\1[redacted]", out)
        failed = re.findall(r"^__FAILED.*", out, re.M)
        good = bool(done) and done.group(1) == b"0" and not failed
        verdict = f"{'PASS' if good else 'FAIL'} {spec} ({'status ' + done.group(1).decode() if done else 'timeout'}, {len(failed)} failed commands, {time.time() - began:.0f}s)"
        with open(ROOT / name / "transcript.txt", "a") as transcript:
            transcript.write(f"$ {text.rstrip()}\n{out.rstrip()}\n{verdict}\n\n")
        print(f"{out.strip()}\n{verdict}", flush=True)
        if not good:
            break
        time.sleep(0.3)
    os.kill(pid, signal.SIGHUP)
    sys.exit(0 if good else 1)


def service(name, prop):
    return sh(*peek(name), f"systemctl --user show grokbot-headless-rs.service -P {prop}").stdout.strip()


def logins(name):
    sessions = sh(*peek(name), "loginctl list-sessions --no-legend", check=True).stdout
    return sum("manager" not in line for line in sessions.splitlines())


def report(name, when, pid=None):
    """Say whether the service runs with nobody logged in, as the same process if `pid` is given."""
    state, now, count = service(name, "ActiveState"), service(name, "MainPID"), logins(name)
    linger = sh(*peek(name), f"test -e /var/lib/systemd/linger/{USER}").returncode == 0
    # With lingering off, the service can only run because of another login, and systemd will stop it again.
    good = state == "active" and linger and not count and pid in (None, now)
    found = f"{state}, pid {now}" if state else f"not running, {USER} has no user manager"
    print(f"{'PASS' if good else 'FAIL'} {when}: {found}, {count} login sessions, lingering {'on' if linger else 'off'}")
    sys.exit(0 if good else 1)


def disconnect(name):
    # With lingering off, this login starts the service. Wait for that before reading its PID.
    before = sh(*ssh(name), "systemctl --user is-system-running --wait >/dev/null; "
                "systemctl --user show grokbot-headless-rs.service -P MainPID", check=True).stdout.strip()
    print(f"logged in: pid {before}", flush=True)
    # logind stops the user manager 10 seconds after the last session ends.
    quiet, limit = time.time(), time.time() + 60
    while time.time() < quiet + 15:
        if logins(name):
            quiet = time.time()
        if time.time() > limit:
            sys.exit("FAIL a login session stayed open")
        time.sleep(0.5)
    report(name, "15 seconds after logout", before)


def reboot(name):
    subprocess.run(["podman", "restart", "-t", "10", container(name)], check=True, stdout=subprocess.DEVNULL)
    limit = time.time() + 30
    while service(name, "ActiveState") != "active" and time.time() < limit:
        time.sleep(0.5)
    report(name, "after restart")


def main():
    action, *args = sys.argv[1:] or ["help"]
    if action == "up": up(*args)
    elif action == "paste": paste(*args)
    elif action == "run": sys.exit(subprocess.run([*ssh(args[0]), args[1]]).returncode)
    elif action == "peek": sys.exit(subprocess.run([*peek(args[0]), args[1]]).returncode)
    elif action == "copy": sys.exit(subprocess.run(["podman", "cp", args[1], f"{container(args[0])}:/tmp/"]).returncode)
    elif action == "disconnect": disconnect(*args)
    elif action == "reboot": reboot(*args)
    elif action == "down": subprocess.run(["podman", "rm", "-f", "-t", "2", container(args[0])], check=True, stdout=subprocess.DEVNULL)
    else: sys.exit(__doc__)


main()
