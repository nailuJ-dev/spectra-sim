use sha2::{Digest, Sha256};
use spectra_sim::sha256_directory;
use std::path::PathBuf;

struct Fixture(PathBuf);

impl Fixture {
    fn new(name: &str) -> Self {
        let path = std::env::temp_dir().join(format!(
            "spectra-provenance-{}-{name}",
            std::process::id()
        ));
        std::fs::create_dir(&path).unwrap();
        Self(path)
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn streamed_digest_matches_original_length_prefixed_contract() {
    let dir = Fixture::new("stream");
    let bytes = vec![0x5a_u8; 200_000];
    std::fs::write(dir.0.join("data.txt"), &bytes).unwrap();
    let mut expected = Sha256::new();
    expected.update(8_u64.to_le_bytes());
    expected.update(b"data.txt");
    expected.update((bytes.len() as u64).to_le_bytes());
    expected.update(&bytes);
    assert_eq!(
        sha256_directory(&dir.0).unwrap(),
        format!("{:x}", expected.finalize())
    );
}

#[cfg(unix)]
#[test]
fn symlink_entries_and_roots_are_rejected() {
    let dir = Fixture::new("symlinks");
    let root = dir.0.join("root");
    std::fs::create_dir(&root).unwrap();
    std::fs::write(root.join("file"), b"data").unwrap();
    std::os::unix::fs::symlink(root.join("file"), root.join("alias")).unwrap();
    assert!(sha256_directory(&root).is_err());
    let alias = dir.0.join("root-alias");
    std::os::unix::fs::symlink(&root, &alias).unwrap();
    assert!(sha256_directory(&alias).is_err());
}

#[test]
fn provenance_tree_rejects_excessive_depth() {
    let dir = Fixture::new("depth");
    let mut nested = dir.0.clone();
    for _ in 0..65 {
        nested.push("d");
    }
    std::fs::create_dir_all(nested).unwrap();
    assert!(sha256_directory(&dir.0).is_err());
}
