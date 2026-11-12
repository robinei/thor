//! The account, managed through thor-system's root helper `/usr/lib/thor/thor-account`. It is run with
//! pkexec, and polkit lets the active session's user run it without asking.
//!
//! - The account is read from the status the helper records in `/run/thor-account` (at boot, and after
//!   each change it makes): whether the session's user has a password and whether remote login (sshd) is
//!   on. Reading it needs no polkit, which refuses pkexec for a while when the console's login is being
//!   replaced, as ClamShell is a user service outside the login session. Without the file (its boot
//!   service failed) that is logged and the helper's `status` is run instead.
//! - `password` sets the password. It reads the current password first, if there is one, then the new
//!   one, each on a line of its stdin.
//! - `ssh on` and `ssh off` turn remote login on and off.
//!
//! Off the device, where there is no helper, the account reads as unavailable.

use std::path::Path;
use std::time::Duration;

use clamshell_state::setup::account::{Account, AccountCommand};

use crate::os::command;

/// The helper.
const HELPER: &str = "/usr/lib/thor/thor-account";

/// The status the helper records (`thor-account record`), root's and readable by all.
const STATUS_FILE: &str = "/run/thor-account";

/// How long the helper may take. Setting a password hashes it, and turning remote login on starts sshd.
const HELPER_LIMIT: Duration = Duration::from_secs(30);

/// The account as the helper recorded it, or as it reads it when it recorded nothing: none without a
/// helper, and why if it couldn't.
pub(crate) fn read() -> Account {
    read_from(Path::new(HELPER), Path::new(STATUS_FILE), || run(&["status"], None))
}

/// [`read`] with the helper at `helper`, its status at `file`, and `status` running it.
fn read_from(helper: &Path, file: &Path, status: impl FnOnce() -> Result<String, String>) -> Account {
    if !helper.exists() {
        return Account::NoHelper;
    }
    match std::fs::read_to_string(file) {
        Ok(out) => return parse(&out),
        Err(e) => log::warn!("account: {} unreadable ({e}): reading it through pkexec", file.display()),
    }
    match status() {
        Ok(out) => parse(&out),
        Err(e) => {
            log::warn!("account: {e}");
            Account::Failed(e)
        }
    }
}

/// What the helper's `status` says.
fn parse(out: &str) -> Account {
    let line = |l: &str| out.lines().any(|x| x.trim() == l);
    Account::Read { password: line("password set"), ssh: line("ssh on") }
}

/// Asks the helper for a change. Returns what it did, or why it didn't. [`AccountCommand::Read`] is
/// handled by [`read`].
pub(crate) fn change(command: &AccountCommand) -> Result<String, String> {
    if !Path::new(HELPER).exists() {
        return Err("Not on this system".to_owned());
    }
    match command {
        AccountCommand::Read => Ok(String::new()),
        AccountCommand::Password { current, new } => {
            let mut input = String::new();
            if let Some(current) = current {
                input.push_str(&current.0);
                input.push('\n');
            }
            input.push_str(&new.0);
            input.push('\n');
            run(&["password"], Some(&input)).map(|_| "Password set".to_owned())
        }
        AccountCommand::Ssh(on) => {
            run(&["ssh", if *on { "on" } else { "off" }], None).map(|_| if *on { "Remote login on" } else { "Remote login off" }.to_owned())
        }
    }
}

/// Runs the helper through pkexec with `args` and `input` on its stdin. Returns its output, or its
/// message from stderr when it fails.
fn run(args: &[&str], input: Option<&str>) -> Result<String, String> {
    let out = command::run("pkexec", &[&[HELPER], args].concat(), input.map(str::as_bytes), HELPER_LIMIT)?;
    if out.status.success() {
        return Ok(String::from_utf8_lossy(&out.stdout).into_owned());
    }
    let said = out.said();
    Err(capitalised(if said.is_empty() { "failed" } else { &said }))
}

/// A message capitalised for a notice: "wrong password" becomes "Wrong password".
fn capitalised(text: &str) -> String {
    let mut chars = text.chars();
    chars.next().map(|c| c.to_uppercase().chain(chars).collect()).unwrap_or_default()
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::panic)]
mod tests {
    use super::*;

    #[test]
    fn the_helpers_status_and_messages() {
        assert_eq!(parse("password set\nssh off\n"), Account::Read { password: true, ssh: false });
        assert_eq!(parse("password none\nssh on\n"), Account::Read { password: false, ssh: true });
        assert_eq!(capitalised("wrong password"), "Wrong password");
        assert_eq!(capitalised(""), "");
    }

    /// The recorded status is read, the helper not run; without it, the helper is; without a helper,
    /// neither.
    #[test]
    fn the_account_is_read_from_the_recorded_status_or_else_through_the_helper() {
        let dir = tempfile::tempdir().unwrap();
        let helper = dir.path().join("thor-account");
        let file = dir.path().join("status");
        let not_run = || -> Result<String, String> { panic!("the helper run") };
        assert_eq!(read_from(&helper, &file, not_run), Account::NoHelper);
        std::fs::write(&helper, "").unwrap();
        std::fs::write(&file, "password set\nssh on\n").unwrap();
        assert_eq!(read_from(&helper, &file, not_run), Account::Read { password: true, ssh: true });
        std::fs::remove_file(&file).unwrap();
        assert_eq!(read_from(&helper, &file, || Ok("password none\nssh off\n".into())), Account::Read { password: false, ssh: false });
        assert_eq!(read_from(&helper, &file, || Err("Not authorized".into())), Account::Failed("Not authorized".into()));
    }
}
