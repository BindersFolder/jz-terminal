//! The trade keys: one folder per mode under the trade key folder, apart from the market-data key.
//! A key is read only from its own mode's folder, and only when every folder check passes.

use std::io::Write as _;
use std::path::{Path, PathBuf};

use zeroize::Zeroizing;

use crate::Mode;

pub const ID_FILE: &str = "appkey_id";
pub const PEM_FILE: &str = "moomoo_ed25519.pem";
pub const DEFAULT_DIR: &str = "moomoo-trade-key";
/// The store's mark that keeps the day the paper key's id was entered, and nothing else.
pub const PAPER_DAY_MARK: &str = "moomoo_trade_paper_key_day";
/// The store's mark of the paper key's last Test.
pub const PAPER_TEST_MARK: &str = "moomoo_trade_paper_test";
/// The store's mark that keeps the day the live key's id was entered, and nothing else.
pub const LIVE_DAY_MARK: &str = "moomoo_trade_live_key_day";
/// The store's mark of the live key's last Test.
pub const LIVE_TEST_MARK: &str = "moomoo_trade_live_test";

/// The marks of a mode's key: the day its id was entered, and its last Test.
pub fn marks(mode: Mode) -> (&'static str, &'static str) {
    match mode {
        Mode::Paper => (PAPER_DAY_MARK, PAPER_TEST_MARK),
        Mode::Live => (LIVE_DAY_MARK, LIVE_TEST_MARK),
    }
}
/// Moomoo's trade key lasts this many days; Setup warns from `KEY_WARN_DAY`.
pub const KEY_DAYS: i64 = 30;
pub const KEY_WARN_DAY: i64 = 25;

/// The trade key folder when the settings name none: ~/moomoo-trade-key; none without a home.
#[cfg(not(any(test, feature = "fake")))]
pub fn default_dir() -> Option<PathBuf> {
    let home = std::env::var_os("HOME").filter(|h| !h.is_empty())?;
    Some(PathBuf::from(home).join(DEFAULT_DIR))
}

/// A test build has no default folder: no test ever reads a real key.
#[cfg(any(test, feature = "fake"))]
pub fn default_dir() -> Option<PathBuf> {
    None
}

/// The folder of one mode's key under the trade key folder.
pub fn mode_dir(base: &Path, mode: Mode) -> PathBuf {
    base.join(mode.word())
}

fn plain_file(p: &Path) -> bool {
    std::fs::symlink_metadata(p).is_ok_and(|m| m.is_file())
}

/// Whether both of a mode's key files are there as plain files (a link is not taken), by their
/// names only: nothing is opened.
pub fn present(base: &Path, mode: Mode) -> bool {
    let d = mode_dir(base, mode);
    plain_file(&d.join(ID_FILE)) && plain_file(&d.join(PEM_FILE))
}

/// What a mode's key files look like from outside (size, time and inode changed), so a reader
/// can tell they were made again; nothing is opened. None while either is missing or linked.
pub fn stamp(base: &Path, mode: Mode) -> Option<[(u64, u64, u32, u64); 2]> {
    let d = mode_dir(base, mode);
    let one = |f: &str| {
        let m = std::fs::symlink_metadata(d.join(f)).ok()?;
        if !m.is_file() {
            return None;
        }
        let at = m
            .modified()
            .ok()?
            .duration_since(std::time::UNIX_EPOCH)
            .ok()?;
        #[cfg(unix)]
        let ino = {
            use std::os::unix::fs::MetadataExt;
            m.ino()
        };
        #[cfg(not(unix))]
        let ino = 0u64;
        Some((m.len(), at.as_secs(), at.subsec_nanos(), ino))
    };
    Some([one(ID_FILE)?, one(PEM_FILE)?])
}

/// Whether the mode's private key is there as a plain file, by its name only.
pub fn pem_present(base: &Path, mode: Mode) -> bool {
    plain_file(&mode_dir(base, mode).join(PEM_FILE))
}

/// Whether either of a mode's key files is there in any form, by its name only.
pub fn any_file(base: &Path, mode: Mode) -> bool {
    let d = mode_dir(base, mode);
    [ID_FILE, PEM_FILE]
        .iter()
        .any(|f| std::fs::symlink_metadata(d.join(f)).is_ok())
}

/// Where the trade key folder must not be: inside the project, or at, in or around the
/// market-data key's folder.
pub struct Fence<'a> {
    pub repo: &'a Path,
    pub data_key: Option<&'a Path>,
}

fn my_uid() -> Option<u32> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt as _;
        std::fs::metadata("/proc/self").ok().map(|m| m.uid())
    }
    #[cfg(not(unix))]
    {
        None
    }
}

fn shown(p: &Path) -> String {
    p.display().to_string()
}

/// A folder of the trade key: a real folder (no link), its owner's only (0700), owned by this
/// user.
pub fn folder_ok(dir: &Path) -> Result<(), String> {
    let m = std::fs::symlink_metadata(dir)
        .map_err(|e| format!("{} could not be read ({:?})", shown(dir), e.kind()))?;
    if !m.is_dir() {
        return Err(format!(
            "{} is not a folder (a link is not taken)",
            shown(dir)
        ));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt as _;
        use std::os::unix::fs::PermissionsExt as _;
        if m.permissions().mode() & 0o077 != 0 {
            return Err(format!(
                "{} must be its owner's only: no group or other permission (0700)",
                shown(dir)
            ));
        }
        if my_uid().is_none_or(|u| u != m.uid()) {
            return Err(format!("{} belongs to another user", shown(dir)));
        }
    }
    Ok(())
}

fn file_ok(p: &Path) -> Result<(), String> {
    let name = p
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_default();
    let m = std::fs::symlink_metadata(p)
        .map_err(|e| format!("{name} could not be read ({:?})", e.kind()))?;
    if !m.is_file() {
        return Err(format!("{name} is not a plain file (a link is not taken)"));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt as _;
        use std::os::unix::fs::PermissionsExt as _;
        if m.permissions().mode() & 0o077 != 0 {
            return Err(format!(
                "{name} must be its owner's only: no group or other permission (0600 or 0400)"
            ));
        }
        if my_uid().is_none_or(|u| u != m.uid()) {
            return Err(format!("{name} belongs to another user"));
        }
    }
    Ok(())
}

fn near(a: &Path, b: &Path) -> bool {
    a.starts_with(b) || b.starts_with(a)
}

/// The trade key folder, made canonical, outside the project and apart from the data key.
pub fn place_ok(base: &Path, fence: &Fence) -> Result<PathBuf, String> {
    let canon = base
        .canonicalize()
        .map_err(|e| format!("{} could not be read ({:?})", shown(base), e.kind()))?;
    fenced(&canon, base, fence)?;
    Ok(canon)
}

fn fenced(canon: &Path, base: &Path, fence: &Fence) -> Result<(), String> {
    let repo = fence
        .repo
        .canonicalize()
        .map_err(|_| "the project folder could not be read".to_string())?;
    if near(canon, &repo) {
        return Err(format!(
            "{} is inside or around the project folder: the trade key lives apart from it",
            shown(base)
        ));
    }
    if let Some(d) = fence.data_key
        && let Ok(d) = d.canonicalize()
        && near(canon, &d)
    {
        return Err(format!(
            "{} is at or around the market-data key's folder: the trade key lives apart from it",
            shown(base)
        ));
    }
    Ok(())
}

/// The checks every load and every write makes: the folder's place, then the folder and the
/// mode's folder each a real folder, 0700, this user's. Gives the mode's folder.
pub fn checked_dir(base: &Path, mode: Mode, fence: &Fence) -> Result<PathBuf, String> {
    folder_ok(base)?;
    let canon = place_ok(base, fence)?;
    folder_ok(&canon)?;
    let dir = mode_dir(&canon, mode);
    folder_ok(&dir)?;
    Ok(dir)
}

fn header_word(v: &str) -> bool {
    (1..=128).contains(&v.len())
        && v.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_-.".contains(&b))
}

/// One mode's AppKey: its id and its Ed25519 key. Neither is ever shown, logged or written.
pub struct TradeKey {
    id: Zeroizing<String>,
    key: Box<ed25519_dalek::SigningKey>,
}

impl TradeKey {
    fn load(base: &Path, mode: Mode, fence: &Fence) -> Result<Self, String> {
        if !present(base, mode) {
            return Err(format!(
                "no Moomoo {} trade key: {ID_FILE} and {PEM_FILE} go in {}",
                mode.word(),
                shown(&mode_dir(base, mode))
            ));
        }
        let dir = checked_dir(base, mode, fence)?;
        let id_path = dir.join(ID_FILE);
        let pem_path = dir.join(PEM_FILE);
        file_ok(&id_path)?;
        file_ok(&pem_path)?;
        let id = Zeroizing::new(
            std::fs::read_to_string(&id_path)
                .map_err(|e| format!("{ID_FILE} could not be read ({:?})", e.kind()))?
                .trim()
                .to_string(),
        );
        let pem = Zeroizing::new(
            std::fs::read_to_string(&pem_path)
                .map_err(|e| format!("{PEM_FILE} could not be read ({:?})", e.kind()))?,
        );
        Self::of(&id, &pem)
    }

    fn of(id: &str, pem: &str) -> Result<Self, String> {
        use ed25519_dalek::pkcs8::DecodePrivateKey as _;
        if !header_word(id) {
            return Err(format!("{ID_FILE} does not hold one key id"));
        }
        let key = ed25519_dalek::SigningKey::from_pkcs8_pem(pem.trim())
            .map_err(|_| format!("{PEM_FILE} is not an Ed25519 private key (PKCS#8 PEM)"))?;
        Ok(Self {
            id: Zeroizing::new(id.to_string()),
            key: Box::new(key),
        })
    }

    pub(crate) fn headers(
        &self,
        ts_ms: i64,
        path: &str,
        query: &str,
    ) -> Vec<(&'static str, Zeroizing<String>)> {
        moomoo::signed_headers(&self.id, &self.key, ts_ms, "GET", path, query, None)
    }

    /// Text with the key id taken out.
    pub(crate) fn scrub(&self, text: &str) -> String {
        if self.id.is_empty() {
            return text.to_string();
        }
        text.replace(self.id.as_str(), "[key]")
    }
}

impl std::fmt::Debug for TradeKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("TradeKey([hidden])")
    }
}

/// The paper account's trade key, read only from the paper folder.
#[derive(Debug)]
pub struct PaperKey(pub(crate) TradeKey);

/// The live account's trade key, read only from the live folder.
#[derive(Debug)]
pub struct LiveKey(pub(crate) TradeKey);

impl PaperKey {
    pub fn load_from(base: &Path, fence: &Fence) -> Result<Self, String> {
        TradeKey::load(base, Mode::Paper, fence).map(Self)
    }

    #[cfg(any(test, feature = "fake"))]
    pub fn of(id: &str, pem: &str) -> Result<Self, String> {
        TradeKey::of(id, pem).map(Self)
    }
}

impl LiveKey {
    pub fn load_from(base: &Path, fence: &Fence) -> Result<Self, String> {
        TradeKey::load(base, Mode::Live, fence).map(Self)
    }

    #[cfg(any(test, feature = "fake"))]
    pub fn of(id: &str, pem: &str) -> Result<Self, String> {
        TradeKey::of(id, pem).map(Self)
    }
}

/// A folder made here, 0700 from the start; one already there must pass as it is (never
/// loosened or tightened here).
fn make_or_check(dir: &Path) -> Result<(), String> {
    match std::fs::symlink_metadata(dir) {
        Ok(_) => folder_ok(dir),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            let mut b = std::fs::DirBuilder::new();
            #[cfg(unix)]
            {
                use std::os::unix::fs::DirBuilderExt as _;
                b.mode(0o700);
            }
            b.create(dir)
                .map_err(|e| format!("{} could not be made ({:?})", shown(dir), e.kind()))?;
            folder_ok(dir)
        }
        Err(e) => Err(format!("{} could not be read ({:?})", shown(dir), e.kind())),
    }
}

/// Writes `bytes` to `name` in `dir` through a new file that is 0600 from the moment it is
/// opened, then moves it into place in one step.
fn write_owner_only(dir: &Path, name: &str, bytes: &[u8]) -> Result<(), String> {
    let mut tag = [0u8; 8];
    getrandom::getrandom(&mut tag).map_err(|_| "no randomness for a file name".to_string())?;
    let tmp = dir.join(format!(
        ".{name}.new-{}",
        tag.iter().map(|b| format!("{b:02x}")).collect::<String>()
    ));
    let mut o = std::fs::OpenOptions::new();
    o.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        o.mode(0o600);
    }
    let written = o
        .open(&tmp)
        .and_then(|mut f| {
            f.write_all(bytes)?;
            f.sync_all()
        })
        .and_then(|_| std::fs::rename(&tmp, dir.join(name)));
    if let Err(e) = written {
        let _ = std::fs::remove_file(&tmp);
        return Err(format!("{name} could not be written ({:?})", e.kind()));
    }
    Ok(())
}

/// What `new` did: the public key to give Moomoo, and whether an old id was taken away.
pub struct Made {
    pub public_pem: String,
    pub old_id_removed: bool,
}

/// Makes a new Ed25519 key in the mode's folder (both folders 0700, the key 0600 from the
/// moment it is opened). A key already there is kept unless `replace`; a replaced key's id is
/// taken away with it, since the id names the old public key at Moomoo.
pub fn new_key(base: &Path, mode: Mode, fence: &Fence, replace: bool) -> Result<Made, String> {
    use ed25519_dalek::pkcs8::{EncodePrivateKey as _, EncodePublicKey as _};
    if std::fs::symlink_metadata(base).is_ok() {
        place_ok(base, fence)?;
    } else {
        let (Some(parent), Some(name)) = (base.parent(), base.file_name()) else {
            return Err("the trade key folder needs a parent folder".into());
        };
        let parent = parent
            .canonicalize()
            .map_err(|e| format!("{} could not be read ({:?})", shown(parent), e.kind()))?;
        fenced(&parent.join(name), base, fence)?;
    }
    make_or_check(base)?;
    let canon = place_ok(base, fence)?;
    let dir = mode_dir(&canon, mode);
    make_or_check(&dir)?;
    let pem_path = dir.join(PEM_FILE);
    let id_path = dir.join(ID_FILE);
    if std::fs::symlink_metadata(&pem_path).is_ok() && !replace {
        return Err(format!(
            "a {} trade key is there already: add --replace to make a new one (the old one stops working once Moomoo has the new public key); nothing was changed",
            mode.word()
        ));
    }
    let mut seed = Zeroizing::new([0u8; 32]);
    getrandom::getrandom(seed.as_mut()).map_err(|_| "no randomness for a key; nothing was made")?;
    let key = ed25519_dalek::SigningKey::from_bytes(&seed);
    let pem = key
        .to_pkcs8_pem(Default::default())
        .map_err(|_| "the key could not be written as PEM; nothing was made".to_string())?;
    let public_pem = key
        .verifying_key()
        .to_public_key_pem(Default::default())
        .map_err(|_| "the public key could not be written as PEM; nothing was made".to_string())?;
    let old_id = std::fs::symlink_metadata(&id_path).is_ok();
    if old_id {
        std::fs::remove_file(&id_path).map_err(|e| {
            format!(
                "the old {ID_FILE} could not be taken away ({:?}); nothing was made",
                e.kind()
            )
        })?;
    }
    write_owner_only(&dir, PEM_FILE, pem.as_bytes())?;
    Ok(Made {
        public_pem,
        old_id_removed: old_id,
    })
}

/// Saves the mode's AppKey id beside its key, 0600 from the moment it is opened. The key must be
/// there; an id already there is kept unless `replace`. The id is never in any answer.
pub fn save_id(
    base: &Path,
    mode: Mode,
    fence: &Fence,
    id: &str,
    replace: bool,
) -> Result<(), String> {
    if !header_word(id) {
        return Err(
            "that is not an AppKey id's shape (letters, digits, - _ . only, at most 128); nothing was saved"
                .into(),
        );
    }
    let dir = checked_dir(base, mode, fence)?;
    let pem_path = dir.join(PEM_FILE);
    if !pem_path.is_file() {
        return Err(format!(
            "no {} trade key yet: make it first with new {}; nothing was saved",
            mode.word(),
            mode.word()
        ));
    }
    file_ok(&pem_path)?;
    if std::fs::symlink_metadata(dir.join(ID_FILE)).is_ok() && !replace {
        return Err(format!(
            "a {} AppKey id is there already: add --replace to save over it; nothing was saved",
            mode.word()
        ));
    }
    let mut text = Zeroizing::new(id.to_string());
    text.push('\n');
    write_owner_only(&dir, ID_FILE, text.as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    fn mode_of(p: &Path) -> u32 {
        use std::os::unix::fs::PermissionsExt as _;
        std::fs::metadata(p).unwrap().permissions().mode() & 0o777
    }

    #[cfg(unix)]
    fn set(p: &Path, m: u32) {
        use std::os::unix::fs::PermissionsExt as _;
        std::fs::set_permissions(p, std::fs::Permissions::from_mode(m)).unwrap();
    }

    struct World {
        _t: tempfile::TempDir,
        home: PathBuf,
        repo: PathBuf,
        data: PathBuf,
    }

    fn world() -> World {
        let t = tempfile::tempdir().unwrap();
        let home = t.path().join("home");
        let repo = home.join("project");
        let data = home.join("moomoo-key");
        std::fs::create_dir_all(&repo).unwrap();
        std::fs::create_dir_all(&data).unwrap();
        World {
            home,
            repo,
            data,
            _t: t,
        }
    }

    impl World {
        fn fence(&self) -> Fence<'_> {
            Fence {
                repo: &self.repo,
                data_key: Some(&self.data),
            }
        }
        fn base(&self) -> PathBuf {
            self.home.join(DEFAULT_DIR)
        }
    }

    #[test]
    #[cfg(unix)]
    fn a_new_key_makes_owner_only_folders_and_file_and_gives_only_the_public_half() {
        let w = world();
        let made = new_key(&w.base(), Mode::Paper, &w.fence(), false).unwrap();
        assert!(made.public_pem.starts_with("-----BEGIN PUBLIC KEY-----"));
        assert!(!made.public_pem.contains("PRIVATE"));
        assert!(!made.old_id_removed);
        assert_eq!(mode_of(&w.base()), 0o700);
        assert_eq!(mode_of(&w.base().join("paper")), 0o700);
        assert_eq!(mode_of(&w.base().join("paper").join(PEM_FILE)), 0o600);
        assert!(pem_present(&w.base(), Mode::Paper));
        assert!(!present(&w.base(), Mode::Paper));
        assert!(!w.base().join("live").exists());
        let leftovers: Vec<_> = std::fs::read_dir(w.base().join("paper"))
            .unwrap()
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().contains(".new-"))
            .collect();
        assert!(leftovers.is_empty());
    }

    #[test]
    #[cfg(unix)]
    fn a_key_is_never_made_over_another_without_replace_and_a_replace_takes_the_old_id() {
        let w = world();
        let first = new_key(&w.base(), Mode::Paper, &w.fence(), false).unwrap();
        save_id(&w.base(), Mode::Paper, &w.fence(), "app-1", false).unwrap();
        let pem_before = std::fs::read(w.base().join("paper").join(PEM_FILE)).unwrap();
        let e = new_key(&w.base(), Mode::Paper, &w.fence(), false)
            .err()
            .unwrap();
        assert!(e.contains("--replace"), "{e}");
        assert_eq!(
            std::fs::read(w.base().join("paper").join(PEM_FILE)).unwrap(),
            pem_before
        );
        assert!(present(&w.base(), Mode::Paper));
        let second = new_key(&w.base(), Mode::Paper, &w.fence(), true).unwrap();
        assert!(second.old_id_removed);
        assert_ne!(first.public_pem, second.public_pem);
        assert!(!present(&w.base(), Mode::Paper));
        assert_eq!(mode_of(&w.base().join("paper").join(PEM_FILE)), 0o600);
    }

    #[test]
    #[cfg(unix)]
    fn an_id_needs_its_key_its_shape_and_replace_to_go_over_another() {
        let w = world();
        let e = save_id(&w.base(), Mode::Paper, &w.fence(), "app-1", false).unwrap_err();
        assert!(!e.contains("app-1"), "{e}");
        new_key(&w.base(), Mode::Paper, &w.fence(), false).unwrap();
        for bad in ["", "a b", "a/b", "x\ny", &"a".repeat(129)] {
            let e = save_id(&w.base(), Mode::Paper, &w.fence(), bad, false).unwrap_err();
            assert!(e.contains("shape"), "{e}");
        }
        save_id(&w.base(), Mode::Paper, &w.fence(), "app-secret-1", false).unwrap();
        let idp = w.base().join("paper").join(ID_FILE);
        assert_eq!(mode_of(&idp), 0o600);
        let e = save_id(&w.base(), Mode::Paper, &w.fence(), "app-secret-2", false).unwrap_err();
        assert!(e.contains("--replace") && !e.contains("app-secret"), "{e}");
        save_id(&w.base(), Mode::Paper, &w.fence(), "app-secret-2", true).unwrap();
        assert_eq!(std::fs::read_to_string(&idp).unwrap(), "app-secret-2\n");
        assert!(present(&w.base(), Mode::Paper));
        let k = PaperKey::load_from(&w.base(), &w.fence()).unwrap();
        assert_eq!(format!("{k:?}"), "PaperKey(TradeKey([hidden]))");
        assert_eq!(k.0.scrub("x app-secret-2 y"), "x [key] y");
    }

    #[test]
    #[cfg(unix)]
    fn each_mode_reads_only_its_own_folder() {
        let w = world();
        new_key(&w.base(), Mode::Paper, &w.fence(), false).unwrap();
        save_id(&w.base(), Mode::Paper, &w.fence(), "paper-id", false).unwrap();
        assert!(PaperKey::load_from(&w.base(), &w.fence()).is_ok());
        let e = LiveKey::load_from(&w.base(), &w.fence()).unwrap_err();
        assert!(e.contains("no Moomoo live trade key"), "{e}");
    }

    #[test]
    #[cfg(unix)]
    fn a_loose_folder_or_file_or_a_link_is_refused() {
        let w = world();
        new_key(&w.base(), Mode::Paper, &w.fence(), false).unwrap();
        save_id(&w.base(), Mode::Paper, &w.fence(), "paper-id", false).unwrap();
        let paper = w.base().join("paper");
        for (dir, m) in [(&w.base(), 0o750), (&w.base(), 0o705), (&paper, 0o755)] {
            set(dir, m);
            let e = PaperKey::load_from(&w.base(), &w.fence()).unwrap_err();
            assert!(e.contains("(0700)"), "{e}");
            let e = new_key(&w.base(), Mode::Paper, &w.fence(), true)
                .err()
                .unwrap();
            assert!(e.contains("(0700)"), "{e}");
            set(dir, 0o700);
        }
        for f in [ID_FILE, PEM_FILE] {
            set(&paper.join(f), 0o640);
            assert!(
                PaperKey::load_from(&w.base(), &w.fence())
                    .unwrap_err()
                    .contains("0600 or 0400")
            );
            set(&paper.join(f), 0o400);
            assert!(PaperKey::load_from(&w.base(), &w.fence()).is_ok());
            set(&paper.join(f), 0o600);
        }
        let other = w.home.join("elsewhere");
        std::fs::create_dir(&other).unwrap();
        set(&other, 0o700);
        let link = w.home.join("linked");
        std::os::unix::fs::symlink(&other, &link).unwrap();
        std::fs::create_dir(other.join("paper")).unwrap();
        set(&other.join("paper"), 0o700);
        std::os::unix::fs::symlink(paper.join(PEM_FILE), other.join("paper").join(PEM_FILE))
            .unwrap();
        std::fs::write(other.join("paper").join(ID_FILE), "x\n").unwrap();
        set(&other.join("paper").join(ID_FILE), 0o600);
        let e = PaperKey::load_from(&link, &w.fence()).unwrap_err();
        assert!(e.contains("link"), "{e}");
        assert!(present(&w.base(), Mode::Paper));
        assert!(stamp(&w.base(), Mode::Paper).is_some());
        assert!(
            !present(&other, Mode::Paper),
            "a linked key file is not present"
        );
        assert!(
            !pem_present(&other, Mode::Paper),
            "a linked private key is not present"
        );
        assert!(
            stamp(&other, Mode::Paper).is_none(),
            "a linked key has no valid stamp"
        );
        let before = stamp(&w.base(), Mode::Paper).unwrap();
        new_key(&w.base(), Mode::Paper, &w.fence(), true).unwrap();
        save_id(&w.base(), Mode::Paper, &w.fence(), "paper-id-2", true).unwrap();
        assert_ne!(stamp(&w.base(), Mode::Paper).unwrap(), before);
    }

    #[test]
    #[cfg(unix)]
    fn a_linked_trade_key_folder_is_refused_even_with_real_files_behind_it() {
        let w = world();
        let real = w.home.join("real-keys");
        new_key(&real, Mode::Live, &w.fence(), false).unwrap();
        save_id(&real, Mode::Live, &w.fence(), "live-id", false).unwrap();
        assert!(LiveKey::load_from(&real, &w.fence()).is_ok());
        let link = w.home.join("linked-keys");
        std::os::unix::fs::symlink(&real, &link).unwrap();
        let e = LiveKey::load_from(&link, &w.fence()).unwrap_err();
        assert!(e.contains("link"), "{e}");
        let e = save_id(&link, Mode::Live, &w.fence(), "live-id-2", true).unwrap_err();
        assert!(e.contains("link"), "{e}");
        assert!(any_file(&real, Mode::Live) && !any_file(&real, Mode::Paper));
    }

    #[test]
    #[cfg(unix)]
    fn the_folder_may_not_sit_in_the_project_or_at_the_data_key() {
        let w = world();
        for base in [
            w.repo.join(DEFAULT_DIR),
            w.repo.join("config").join(DEFAULT_DIR),
            w.data.join(DEFAULT_DIR),
        ] {
            if let Some(p) = base.parent() {
                std::fs::create_dir_all(p).unwrap();
            }
            let e = new_key(&base, Mode::Paper, &w.fence(), false)
                .err()
                .unwrap();
            assert!(e.contains("apart"), "{}: {e}", base.display());
            assert!(!base.exists(), "{}", base.display());
        }
        let e = new_key(&w.data, Mode::Paper, &w.fence(), false)
            .err()
            .unwrap();
        assert!(e.contains("market-data key"), "{e}");
        let e = new_key(&w.home, Mode::Paper, &w.fence(), false)
            .err()
            .unwrap();
        assert!(e.contains("project"), "{e}");
    }

    #[test]
    fn a_test_build_has_no_default_folder() {
        assert!(default_dir().is_none());
    }
}
