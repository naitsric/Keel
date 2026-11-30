//! A folder of its own for what a run's builder keeps in `$TMPDIR`.
//!
//! Claude Code gives the commands of every session a user has the same temporary folder,
//! `/tmp/claude-<uid>`, and it's the only one its sandbox lets them write in. Builders asked for
//! the same thing in different projects pick the same names there: four runs upgrading Next.js
//! at once each wrote their build's log to `$TMPDIR/build-main.log`, which ended up with lines of
//! different projects, and one copied its project to `$TMPDIR/main`, a name any of the others
//! could have picked. With a folder per run, one run's commands can't write in another's: the
//! sandbox opens only their own.
//!
//! It's under `/tmp` and has a short name, not the run's whole id, because of what Claude Code
//! does with a folder it's given (see `keel_harness::command::TEMP_DIR`): it won't use one the
//! sandbox keeps from being read, as the home folder is, and it gives the commands the shared one
//! again if the path is longer than 33 bytes, so that the sockets tools put in `$TMPDIR` fit in the
//! 104 bytes a socket's path may have. The folder says which run it is, in a file the commands
//! can't write, and a run never uses or deletes one that says another.

use std::io::{self, Write};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

/// How much of a run's id names its folder: 48 bits of a random id.
const NAME_CHARS: usize = 12;

/// The file in a run's folder that says whose it is, with the run's whole id. Beside the folder
/// Claude Code makes for the commands, which is all of this they can write in.
const OWNER: &str = "run";

/// What a folder on its way to being deleted is called, beside the runs'. No run's folder starts
/// like this: theirs have letters and digits only.
const GOING: &str = "going-";

/// Where the runs of this user's Keel keep their temporary folders: `/tmp/<name>-<uid>`. The name
/// tells two Keels apart, such as the installed one and one built from a branch.
pub fn folder(name: &str) -> PathBuf {
    folder_of(name, user())
}

fn folder_of(name: &str, user: u32) -> PathBuf {
    PathBuf::from(format!("/tmp/{name}-{user}"))
}

fn user() -> u32 {
    // SAFETY: it reads the process's own user id, takes nothing and can't fail.
    unsafe { libc::getuid() }
}

/// A run's folder in `base`: the start of its id, for an id of letters, digits and dashes.
fn of_run(base: &Path, run_id: &str) -> Option<PathBuf> {
    let plain = run_id
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b == b'-');
    let name: String = run_id
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .take(NAME_CHARS)
        .collect();
    (plain && !name.is_empty()).then(|| base.join(name))
}

/// A folder only this user can open, made if it isn't there. `/tmp` is everyone's, so one that was
/// already there has to be a real folder of this user's, not a link and not someone else's.
fn private(dir: &Path) -> io::Result<()> {
    match std::fs::DirBuilder::new().mode(0o700).create(dir) {
        Ok(()) => return Ok(()),
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
        Err(error) => return Err(error),
    }
    let meta = std::fs::symlink_metadata(dir)?;
    if !meta.is_dir() || meta.uid() != user() {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            format!("{} isn't a folder of this user's", dir.display()),
        ));
    }
    if meta.permissions().mode() & 0o077 != 0 {
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
    }
    Ok(())
}

/// Whether the folder says it's this run's. One that says nothing yet is nobody's.
fn owned_by(dir: &Path, run_id: &str) -> Option<bool> {
    match std::fs::read_to_string(dir.join(OWNER)) {
        Ok(owner) => Some(owner == run_id),
        Err(error) if error.kind() == io::ErrorKind::NotFound => None,
        Err(_) => Some(false),
    }
}

/// The run's temporary folder in `base`, made if it isn't there and closed to other users. An
/// error if another run has the folder this one would get, which two ids that start alike would.
pub(crate) fn create(base: &Path, run_id: &str) -> io::Result<PathBuf> {
    let dir = of_run(base, run_id).ok_or(io::ErrorKind::InvalidInput)?;
    if let Some(parent) = base.parent() {
        std::fs::create_dir_all(parent)?;
    }
    private(base)?;
    private(&dir)?;
    let owned = match owned_by(&dir, run_id) {
        Some(owned) => owned,
        None => {
            // Never through a link, and never over what a step of another run just wrote.
            let said = std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .custom_flags(libc::O_NOFOLLOW)
                .open(dir.join(OWNER))
                .and_then(|mut file| file.write_all(run_id.as_bytes()));
            match said {
                Ok(()) => true,
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
                    owned_by(&dir, run_id) == Some(true)
                }
                Err(error) => return Err(error),
            }
        }
    };
    if !owned {
        return Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            format!("{} is another run's", dir.display()),
        ));
    }
    Ok(dir)
}

/// Takes a run's temporary folder out of the way, under a name no run has, for `delete_going` to
/// delete. A step that starts right after finds none and gets a new one, never one half deleted.
/// `false` if the run had none: another run's stays where it is.
pub(crate) fn move_aside(base: &Path, run_id: &str, unique: &str) -> bool {
    of_run(base, run_id).is_some_and(|dir| {
        owned_by(&dir, run_id) == Some(true)
            && std::fs::rename(dir, base.join(format!("{GOING}{unique}"))).is_ok()
    })
}

/// Deletes what `move_aside` took out of the way, also what an earlier pass, cut short, left.
/// A link in one goes as a link: what it points to is never opened.
pub(crate) fn delete_going(base: &Path) {
    for entry in std::fs::read_dir(base).into_iter().flatten().flatten() {
        if entry.file_name().to_string_lossy().starts_with(GOING) {
            crate::remove_all(&entry.path());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ONE: &str = "0f3a9c1e-7b2d-4e5f-8a6b-1c2d3e4f5a6b";
    const OTHER: &str = "9d8c7b6a-5f4e-4d3c-b2a1-0f9e8d7c6b5a";
    /// Another id that starts as `ONE` does, which would get the same folder.
    const LIKE_ONE: &str = "0f3a9c1e-7b2d-0000-0000-000000000000";

    #[test]
    fn each_run_gets_a_folder_of_its_own_that_only_this_user_opens() {
        let dir = tempfile::tempdir().unwrap();
        let base = dir.path().join("deep/keel-temp");
        let one = create(&base, ONE).unwrap();
        let other = create(&base, OTHER).unwrap();
        assert_eq!(one, base.join("0f3a9c1e7b2d"));
        assert_eq!(other, base.join("9d8c7b6a5f4e"));
        for folder in [&base, &one, &other] {
            let mode = std::fs::metadata(folder).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o700, "{}", folder.display());
        }
        assert_eq!(std::fs::read_to_string(one.join(OWNER)).unwrap(), ONE);
        // Another step of the same run keeps what's there.
        std::fs::write(one.join("build.log"), "x").unwrap();
        assert_eq!(create(&base, ONE).unwrap(), one);
        assert!(one.join("build.log").exists());
    }

    /// Measured with Claude Code 2.1.332 and a user id of three digits: a folder of 33 bytes is
    /// the commands' `TMPDIR`, with `claude-<uid>` after it, and one of 34 leaves them the shared
    /// one. A user id with more digits makes both names longer, so there's room to spare.
    #[test]
    fn the_folder_is_short_enough_for_claude_code_to_give_it_to_the_commands() {
        assert_eq!(folder("keel"), folder_of("keel", user()));
        for (name, user) in [("keel", 501), ("keel-dev", 501), ("keel", 12345)] {
            let dir = of_run(&folder_of(name, user), ONE).unwrap();
            let longer = user.to_string().len() - 3;
            assert!(dir.as_os_str().len() + longer <= 33, "{}", dir.display());
        }
        assert_eq!(
            of_run(&folder_of("keel", 501), ONE).unwrap(),
            Path::new("/tmp/keel-501/0f3a9c1e7b2d")
        );
    }

    #[test]
    fn a_folder_someone_else_could_open_is_closed_and_a_link_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let base = dir.path().join("keel-temp");
        std::fs::create_dir(&base).unwrap();
        std::fs::set_permissions(&base, std::fs::Permissions::from_mode(0o777)).unwrap();
        create(&base, ONE).unwrap();
        let mode = std::fs::metadata(&base).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o700);

        // In `/tmp` anyone can leave a link under the name Keel would use, to a folder of theirs
        // or of this user's.
        let elsewhere = dir.path().join("elsewhere");
        std::fs::create_dir(&elsewhere).unwrap();
        let linked = dir.path().join("linked");
        std::os::unix::fs::symlink(&elsewhere, &linked).unwrap();
        assert!(create(&linked, ONE).is_err());
        std::os::unix::fs::symlink(&elsewhere, base.join("9d8c7b6a5f4e")).unwrap();
        assert!(create(&base, OTHER).is_err());
        assert_eq!(std::fs::read_dir(&elsewhere).unwrap().count(), 0);
    }

    #[test]
    fn an_id_that_is_not_letters_digits_and_dashes_names_no_folder() {
        let dir = tempfile::tempdir().unwrap();
        let base = dir.path().join("keel-temp");
        for id in [
            "",
            "-",
            ".",
            "..",
            "../x",
            "a/b",
            "/etc",
            "a b",
            "going-1/x",
        ] {
            assert!(create(&base, id).is_err(), "{id:?}");
            assert!(!move_aside(&base, id, "u"), "{id:?}");
        }
    }

    /// Two ids that start alike would share a folder. The second run gets none, so its commands
    /// use Claude Code's, and it never deletes the first one's.
    #[test]
    fn a_run_never_uses_or_deletes_the_folder_of_another() {
        let dir = tempfile::tempdir().unwrap();
        let base = dir.path().join("keel-temp");
        let one = create(&base, ONE).unwrap();
        std::fs::write(one.join("build.log"), "x").unwrap();
        assert_eq!(
            create(&base, LIKE_ONE).unwrap_err().kind(),
            io::ErrorKind::AlreadyExists
        );
        assert!(!move_aside(&base, LIKE_ONE, "u1"));
        assert!(one.join("build.log").exists());
        assert_eq!(std::fs::read_to_string(one.join(OWNER)).unwrap(), ONE);
        // Once the first is over, the folder is free for the second.
        assert!(move_aside(&base, ONE, "u2"));
        assert_eq!(create(&base, LIKE_ONE).unwrap(), one);
    }

    #[test]
    fn a_folder_moved_aside_goes_and_the_other_runs_stay() {
        let dir = tempfile::tempdir().unwrap();
        let base = dir.path().join("keel-temp");
        let one = create(&base, ONE).unwrap();
        let other = create(&base, OTHER).unwrap();
        std::fs::create_dir_all(one.join("claude-501/main/node_modules")).unwrap();
        // What a link in it points to stays, with what's in it.
        let kept = dir.path().join("kept");
        std::fs::create_dir(&kept).unwrap();
        std::fs::write(kept.join("file"), "x").unwrap();
        std::os::unix::fs::symlink(&kept, one.join("claude-501/link")).unwrap();

        assert!(move_aside(&base, ONE, "u1"));
        assert!(!one.exists());
        // A step that starts now gets a new one, with nothing a command left.
        assert_eq!(create(&base, ONE).unwrap(), one);
        assert!(!one.join("claude-501").exists());
        delete_going(&base);
        let mut left: Vec<String> = std::fs::read_dir(&base)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        left.sort();
        assert_eq!(left, ["0f3a9c1e7b2d", "9d8c7b6a5f4e"]);
        assert!(other.exists());
        assert!(kept.join("file").exists());
        assert!(!move_aside(&base, "00000000-0000", "u2"), "there was none");
    }

    #[test]
    fn a_socket_in_the_folder_fits_in_a_path() {
        // A run's folder, Claude Code's own in it, and a socket as tsx names its own.
        let socket = of_run(&folder_of("keel-dev", 501), ONE)
            .unwrap()
            .join("claude-501/tsx-501/99999.pipe");
        assert!(socket.as_os_str().len() < 104, "{}", socket.display());
    }
}
