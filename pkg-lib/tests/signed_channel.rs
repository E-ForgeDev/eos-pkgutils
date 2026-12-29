//! `pkg` against a whole package channel, served over HTTP from this process.
//!
//! Every refusal is checked together with the thing that must still work next to it: a client
//! that installs nothing would pass a list of refusals.

use std::collections::BTreeMap;
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use ed25519_dalek::{Signer, SigningKey};
use pkg::{
    backend::Error, net_backend::CurlBackend, Catalog, Library, LibraryBuilder, Package,
    PackageName, PackageState, Repository,
};
use sha2::{Digest, Sha256};

const TARGET: &str = "x86_64-unknown-redox";
const OLD: &str = "2026-08-28T18:52:01Z";
const NEW: &str = "2026-12-29T03:23:33Z";
/// Large enough to be cut in the middle.
const BIG: usize = 400_000;

struct Channel {
    dir: PathBuf,
    url: String,
    key: SigningKey,
    catalog: Catalog,
    /// Close the connection after this many bytes of an archive; 0 sends everything.
    cut_after: Arc<AtomicUsize>,
    honour_range: Arc<AtomicBool>,
    requests: Arc<AtomicUsize>,
}

fn name(s: &str) -> PackageName {
    PackageName::new(s).unwrap()
}

fn now() -> u64 {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
    now.as_secs()
}

impl Channel {
    fn new(test: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("pkg_channel_{test}.{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("www").join(TARGET)).unwrap();
        let (public, secret) = pkgar_keys::SecretKeyFile::new();
        public.save(dir.join("www/id_ed25519.pub.toml")).unwrap();
        secret.save(dir.join("secret.toml")).unwrap();

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let cut_after = Arc::new(AtomicUsize::new(0));
        let honour_range = Arc::new(AtomicBool::new(true));
        let requests = Arc::new(AtomicUsize::new(0));
        let state = (cut_after.clone(), honour_range.clone(), requests.clone());
        let www = dir.join("www");
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let _ = serve(stream.unwrap(), &www, &state.0, &state.1, &state.2);
            }
        });
        let channel = Self {
            dir,
            url,
            key: SigningKey::from_bytes(&[7; 32]),
            catalog: Catalog::default(),
            cut_after,
            honour_range,
            requests,
        };
        let public = hex::encode(channel.key.verifying_key().to_bytes());
        fs::create_dir_all(channel.root().join("etc/pkg")).unwrap();
        fs::write(
            channel.pinned_key(),
            format!("[public_keys]\ned25519 = \"{public}\"\n"),
        )
        .unwrap();
        channel
    }

    fn root(&self) -> PathBuf {
        self.dir.join("root")
    }

    fn pinned_key(&self) -> PathBuf {
        self.root().join("etc/pkg/eos-repo-sign.pub.toml")
    }

    fn file(&self, name: &str) -> PathBuf {
        self.dir.join("www").join(TARGET).join(name)
    }

    /// Build an archive holding `usr/share/<name>` and describe it in the catalog.
    fn package(&mut self, pkg: &str, content: &[u8], time: &str, depends: &[&str]) {
        self.package_with(pkg, &[pkg], content, time);
        let depends = depends.iter().map(|d| name(d)).collect();
        self.catalog.packages.get_mut(pkg).unwrap().depends = depends;
    }

    fn package_with(&mut self, pkg: &str, files: &[&str], content: &[u8], time: &str) {
        let stage = self.dir.join("stage");
        let _ = fs::remove_dir_all(&stage);
        fs::create_dir_all(stage.join("usr/share")).unwrap();
        for file in files {
            fs::write(stage.join("usr/share").join(file), content).unwrap();
        }
        let archive = self.file(&format!("{pkg}.pkgar"));
        pkgar::create(self.dir.join("secret.toml"), &archive, &stage).unwrap();

        // The header: signature (64), public key (32), then the hash of the entries.
        let bytes = fs::read(&archive).unwrap();
        let package = Package {
            name: name(pkg),
            version: "1".into(),
            target: TARGET.into(),
            blake3: hex::encode(&bytes[96..128]),
            time_identifier: time.into(),
            network_size: bytes.len() as u64,
            storage_size: content.len() as u64,
            ..Default::default()
        };
        self.catalog.packages.insert(pkg.into(), package);
    }

    fn publish(&self, serial: u64, expires: u64) {
        let catalog = toml::to_string(&self.catalog).unwrap();
        let packages: BTreeMap<String, String> = self
            .catalog
            .packages
            .iter()
            .map(|(name, p)| (name.clone(), p.blake3.clone()))
            .collect();
        let index = toml::to_string(&Repository {
            packages,
            serial,
            expires,
            catalog_sha256: hex::encode(Sha256::digest(catalog.as_bytes())),
            ..Default::default()
        })
        .unwrap();
        let signature = hex::encode(self.key.sign(index.as_bytes()).to_bytes());
        fs::write(self.file("catalog.toml"), catalog).unwrap();
        fs::write(self.file("repo.toml"), index).unwrap();
        fs::write(
            self.file("repo.toml.sig"),
            format!("[hybrid_signature]\ned25519 = \"{signature}\"\n"),
        )
        .unwrap();
    }

    fn library(&self, curl: bool) -> Result<Library, Error> {
        let mut builder = LibraryBuilder::new(self.root());
        if curl {
            builder = builder.with_net_backend(Box::new(CurlBackend));
        }
        Library::new_with_builder(builder, |r| {
            r.set_download_path(self.dir.join("download"));
            r.add_remote(&self.url, TARGET)
        })
    }

    fn install(&self, pkg: &str) -> Result<(), Error> {
        let mut library = self.library(false)?;
        library.install(vec![name(pkg)])?;
        library.apply().map(|_| ())
    }

    fn update(&self) -> Result<(), Error> {
        let mut library = self.library(false)?;
        library.update(vec![])?;
        library.apply().map(|_| ())
    }

    fn content(&self, pkg: &str) -> Option<Vec<u8>> {
        fs::read(self.root().join("usr/share").join(pkg)).ok()
    }

    fn installed(&self) -> Vec<String> {
        let state = PackageState::from_sysroot(self.root()).unwrap();
        state.installed.keys().map(|k| k.to_string()).collect()
    }
}

impl Drop for Channel {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

fn serve(
    mut stream: TcpStream,
    www: &Path,
    cut_after: &AtomicUsize,
    honour_range: &AtomicBool,
    requests: &AtomicUsize,
) -> std::io::Result<()> {
    let mut path = String::new();
    let mut start = 0;
    let mut lines = BufReader::new(stream.try_clone()?).lines();
    while let Some(line) = lines.next() {
        let line = line?.to_lowercase();
        if line.is_empty() {
            break;
        }
        if let Some(rest) = line.strip_prefix("get /") {
            path = rest.split(' ').next().unwrap_or_default().to_string();
        }
        if let Some(rest) = line.strip_prefix("range: bytes=") {
            start = rest.trim_end_matches('-').parse().unwrap();
        }
    }
    let Ok(body) = fs::read(www.join(&path)) else {
        return stream.write_all(
            b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
        );
    };
    let status = if start > 0 && honour_range.load(Ordering::SeqCst) {
        format!(
            "206 Partial Content\r\nContent-Range: bytes {start}-{}/{}",
            body.len() - 1,
            body.len()
        )
    } else {
        start = 0;
        "200 OK".to_string()
    };
    let body = &body[start..];
    let mut sent = body.len();
    if path.ends_with(".pkgar") {
        requests.fetch_add(1, Ordering::SeqCst);
        let cut = cut_after.load(Ordering::SeqCst);
        if cut > 0 {
            sent = sent.min(cut);
        }
    }
    write!(
        stream,
        "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    )?;
    stream.write_all(&body[..sent])
}

#[test]
fn installs_and_updates_from_a_signed_channel() {
    let mut c = Channel::new("ok");
    c.package("lib", b"lib 1", OLD, &[]);
    c.package("app", b"app 1", OLD, &["lib"]);
    c.publish(5, now() + 1000);
    c.install("app").unwrap();
    assert_eq!(c.installed(), ["app", "lib"]);

    c.package("app", b"app 2", NEW, &["lib"]);
    c.publish(6, now() + 1000);
    c.update().unwrap();
    assert_eq!(c.content("app").unwrap(), b"app 2");
    assert_eq!(c.content("lib").unwrap(), b"lib 1");
    // Nothing half-written stays behind.
    let heads = fs::read_dir(c.root().join(pkg::PACKAGES_HEAD_DIR)).unwrap();
    assert_eq!(heads.count(), 2);
}

#[test]
fn refuses_an_index_it_cannot_trust() {
    let mut c = Channel::new("index");
    c.package("app", b"app", OLD, &[]);

    c.publish(5, now() - 1);
    assert!(matches!(
        c.install("app"),
        Err(Error::RepoManifestExpired { .. })
    ));

    c.publish(5, now() + 1000);
    let signature = fs::read(c.file("repo.toml.sig")).unwrap();
    fs::remove_file(c.file("repo.toml.sig")).unwrap();
    assert!(matches!(c.install("app"), Err(Error::RepoManifestUnsigned)));

    c.publish(6, now() + 1000);
    fs::write(c.file("repo.toml.sig"), signature).unwrap();
    assert!(matches!(
        c.install("app"),
        Err(Error::RepoManifestSigInvalid(_))
    ));

    c.publish(6, now() + 1000);
    let key = fs::read(c.pinned_key()).unwrap();
    fs::remove_file(c.pinned_key()).unwrap();
    assert!(matches!(
        c.install("app"),
        Err(Error::RepoManifestKeyMissing(_))
    ));
    assert!(c.content("app").is_none());

    fs::write(c.pinned_key(), key).unwrap();
    c.install("app").unwrap();
    c.publish(5, now() + 1000);
    assert!(matches!(
        c.update(),
        Err(Error::RepoManifestRollback { got: 5, seen: 6 })
    ));
}

#[test]
fn refuses_a_replaced_package_and_a_replaced_catalog() {
    let mut c = Channel::new("replaced");
    c.package("app", b"good", OLD, &[]);
    c.publish(1, now() + 1000);
    let good = fs::read(c.file("app.pkgar")).unwrap();
    let catalog = fs::read(c.file("catalog.toml")).unwrap();

    // Signed with the right package key, but not what the index names.
    c.package("app", b"evil", OLD, &[]);
    assert!(matches!(
        c.install("app"),
        Err(Error::ManifestHashMismatch { .. })
    ));
    assert!(c.content("app").is_none());
    assert!(c.installed().is_empty());

    fs::write(c.file("app.pkgar"), &good).unwrap();
    fs::write(c.file("catalog.toml"), toml::to_string(&c.catalog).unwrap()).unwrap();
    assert!(matches!(
        c.install("app"),
        Err(Error::RepoCatalogMismatch { .. })
    ));

    // The right header, damaged content.
    fs::write(c.file("catalog.toml"), catalog).unwrap();
    let mut damaged = good.clone();
    *damaged.last_mut().unwrap() ^= 1;
    fs::write(c.file("app.pkgar"), damaged).unwrap();
    assert!(c.install("app").is_err());
    assert!(c.content("app").is_none());

    fs::write(c.file("app.pkgar"), good).unwrap();
    c.install("app").unwrap();
    assert_eq!(c.content("app").unwrap(), b"good");
}

#[test]
fn refuses_to_go_back_to_an_older_build() {
    let mut c = Channel::new("downgrade");
    c.package("app", b"new", NEW, &[]);
    c.publish(1, now() + 1000);
    c.install("app").unwrap();

    // A newer index, correctly signed, that lists an older build.
    c.package("app", b"old", OLD, &[]);
    c.publish(2, now() + 1000);
    assert!(matches!(c.update(), Err(Error::PackageDowngrade { .. })));
    assert_eq!(c.content("app").unwrap(), b"new");
}

/// An upgrade that is called off must leave the old version removable and upgradable.
#[test]
fn an_aborted_upgrade_keeps_the_old_version_whole() {
    let mut c = Channel::new("abort");
    c.package("app", b"one", OLD, &[]);
    c.package("zzz", b"one", OLD, &[]);
    c.publish(1, now() + 1000);
    c.install("app").unwrap();
    c.install("zzz").unwrap();
    let head = c.root().join(pkg::PACKAGES_HEAD_DIR).join("app.pkgar_head");
    let before = fs::read(&head).unwrap();

    c.package("app", b"two", NEW, &[]);
    c.package("zzz", b"two", NEW, &[]);
    c.publish(2, now() + 1000);
    let archive = fs::read(c.file("zzz.pkgar")).unwrap();
    fs::remove_file(c.file("zzz.pkgar")).unwrap();
    let mut library = c.library(false).unwrap();
    library.update(vec![]).unwrap();
    assert!(library.apply().is_err());
    library.abort().unwrap();
    assert_eq!(fs::read(&head).unwrap(), before);
    assert_eq!(c.content("app").unwrap(), b"one");

    fs::write(c.file("zzz.pkgar"), archive).unwrap();
    c.update().unwrap();
    assert_eq!(c.content("app").unwrap(), b"two");
}

#[test]
fn resumes_a_broken_download() {
    let content: Vec<u8> = (0..BIG).map(|i| (i % 251) as u8).collect();
    for (curl, honour_range) in [(false, true), (false, false), (true, true)] {
        let mut c = Channel::new(&format!("resume_{curl}_{honour_range}"));
        c.package("big", &content, OLD, &[]);
        c.publish(1, now() + 1000);
        c.honour_range.store(honour_range, Ordering::SeqCst);
        c.cut_after.store(BIG / 3, Ordering::SeqCst);
        if !honour_range {
            // Without ranges each answer starts from zero, so it has to be longer every time.
            let cut = c.cut_after.clone();
            std::thread::spawn(move || {
                std::thread::sleep(std::time::Duration::from_millis(300));
                cut.store(0, Ordering::SeqCst);
            });
        }
        let mut library = c.library(curl).unwrap();
        library.install(vec![name("big")]).unwrap();
        library.apply().unwrap();
        assert!(c.content("big").unwrap() == content, "content differs");
        assert!(c.requests.load(Ordering::SeqCst) > 1);
    }
}

#[test]
fn both_backends_report_a_missing_file_the_same_way() {
    let c = Channel::new("missing");
    for curl in [false, true] {
        let result = c.library(curl).unwrap().get_all_package_names();
        assert!(matches!(result, Err(Error::Package(_))), "{result:?}");
    }
}

/// `pkgar` compares the file on disk with the new package, which kept every old file in place.
#[test]
fn an_update_keeps_local_changes_and_removes_what_is_gone() {
    let mut c = Channel::new("local");
    c.package("app", b"one", OLD, &[]);
    c.package("conf", b"default", OLD, &[]);
    c.publish(1, now() + 1000);
    c.install("app").unwrap();
    c.install("conf").unwrap();
    let conf = c.root().join("usr/share/conf");
    fs::write(&conf, b"mine").unwrap();

    c.package("app", b"two", NEW, &[]);
    c.package("conf", b"new default", NEW, &[]);
    c.publish(2, now() + 1000);
    c.update().unwrap();
    assert_eq!(c.content("app").unwrap(), b"two");
    assert_eq!(c.content("conf").unwrap(), b"mine");

    let mut library = c.library(false).unwrap();
    library.uninstall(vec![name("app"), name("conf")]).unwrap();
    library.apply().unwrap();
    assert!(c.content("app").is_none());
    assert_eq!(c.content("conf").unwrap(), b"mine");
    assert!(c.installed().is_empty());
}

/// The new version no longer has a file, and another package brings it in the same update.
#[test]
fn a_file_that_moves_between_packages_survives() {
    let mut c = Channel::new("moves");
    c.package_with("one", &["shared", "gone"], b"1", OLD);
    c.package_with("two", &["other"], b"1", OLD);
    c.publish(1, now() + 1000);
    c.install("one").unwrap();
    c.install("two").unwrap();

    c.package_with("one", &["first"], b"2", NEW);
    c.package_with("two", &["other", "shared"], b"2", NEW);
    c.publish(2, now() + 1000);
    c.update().unwrap();
    assert_eq!(c.content("shared").unwrap(), b"2");
    assert!(c.content("gone").is_none());
}

/// Power lost after some files were renamed, before the head and the package list followed.
#[test]
fn an_interrupted_update_is_finished_by_the_next_one() {
    let mut c = Channel::new("power");
    c.package_with("app", &["a", "b"], b"1", OLD);
    c.publish(1, now() + 1000);
    c.install("app").unwrap();
    let head = c.root().join(pkg::PACKAGES_HEAD_DIR).join("app.pkgar_head");
    let (old_head, state) = (
        fs::read(&head).unwrap(),
        c.root().join(pkg::PACKAGES_TOML_PATH),
    );
    let old_state = fs::read(&state).unwrap();

    c.package_with("app", &["a", "b"], b"2", NEW);
    c.publish(2, now() + 1000);
    c.update().unwrap();
    fs::rename(&head, head.with_extension("pkgar_head.new")).unwrap();
    fs::write(&head, old_head).unwrap();
    fs::write(&state, old_state).unwrap();
    fs::write(c.root().join("usr/share/b"), b"1").unwrap();

    // A third version came out in the meantime.
    c.package_with("app", &["a", "b"], b"3", NEW);
    c.publish(3, now() + 1000);
    c.update().unwrap();
    assert_eq!(c.content("a").unwrap(), b"3");
    assert_eq!(c.content("b").unwrap(), b"3");
}
