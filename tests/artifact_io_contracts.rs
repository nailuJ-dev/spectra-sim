use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use spectra_sim::artifact_io::{read_regular_bounded, ArtifactDirectory, MAX_TRANSFER_BYTES};
use spectra_sim::SimError;

static SEQUENCE: AtomicU64 = AtomicU64::new(0);

struct TestDirectory(PathBuf);

impl TestDirectory {
    fn new() -> Self {
        for _ in 0..32 {
            let id = SEQUENCE.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir().join(format!(
                "spectra-artifact-test-{}-{id}",
                std::process::id()
            ));
            match fs::create_dir(&path) {
                Ok(()) => return Self(path),
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(error) => panic!("test directory: {error}"),
            }
        }
        panic!("test directory names exhausted");
    }

    fn store(&self) -> ArtifactDirectory {
        ArtifactDirectory::open(&self.0).unwrap()
    }
}

impl Drop for TestDirectory {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn rejects_nonportable_names_before_io() {
    let directory = TestDirectory::new();
    let store = directory.store();
    for name in [
        "",
        ".",
        "..",
        "../x",
        "/x",
        "a/b",
        "a\\b",
        "C:x",
        "a:b",
        "a ",
        "a.",
        ".spectra-tmp-1",
        "CON",
        "nul.txt",
        "COM1.dat",
        "LPT9",
        "é",
    ] {
        assert!(matches!(
            store.publish_new(name, b"x", 1),
            Err(SimError::InvalidArgument(_))
        ));
        assert!(matches!(
            store.read(name, 1),
            Err(SimError::InvalidArgument(_))
        ));
    }
    assert!(matches!(
        store.publish_new(&"x".repeat(129), b"x", 1),
        Err(SimError::InvalidArgument(_))
    ));
    assert_eq!(fs::read_dir(&directory.0).unwrap().count(), 0);
}

#[test]
fn exact_limits_and_empty_files_are_supported() {
    let directory = TestDirectory::new();
    let store = directory.store();
    let outcome = store.publish_new("data.bin", &[0, 255, 17], 3).unwrap();
    assert!(outcome.temporary_removed);
    assert_eq!(store.read("data.bin", 3).unwrap(), [0, 255, 17]);
    assert!(matches!(
        store.read("data.bin", 2),
        Err(SimError::DimensionLimit { max: 2, .. })
    ));
    store.publish_new("empty.json", b"", 0).unwrap();
    assert!(store.read("empty.json", 0).unwrap().is_empty());
}

#[test]
fn oversized_transfers_do_not_create_files() {
    let directory = TestDirectory::new();
    let store = directory.store();
    assert!(matches!(
        store.publish_new("data", b"abc", 2),
        Err(SimError::DimensionLimit { actual: 3, max: 2 })
    ));
    assert!(matches!(
        store.publish_new("data", b"", MAX_TRANSFER_BYTES + 1),
        Err(SimError::DimensionLimit { .. })
    ));
    assert_eq!(fs::read_dir(&directory.0).unwrap().count(), 0);
}

#[test]
fn no_overwrite_and_no_leftover_temporary_files() {
    let directory = TestDirectory::new();
    let store = directory.store();
    store.publish_new("data", b"first", 10).unwrap();
    assert!(store.publish_new("data", b"second", 10).is_err());
    assert_eq!(store.read("data", 10).unwrap(), b"first");
    assert_eq!(fs::read_dir(&directory.0).unwrap().count(), 1);
}

#[test]
fn concurrent_publishers_have_exactly_one_winner() {
    let directory = TestDirectory::new();
    let store = directory.store();
    let workers: Vec<_> = (0_u8..8)
        .map(|value| {
            let store = store.clone();
            std::thread::spawn(move || store.publish_new("shared.bin", &[value; 4096], 4096))
        })
        .collect();
    let mut successes = 0;
    for worker in workers {
        if worker.join().unwrap().is_ok() {
            successes += 1;
        }
    }
    assert_eq!(successes, 1);
    let bytes = store.read("shared.bin", 4096).unwrap();
    assert_eq!(bytes.len(), 4096);
    assert!(bytes.iter().all(|byte| *byte == bytes[0]));
    assert_eq!(fs::read_dir(&directory.0).unwrap().count(), 1);
}

#[test]
fn directories_are_not_regular_input_files() {
    let directory = TestDirectory::new();
    let store = directory.store();
    fs::create_dir(directory.0.join("nested")).unwrap();
    assert!(store.read("nested", 1).is_err());
    assert!(read_regular_bounded(&directory.0, 1).is_err());
    assert!(store.publish_new("nested", b"x", 1).is_err());
    assert_eq!(fs::read_dir(&directory.0).unwrap().count(), 1);
}

#[cfg(unix)]
#[test]
fn symlink_destination_is_never_followed_or_replaced() {
    use std::os::unix::fs::symlink;

    let directory = TestDirectory::new();
    let outside = TestDirectory::new();
    let target = outside.0.join("outside");
    fs::write(&target, b"unchanged").unwrap();
    symlink(&target, directory.0.join("link")).unwrap();
    let store = directory.store();
    assert!(store.read("link", 100).is_err());
    assert!(store.publish_new("link", b"changed", 100).is_err());
    assert_eq!(fs::read(&target).unwrap(), b"unchanged");
    assert_eq!(fs::read_dir(&directory.0).unwrap().count(), 1);
}

#[cfg(unix)]
#[test]
fn special_files_are_rejected_before_open() {
    use std::os::unix::net::UnixListener;

    let directory = TestDirectory::new();
    let path = directory.0.join("socket");
    let _listener = UnixListener::bind(&path).unwrap();
    assert!(read_regular_bounded(&path, 10).is_err());
    assert!(directory.store().read("socket", 10).is_err());
}
