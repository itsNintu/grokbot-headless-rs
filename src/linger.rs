//! Lingering, the systemd setting that lets this service outlive a login.
//!
//! systemd stops a user's services when their last session ends, and starts
//! none at boot, unless lingering is on for the account. logind owns that
//! setting, so ask it each time and never store a copy.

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

/// Lingering covers every service of the account, so leave the change to the user.
/// Don't ask here. A script that relays the sign-in link has nobody to answer.
pub async fn advise() {
    if enabled().await == Some(false) {
        println!(
            "Lingering is off for this account, so systemd stops Grok Bot when you log out \
             and doesn't start it at boot. To change that, run loginctl enable-linger {}",
            uid()
        );
    }
}
