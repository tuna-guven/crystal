//! Tests of `unlock` (`super`), in a file of their own so
//! the code file stays short (step AR10).

use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};

use zeroize::Zeroizing;

use super::*;
use crate::notes::model::VaultId;
use crate::startup::init;

fn pass(s: &str) -> Passphrase {
    Passphrase::new(Zeroizing::new(s.as_bytes().to_vec())).unwrap()
}

fn name(s: &str) -> VaultName {
    VaultName::new(s.into()).unwrap()
}

fn set_mode(p: &Path, mode: u32) {
    fs::set_permissions(p, fs::Permissions::from_mode(mode)).unwrap();
}

/// A private HOME with Crystal's data and state directories; vaults
/// are made by `crystal init`'s own code, with passphrase "pw".
struct World {
    home: PathBuf,
    data: DataDir,
    state: StateDir,
}

impl World {
    fn new(test: &str) -> Self {
        let home = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("target/unit-unlock")
            .join(test);
        let _ = fs::remove_dir_all(&home);
        fs::create_dir_all(&home).unwrap();
        set_mode(&home, 0o700);
        let data = DataDir::create(Some(home.as_os_str())).unwrap();
        let state = StateDir::open_or_create(Some(home.as_os_str())).unwrap();
        Self { home, data, state }
    }

    /// `crystal init NAME`: the vault in ~/.crystal/NAME.
    fn init(&self, n: &str) -> PathBuf {
        self.init_with(n, &pass("pw"))
    }

    /// `crystal init NAME`, sealed with `pw`.
    fn init_with(&self, n: &str, pw: &Passphrase) -> PathBuf {
        let plan = init::plan(&self.data, &name(n)).unwrap();
        init::create(plan, &name(n), pw, &self.data, &self.state).unwrap();
        self.home.join(".crystal").join(n)
    }

    fn vault_id(&self, n: &str) -> VaultId {
        pin::load(self.state.fd(), &name(n)).unwrap().unwrap()
    }

    fn unlock(&self, n: &str, pw: &str) -> Result<Unlocked, UnlockError> {
        let dir = open_vault_dir(&self.data, &name(n))?;
        unlock(&dir, &name(n), pass(pw), &self.state)
    }

    /// Unlocking `n` with "pw" is refused; the message names no path
    /// and no vault.
    fn refused(&self, n: &str) -> UnlockError {
        let Err(e) = self.unlock(n, "pw") else {
            panic!("{n} unlocked")
        };
        let text = e.to_string();
        assert!(!text.contains(self.home.to_str().unwrap()), "{text}");
        assert!(!text.contains(n), "{text}");
        e
    }
}

// The whole chain: path, identity, vault, pin, counter. `crystal init`
// pins the vault and records its counter, so its own device knows it;
// a device without them pins it and reports first use once.
#[test]
fn unlocks_and_tracks_first_use() {
    let world = World::new("ok");
    world.init("diary");
    let unlocked = world.unlock("diary", "pw").unwrap();
    assert_eq!(
        (unlocked.pinned, unlocked.seen),
        (Pinned::Known, Seen::Known)
    );
    assert!(unlocked.contents.vault_id == world.vault_id("diary"));
    assert!(unlocked.contents.notes.is_empty());

    let id = world.vault_id("diary");
    let state = world.home.join(".local/state/crystal");
    fs::remove_file(state.join("diary.pin")).unwrap();
    fs::remove_file(state.join(format!("{}.gen", id.hex()))).unwrap();
    let first = world.unlock("diary", "pw").unwrap();
    assert_eq!((first.pinned, first.seen), (Pinned::New, Seen::FirstUse));
    let again = world.unlock("diary", "pw").unwrap();
    assert_eq!((again.pinned, again.seen), (Pinned::Known, Seen::Known));
    assert!(world.vault_id("diary") == id);
}

#[test]
fn refuses_wrong_passphrase_and_unknown_name() {
    let world = World::new("wrong_pass");
    world.init("diary");
    let Err(e) = world.unlock("diary", "not-pw") else {
        panic!("unlocked")
    };
    assert_eq!(e, UnlockError::Identity(CryptoError::WrongPassphrase));
    assert!(e.to_string().contains("does not open with this passphrase"));
    assert_eq!(
        world.refused("work"),
        UnlockError::Path(OpenVaultError::NoSuchVault)
    );
}

// decision 0097: a generated passphrase opens as shown and typed another
// way; a wrong one is still refused.
#[test]
fn a_generated_passphrase_opens_however_it_is_typed() {
    let world = World::new("code");
    let shown = "orbit velvet cable plunge mixed sugar vacant rookie glove tunnel";
    world.init_with("diary", &pass(shown));
    for typed in [
        shown,
        "ORBIT-VELVET-CABLE-PLUNGE-MIXED-SUGAR-VACANT-ROOKIE-GLOVE-TUNNEL",
        " orbit velvet-cable plunge mixed sugar vacant rookie glove tunnel ",
    ] {
        assert!(world.unlock("diary", typed).is_ok(), "{typed}");
    }
    assert_eq!(
        world
            .unlock(
                "diary",
                "orbit velvet cable plunge mixed sugar vacant rookie glove zoo"
            )
            .err(),
        Some(UnlockError::Identity(CryptoError::WrongPassphrase))
    );
}

// A passphrase chosen by hand that happens to read as generated words
// (with hyphens) opens as typed, after the generated form fails.
#[test]
fn a_hand_chosen_passphrase_that_reads_as_a_code_opens() {
    let world = World::new("old");
    let chosen = "orbit-velvet-cable-plunge-mixed-sugar-vacant-rookie-glove-tunnel";
    world.init_with("diary", &pass(chosen));
    assert!(world.unlock("diary", chosen).is_ok());
    assert_eq!(
        world
            .unlock(
                "diary",
                "orbit velvet cable plunge mixed sugar vacant rookie glove tunnel"
            )
            .err(),
        Some(UnlockError::Identity(CryptoError::WrongPassphrase))
    );
}

// passwd's check before the new passphrase is shown: the right one,
// typed any way, passes; a wrong one is refused as unlock refuses it.
#[test]
fn check_passphrase_before_passwd() {
    let world = World::new("check");
    world.init_with(
        "diary",
        &pass("orbit velvet cable plunge mixed sugar vacant rookie glove tunnel"),
    );
    let dir = open_vault_dir(&world.data, &name("diary")).unwrap();
    assert_eq!(
        check_passphrase(
            &dir,
            &pass("Orbit Velvet Cable Plunge Mixed Sugar Vacant Rookie Glove Tunnel")
        ),
        Ok(())
    );
    assert_eq!(
        check_passphrase(&dir, &pass("pw")),
        Err(UnlockError::Identity(CryptoError::WrongPassphrase))
    );
}

#[test]
fn refuses_identity_that_is_not_a_key() {
    let world = World::new("identity_not_a_key");
    let vault = world.init("diary");
    let junk = crypto::encrypt_to_passphrase(b"not a key", &pass("pw")).unwrap();
    fs::write(vault.join(IDENTITY_FILE), junk.as_bytes()).unwrap();
    assert_eq!(
        world.refused("diary"),
        UnlockError::Identity(CryptoError::NotAVaultKey)
    );
}

// identity.age from another vault under the same passphrase: it opens,
// but vault.age is not encrypted to it.
#[test]
fn refuses_identity_of_another_vault() {
    let world = World::new("identity_swapped");
    let diary = world.init("diary");
    let other = world.init("other");
    fs::copy(other.join(IDENTITY_FILE), diary.join(IDENTITY_FILE)).unwrap();
    let e = world.refused("diary");
    assert!(matches!(e, UnlockError::Vault(_)), "{e:?}");
    assert!(e.to_string().starts_with("vault.age: "), "{e}");
}

#[test]
fn refuses_missing_files() {
    let world = World::new("missing_files");
    let vault = world.init("diary");
    fs::remove_file(vault.join(VAULT_FILE)).unwrap();
    assert_eq!(world.refused("diary"), UnlockError::MissingFile(VAULT_FILE));
    fs::remove_file(vault.join(IDENTITY_FILE)).unwrap();
    assert_eq!(
        world.refused("diary"),
        UnlockError::MissingFile(IDENTITY_FILE)
    );
}

#[test]
fn refuses_oversized_identity() {
    let world = World::new("identity_too_large");
    let vault = world.init("diary");
    fs::write(vault.join(IDENTITY_FILE), vec![b'x'; MAX_IDENTITY_FILE + 1]).unwrap();
    assert_eq!(world.refused("diary"), UnlockError::TooLarge(IDENTITY_FILE));
    // At the limit it is read, and refused only as not decrypting.
    fs::write(vault.join(IDENTITY_FILE), vec![b'x'; MAX_IDENTITY_FILE]).unwrap();
    assert!(matches!(world.refused("diary"), UnlockError::Identity(_)));
}

// Both key and vault swapped in from another vault (same passphrase):
// everything decrypts, only the pin tells.
#[test]
fn refuses_swapped_vault() {
    let world = World::new("swapped");
    let diary = world.init("diary");
    let other = world.init("other");
    for file in [IDENTITY_FILE, VAULT_FILE] {
        fs::copy(other.join(file), diary.join(file)).unwrap();
    }
    assert_eq!(world.refused("diary"), UnlockError::Pin(PinError::Mismatch));
}

// An older vault opens with `older` set and the counter unchanged;
// accepting it lowers the counter, and the next unlock is plain.
#[test]
fn older_vault_waits_for_restore() {
    let world = World::new("older");
    world.init("diary");
    let id = world.vault_id("diary");
    generation::store(world.state.fd(), Counter::Vault(id), 99).unwrap();
    let unlocked = world.unlock("diary", "pw").unwrap();
    let older = unlocked.older.unwrap();
    assert_eq!(
        older,
        Older {
            seen: 1,
            stored: 99
        }
    );
    assert_eq!(
        generation::load(world.state.fd(), Counter::Vault(id)),
        Ok(Some(99))
    );
    let prompt = restore_prompt(older);
    assert!(prompt.contains("generation 1, last seen 99") && !prompt.contains("diary"));
    accept_restore(&world.state, id, older).unwrap();
    assert_eq!(
        generation::load(world.state.fd(), Counter::Vault(id)),
        Ok(Some(1))
    );
    assert_eq!(world.unlock("diary", "pw").unwrap().older, None);
}

#[test]
fn refuses_corrupt_counter() {
    let world = World::new("counter");
    world.init("diary");
    let id = world.vault_id("diary");
    let file = world
        .home
        .join(".local/state/crystal")
        .join(format!("{}.gen", id.hex()));
    fs::write(&file, b"nine\n").unwrap();
    assert_eq!(
        world.refused("diary"),
        UnlockError::Generation(GenError::Corrupt { what: "vault" })
    );
}

// Syncthing's conflict copies of vault.age are refused; other names,
// including near misses, are not mistaken for one.
#[test]
fn sync_conflict_names() {
    let world = World::new("sync_conflict");
    let vault = world.init("diary");
    for harmless in [
        "vault.sync-conflict-20261106-120000-ABCDEFG.age.tmp",
        "notes.sync-conflict-20261106-120000-ABCDEFG.age",
        "vault.age.sync-conflict-20261106-120000-ABCDEFG",
        "vault.sync-conflict",
    ] {
        fs::write(vault.join(harmless), b"").unwrap();
        assert!(world.unlock("diary", "pw").is_ok(), "{harmless}");
        fs::remove_file(vault.join(harmless)).unwrap();
    }
    for conflict in [
        "vault.sync-conflict-20261106-120000-ABCDEFG.age",
        "vault.sync-conflict-.age",
    ] {
        fs::write(vault.join(conflict), b"").unwrap();
        assert_eq!(
            world.refused("diary"),
            UnlockError::SyncConflict,
            "{conflict}"
        );
        fs::remove_file(vault.join(conflict)).unwrap();
    }
}

// The vault directory itself: a symlink, a loose mode or a missing
// VERSION are refused before identity.age is read.
#[test]
fn refuses_unsafe_vault_directories() {
    let world = World::new("unsafe_dir");
    let vault = world.init("diary");
    let data = world.home.join(".crystal");
    symlink(&vault, data.join("alias")).unwrap();
    assert_eq!(
        world.refused("alias"),
        UnlockError::Path(OpenVaultError::NotARealDirectory)
    );
    set_mode(&vault, 0o750);
    assert_eq!(
        world.refused("diary"),
        UnlockError::Path(OpenVaultError::BadMode(0o750))
    );
    set_mode(&vault, 0o700);
    fs::remove_file(vault.join("VERSION")).unwrap();
    assert!(matches!(
        world.refused("diary"),
        UnlockError::Path(OpenVaultError::Version(_))
    ));
}
