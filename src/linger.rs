//! Lingering, the systemd setting that lets this service outlive a login.
//!
//! systemd stops a user's services when their last session ends, and starts
//! none at boot, unless lingering is on for the account. logind owns that
//! setting, so ask it each time and never store a copy.

use std::{
    io::{self, IsTerminal, Write},
    time::Duration,
};

use tokio::{process::Command, time::timeout};

use crate::capture;

fn uid() -> String {
    // SAFETY: geteuid takes no arguments and has no preconditions.
    unsafe { libc::geteuid() }.to_string()
}

/// None if logind can't be asked.
pub async fn enabled() -> Option<bool> {
    let args = ["show-user", &uid(), "--property=Linger", "--value"];
    let (known, linger) = capture("loginctl", &args, 3).await?;
    if known {
        return Some(linger == "yes");
    }
    // logind also answers with an error for an account that has no session and
    // no lingering, such as one reached through sudo. See if it answers at all.
    let (reachable, _) = capture("loginctl", &["list-users"], 3).await?;
    reachable.then_some(false)
}

/// Lingering applies to every service of the account, so ask before changing it.
pub async fn offer() {
    if enabled().await != Some(false) {
        return;
    }
    let uid = uid();
    println!(
        "Lingering is off for this account, so systemd stops Grok Bot when you log out \
         and doesn't start it at boot."
    );
    if confirm("Turn lingering on?") {
        // polkit normally allows this for your own account without sudo. It may
        // ask for a password first. loginctl prints the reason if it fails.
        let mut command = Command::new("loginctl");
        command.args(["enable-linger", &uid]).kill_on_drop(true);
        let _ = timeout(Duration::from_secs(60), command.status()).await;
        if enabled().await == Some(true) {
            println!("Lingering is on.");
            return;
        }
    }
    println!("Lingering is still off. To turn it on, run sudo loginctl enable-linger {uid}");
}

/// Only an answer typed at the question and sent with Enter counts.
fn confirm(question: &str) -> bool {
    let stdin = io::stdin();
    if !stdin.is_terminal() {
        return false;
    }
    // Drop keys pressed while waiting for the browser, such as Enter.
    // SAFETY: tcflush takes a descriptor and a constant, and only fails with an error code.
    unsafe { libc::tcflush(libc::STDIN_FILENO, libc::TCIFLUSH) };
    print!("{question} [Y/n] ");
    let mut answer = String::new();
    io::stdout().flush().is_ok()
        && stdin.read_line(&mut answer).is_ok()
        && answer.ends_with('\n')
        && ["", "y", "yes"].contains(&answer.trim().to_lowercase().as_str())
}
