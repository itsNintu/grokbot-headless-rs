//! Lingering, the systemd setting that lets this service outlive a login.
//!
//! systemd stops a user's services when their last session ends, and starts
//! none at boot, unless lingering is on for the account. logind owns that
//! setting, so ask it each time and never store a copy.

use std::io::{self, IsTerminal, Write};

use tokio::process::Command;

use crate::capture;

fn uid() -> String {
    // SAFETY: geteuid takes no arguments and has no preconditions.
    unsafe { libc::geteuid() }.to_string()
}

/// None if loginctl can't run. logind answers with an error, not "no", for an
/// account that has no session, such as one reached through sudo.
pub async fn enabled() -> Option<bool> {
    let args = ["show-user", &uid(), "--property=Linger", "--value"];
    Some(capture("loginctl", &args, 3).await? == "yes")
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
        // polkit normally allows this for your own account without sudo.
        let result = Command::new("loginctl")
            .args(["enable-linger", &uid])
            .status()
            .await;
        if result.is_ok_and(|status| status.success()) {
            println!("Lingering is on.");
            return;
        }
    }
    println!("Lingering is still off. To turn it on, run sudo loginctl enable-linger {uid}");
}

/// Only an answer typed at the question counts. End of input means no.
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
        && stdin.read_line(&mut answer).is_ok_and(|bytes| bytes > 0)
        && ["", "y", "yes"].contains(&answer.trim().to_lowercase().as_str())
}
