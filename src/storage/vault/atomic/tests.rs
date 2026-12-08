//! Tests of `vault::atomic` (`super`), in a file of their own so
//! the code file stays short (step AR10).

use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};

use super::*;

const TARGET: &str = "vault.age";

/// A fresh, empty directory under target/ and an fd for it.
fn fresh_dir(test: &str) -> (PathBuf, OwnedFd) {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("target/unit-atomic")
        .join(test);
    let _ = fs::remove_dir_all(&path);
    fs::create_dir_all(&path).unwrap();
    let fd = open_dir(&path);
    (path, fd)
}

fn open_dir(path: &Path) -> OwnedFd {
    let flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC;
    openat(rustix::fs::CWD, path, flags, Mode::empty()).unwrap()
}

fn target() -> FileName {
    FileName::new(TARGET).unwrap()
}

fn save(dir: &OwnedFd, bytes: &[u8]) -> Result<(), WriteError> {
    let c = Ciphertext::for_test(bytes.to_vec());
    atomic_write(dir, &target(), Payload::Ciphertext(&c))
}

/// The stamp `atomic_write_stamped` returns is the file it wrote
/// (review SR2): it matches until another writer replaces the file,
/// and it comes back also when only the directory sync failed, since
/// the rename committed; before the rename there is none.
#[test]
fn stamped_writes_vouch_for_their_own_file_only() {
    use crate::storage::vault::public_file::stamp;
    let (path, dir) = fresh_dir("stamped");
    let c = Ciphertext::for_test(b"ours".to_vec());
    let (written, ours) = atomic_write_stamped(&dir, &target(), Payload::Ciphertext(&c));
    written.unwrap();
    let ours = ours.unwrap();
    assert!(stamp(&dir, TARGET).unwrap() == Some(ours));
    // Another writer renames its file in: the stamp no longer matches.
    fs::write(path.join("other"), b"theirs").unwrap();
    fs::rename(path.join("other"), path.join(TARGET)).unwrap();
    assert!(stamp(&dir, TARGET).unwrap() != Some(ours));
    // Only the directory sync failed: committed, so stamped.
    let _armed = FailAt::arm(Step::DirFsync);
    let (written, after) = atomic_write_stamped(&dir, &target(), Payload::Ciphertext(&c));
    assert_eq!(written.unwrap_err().step, Step::DirFsync);
    assert!(stamp(&dir, TARGET).unwrap() == after);
    drop(_armed);
    // Failing before the rename: no stamp, the old file stays.
    let _armed = FailAt::arm(Step::Rename);
    let (written, none) = atomic_write_stamped(&dir, &target(), Payload::Ciphertext(&c));
    assert_eq!(written.unwrap_err().step, Step::Rename);
    assert!(none.is_none());
}

/// Sorted names in `path`.
fn entries(path: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(path)
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    names
}

fn mode(path: &Path) -> u32 {
    fs::symlink_metadata(path).unwrap().permissions().mode() & 0o7777
}

#[test]
fn file_names_allowed() {
    for ok in [
        "vault.age",
        "VERSION",
        "config.gen",
        "0123abcd.gen",
        "a",
        "a..b",
    ] {
        assert_eq!(FileName::new(ok).map(|n| n.0), Some(ok.to_owned()));
    }
    assert!(FileName::new(&"a".repeat(FileName::MAX_LEN)).is_some());
}

#[test]
fn file_names_refused() {
    let too_long = "a".repeat(FileName::MAX_LEN + 1);
    let bad = [
        "",
        ".",
        "..",
        ".hidden",
        ".vault.age.tmp-0011",
        "a/b",
        "/abs",
        "../x",
        "a\0b",
        "a b",
        "ü",
        "a\\b",
        &too_long,
    ];
    for bad in bad {
        assert!(FileName::new(bad).is_none(), "{bad:?}");
    }
}

#[test]
fn writes_ciphertext_and_public_bytes_with_mode_0600() {
    let (path, dir) = fresh_dir("write");
    save(&dir, b"ciphertext").unwrap();
    assert_eq!(fs::read(path.join(TARGET)).unwrap(), b"ciphertext");
    assert_eq!(mode(&path.join(TARGET)), 0o600);

    let version = FileName::new("VERSION").unwrap();
    let public = PublicBytes::for_test(b"1\n".to_vec());
    atomic_write(&dir, &version, Payload::Public(&public)).unwrap();
    assert_eq!(fs::read(path.join("VERSION")).unwrap(), b"1\n");
    assert_eq!(mode(&path.join("VERSION")), 0o600);

    save(&dir, b"").unwrap();
    assert_eq!(fs::read(path.join(TARGET)).unwrap(), b"");
    assert_eq!(entries(&path), ["VERSION", TARGET]);
}

// The old file, whatever its mode, is replaced by a new 0600 file.
#[test]
fn replaces_an_existing_target() {
    let (path, dir) = fresh_dir("replace");
    fs::write(path.join(TARGET), b"old content, longer than the new").unwrap();
    fs::set_permissions(path.join(TARGET), fs::Permissions::from_mode(0o644)).unwrap();
    save(&dir, b"new").unwrap();
    assert_eq!(fs::read(path.join(TARGET)).unwrap(), b"new");
    assert_eq!(mode(&path.join(TARGET)), 0o600);
    assert_eq!(entries(&path), [TARGET]);
}

// A symlink at the target name is replaced by a regular file; the file
// it pointed to, in another directory, is untouched.
#[test]
fn symlinked_target_is_replaced_not_followed() {
    let (path, dir) = fresh_dir("symlink");
    let (other, _other_fd) = fresh_dir("symlink_other");
    fs::write(other.join("victim"), b"keep").unwrap();
    symlink(other.join("victim"), path.join(TARGET)).unwrap();
    save(&dir, b"new").unwrap();
    assert_eq!(fs::read(other.join("victim")).unwrap(), b"keep");
    assert!(fs::symlink_metadata(path.join(TARGET)).unwrap().is_file());
    assert_eq!(fs::read(path.join(TARGET)).unwrap(), b"new");
}

// Acceptance: an error at any step leaves the old or the new file,
// never a mix and never a temp file. Before the rename it is the old
// one (or none, if there was none); a failed directory fsync comes
// after the commit point, so the new one is in place.
#[test]
fn every_failing_step_leaves_old_or_new_and_no_temp() {
    let steps = [
        Step::Sweep,
        Step::Open,
        Step::Write,
        Step::Fsync,
        Step::Rename,
        Step::DirFsync,
    ];
    for step in steps {
        let (path, dir) = fresh_dir(&format!("fail_{step:?}"));
        save(&dir, b"old").unwrap();
        let err = {
            let _armed = FailAt::arm(step);
            save(&dir, b"new").unwrap_err()
        };
        assert_eq!(err.step, step);
        let expected: &[u8] = if step == Step::DirFsync {
            b"new"
        } else {
            b"old"
        };
        assert_eq!(fs::read(path.join(TARGET)).unwrap(), expected, "{step:?}");
        assert_eq!(entries(&path), [TARGET], "{step:?}");

        // Without an old file, a failure before the commit leaves none.
        let (path, dir) = fresh_dir(&format!("fail_new_{step:?}"));
        {
            let _armed = FailAt::arm(step);
            save(&dir, b"new").unwrap_err();
        }
        let expected: &[&str] = if step == Step::DirFsync {
            &[TARGET]
        } else {
            &[]
        };
        assert_eq!(entries(&path), expected, "{step:?}");
    }
}

// A crash leaves its temp file behind; the next write removes it, and
// only temp files of the same name with the exact pattern.
#[test]
fn stale_temp_files_are_removed_by_the_next_write() {
    let (path, dir) = fresh_dir("stale");
    let stale = ".vault.age.tmp-0123456789abcdef";
    let keep = [
        ".VERSION.tmp-0123456789abcdef",
        ".vault.age.tmp-0123456789ABCDEF",
        ".vault.age.tmp-0123",
        ".vault.age.tmp-0123456789abcdef0",
        "notes.txt",
    ];
    for name in keep.iter().chain([&stale]) {
        fs::write(path.join(name), b"x").unwrap();
    }
    save(&dir, b"new").unwrap();
    let mut expected: Vec<&str> = keep.to_vec();
    expected.push(TARGET);
    expected.sort();
    assert_eq!(entries(&path), expected);
}

#[test]
fn temp_names_match_the_sweep_pattern() {
    let name = target();
    let a = temp_name(&name).unwrap();
    let b = temp_name(&name).unwrap();
    assert!(is_temp_of(a.to_bytes(), &name), "{a:?}");
    assert_ne!(a, b);
    let longest = FileName::new(&"a".repeat(FileName::MAX_LEN)).unwrap();
    assert_eq!(temp_name(&longest).unwrap().to_bytes().len(), 255);
}

#[test]
fn error_message_is_fixed_text() {
    let (path, dir) = fresh_dir("message");
    fs::create_dir(path.join(TARGET)).unwrap();
    let err = save(&dir, b"new").unwrap_err();
    assert_eq!(err.step, Step::Rename);
    assert_eq!(
        err.to_string(),
        format!("save failed while replacing the file ({})", err.errno)
    );
    assert_eq!(entries(&path), [TARGET]);
}

const KILL_DIR_ENV: &str = "CRYSTAL_TEST_ATOMIC_KILL_DIR";
const KILL_SIZE: usize = 1 << 20;

/// Child of `kill_9_mid_write_leaves_old_or_new`: writes all-A and
/// all-B files in a loop until killed. Does nothing when run on its own.
#[test]
#[ignore = "child process of kill_9_mid_write_leaves_old_or_new"]
fn kill_9_child_write_loop() {
    #[expect(
        clippy::disallowed_methods,
        reason = "test child: directory from parent"
    )]
    let Some(path) = std::env::var_os(KILL_DIR_ENV) else {
        return;
    };
    let dir = open_dir(Path::new(&path));
    loop {
        for byte in b"AB" {
            save(&dir, &vec![*byte; KILL_SIZE]).unwrap();
        }
    }
}

// Acceptance: kill -9 at a random moment in a write loop. The target is
// always one whole version, and the next write removes the leftover
// temp file. Runs this test binary again as the child.
#[test]
fn kill_9_mid_write_leaves_old_or_new() {
    use std::os::unix::process::ExitStatusExt;
    use std::process::{Command, Stdio};
    use std::time::Duration;

    let (path, dir) = fresh_dir("kill_9");
    let (all_a, all_b) = (vec![b'A'; KILL_SIZE], vec![b'B'; KILL_SIZE]);
    save(&dir, &all_a).unwrap();
    for round in 0..20 {
        let mut child = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "storage::vault::atomic::tests::kill_9_child_write_loop",
            ])
            .args(["--ignored", "--test-threads=1"])
            .env(KILL_DIR_ENV, &path)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        std::thread::sleep(Duration::from_millis(30 + 7 * round));
        child.kill().unwrap();
        let status = child.wait().unwrap();
        assert_eq!(status.signal(), Some(9), "child ended on its own: {status}");
        let content = fs::read(path.join(TARGET)).unwrap();
        assert!(content == all_a || content == all_b, "round {round}: mixed");
    }
    save(&dir, b"done").unwrap();
    assert_eq!(entries(&path), [TARGET]);
}
