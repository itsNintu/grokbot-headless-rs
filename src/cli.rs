use std::{env, process::ExitCode};

use crate::{config::NAME, state::Policy};

pub enum Action {
    Login,
    Run,
    Status,
    Check { local: bool },
    Policy { policy: Policy },
    Logout,
}

const COMMANDS: &[(&str, &str, &str)] = &[
    (
        "login",
        "",
        "Show a private sign-in link on this terminal. Then offer to keep the service running after logout.",
    ),
    (
        "run",
        "",
        "Supervise the installed daemon in the foreground.",
    ),
    (
        "status",
        "",
        "Show machine, daemon, policy, expiry and service state as JSON.",
    ),
    (
        "check",
        " [--local]",
        "Verify compatibility. Use --local to skip remote checks.",
    ),
    (
        "policy",
        " <ask|always|never>",
        "Register this computer and set approvals (default ask).",
    ),
    (
        "logout",
        "",
        "Stop the service and remove credentials. Keep identity and policy.",
    ),
];

pub fn parse() -> Result<Action, ExitCode> {
    // Invalid UTF-8 and empty words both fail validation. Never echo arguments.
    let mut args = env::args_os()
        .skip(1)
        .map(|s| s.into_string().unwrap_or_default());
    let command = args.next().unwrap_or_default();
    match (args.next(), args.next()) {
        (None, _) => parse_args(&[&command]),
        (Some(arg), None) => parse_args(&[&command, &arg]),
        _ => Err(invalid()),
    }
}

fn parse_args(args: &[&str]) -> Result<Action, ExitCode> {
    match args {
        ["login"] => return Ok(Action::Login),
        ["run"] => return Ok(Action::Run),
        ["status"] => return Ok(Action::Status),
        ["logout"] => return Ok(Action::Logout),
        ["check"] => return Ok(Action::Check { local: false }),
        ["check", "--local"] => return Ok(Action::Check { local: true }),
        ["--version" | "-V"] => println!("{NAME} {}", env!("CARGO_PKG_VERSION")),
        ["help" | "--help" | "-h"] => {
            println!(
                "{}\n\nUsage: {NAME} <command>\n",
                env!("CARGO_PKG_DESCRIPTION")
            );
            for (command, usage, description) in COMMANDS {
                println!("  {command}{usage}\n      {description}");
            }
            println!("\nOptions: -h, --help    -V, --version");
        }
        ["help", command] | [command, "-h" | "--help"] => {
            let Some((name, usage, description)) =
                COMMANDS.iter().find(|(name, _, _)| name == command)
            else {
                return Err(invalid());
            };
            println!("Usage: {NAME} {name}{usage}\n\n{description}");
        }
        ["policy", rest @ ..] => {
            let policy = match rest {
                ["ask"] => Policy::Ask,
                ["always"] => Policy::Always,
                ["never"] => Policy::Never,
                _ => {
                    eprintln!("Usage: {NAME} policy <ask|always|never>");
                    return Err(ExitCode::from(2));
                }
            };
            return Ok(Action::Policy { policy });
        }
        _ => return Err(invalid()),
    }
    Err(ExitCode::SUCCESS)
}

fn invalid() -> ExitCode {
    eprintln!("Usage: {NAME} <command>\nTry '{NAME} --help' for available commands.");
    ExitCode::from(2)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selects_command_and_rejects_extra_arguments() {
        assert!(matches!(
            parse_args(&["check"]),
            Ok(Action::Check { local: false })
        ));
        assert!(matches!(
            parse_args(&["check", "--local"]),
            Ok(Action::Check { local: true })
        ));
        assert!(matches!(
            parse_args(&["policy", "ask"]),
            Ok(Action::Policy {
                policy: Policy::Ask
            })
        ));
        for invalid in [
            &[][..],
            &["check", "--remote"],
            &["run", ""],
            &["policy"],
            &["policy", "other"],
            &["policy", "always", "extra"],
        ] {
            assert_eq!(parse_args(invalid).err(), Some(ExitCode::from(2)));
        }
    }

    #[test]
    fn help_and_version_require_no_configuration_or_action() {
        for args in [
            &["--help"][..],
            &["--version"],
            &["policy", "-h"],
            &["help", "run"],
        ] {
            assert_eq!(parse_args(args).err(), Some(ExitCode::SUCCESS));
        }
        assert_eq!(
            parse_args(&["help", "other"]).err(),
            Some(ExitCode::from(2))
        );
    }
}
