use std::path::PathBuf;

pub fn fixture(path: &str) -> Vec<u8> {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("fixtures");
    std::fs::read(root.join(path)).unwrap_or_else(|error| {
        panic!("read fixture {path}: {error}");
    })
}
