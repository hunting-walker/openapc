use std::collections::HashSet;
use std::env;
use std::fs;
#[cfg(feature = "embedded-ui")]
use std::io::Read;
use std::io::Write;
use std::path::{Path, PathBuf};

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-env-changed=OPENAPC_FRONTEND_DIST");

    if env::var_os("CARGO_FEATURE_EMBEDDED_UI").is_none() {
        return;
    }

    let manifest_dir = PathBuf::from(
        env::var_os("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR must be set by Cargo"),
    );
    let dist_dir = env::var_os("OPENAPC_FRONTEND_DIST")
        .map(PathBuf::from)
        .unwrap_or_else(|| manifest_dir.join("frontend").join("dist"));
    println!("cargo:rerun-if-changed={}", dist_dir.display());

    let canonical_dist = fs::canonicalize(&dist_dir).unwrap_or_else(|err| {
        panic!(
            "embedded-ui feature requires a built frontend directory at {} ({err}). \
             Run `cd frontend && pnpm install --frozen-lockfile && pnpm run build` first, \
             or set OPENAPC_FRONTEND_DIST.",
            dist_dir.display()
        )
    });

    if !canonical_dist.is_dir() {
        panic!(
            "embedded-ui frontend path {} is not a directory",
            canonical_dist.display()
        );
    }
    if !canonical_dist.join("index.html").is_file() {
        panic!(
            "embedded-ui frontend directory {} is missing index.html. \
             Run `cd frontend && pnpm install --frozen-lockfile && pnpm run build` first.",
            canonical_dist.display()
        );
    }

    let mut assets = Vec::new();
    let mut visited_dirs = HashSet::new();
    collect_assets(
        &canonical_dist,
        &canonical_dist,
        &mut visited_dirs,
        &mut assets,
    );
    assets.sort_by(|left, right| left.0.cmp(&right.0));
    for window in assets.windows(2) {
        if window[0].0 == window[1].0 {
            panic!("duplicate embedded-ui asset relative path: {}", window[0].0);
        }
    }

    let out_dir = PathBuf::from(env::var_os("OUT_DIR").expect("OUT_DIR must be set by Cargo"));
    let generated_path = out_dir.join("embedded_ui_assets.rs");
    let mut output = fs::File::create(&generated_path)
        .unwrap_or_else(|err| panic!("failed to create {}: {err}", generated_path.display()));

    writeln!(
        output,
        "pub struct EmbeddedUiAsset {{\n    pub path: &'static str,\n    pub bytes: &'static [u8],\n    pub raw_len: usize,\n    pub gzipped: bool,\n    pub hash: &'static str,\n}}\n"
    )
    .expect("write embedded asset struct");
    writeln!(
        output,
        "pub static EMBEDDED_UI_ASSETS: &[EmbeddedUiAsset] = &["
    )
    .expect("write embedded asset table header");
    for (relative_path, raw_path) in assets {
        let raw_bytes = fs::read(&raw_path).unwrap_or_else(|err| {
            panic!(
                "failed to read embedded-ui asset {}: {err}",
                raw_path.display()
            )
        });
        let raw_len = raw_bytes.len();
        let hash = fnv1a_128_hex(&raw_bytes);
        let (include_path, gzipped) =
            find_smaller_gzip_sidecar(&canonical_dist, &raw_path, &raw_bytes)
                .unwrap_or((raw_path, false));

        let include_str = include_path.to_str().unwrap_or_else(|| {
            panic!(
                "embedded-ui asset path is not valid UTF-8: {}",
                include_path.display()
            )
        });
        writeln!(
            output,
            "    EmbeddedUiAsset {{ path: {relative_path:?}, bytes: include_bytes!({include_str:?}), raw_len: {raw_len}, gzipped: {gzipped}, hash: {hash:?} }},"
        )
        .expect("write embedded asset entry");
    }
    writeln!(output, "];").expect("write embedded asset table footer");
}

fn find_smaller_gzip_sidecar(
    root: &Path,
    raw_path: &Path,
    raw_bytes: &[u8],
) -> Option<(PathBuf, bool)> {
    let mut gz_os = raw_path.as_os_str().to_os_string();
    gz_os.push(".gz");
    let gz_candidate = PathBuf::from(gz_os);
    println!("cargo:rerun-if-changed={}", gz_candidate.display());
    if let Ok(meta) = fs::symlink_metadata(&gz_candidate) {
        if meta.file_type().is_symlink() {
            println!(
                "cargo:warning=ignoring symlinked gzip sidecar {}",
                gz_candidate.display()
            );
            return None;
        }
    }
    let canonical_gz = fs::canonicalize(&gz_candidate).ok()?;
    if !canonical_gz.starts_with(root) || !canonical_gz.is_file() {
        return None;
    }
    println!("cargo:rerun-if-changed={}", canonical_gz.display());
    let gz_len = fs::metadata(&canonical_gz).ok()?.len();
    if gz_len >= raw_bytes.len() as u64 {
        return None;
    }
    if verify_gzip_matches_raw(&canonical_gz, raw_bytes) {
        Some((canonical_gz, true))
    } else {
        println!(
            "cargo:warning=stale or corrupt gzip sidecar {}; embedding uncompressed asset",
            canonical_gz.display()
        );
        None
    }
}

#[cfg(feature = "embedded-ui")]
fn verify_gzip_matches_raw(gz_path: &Path, raw_bytes: &[u8]) -> bool {
    let Ok(file) = fs::File::open(gz_path) else {
        return false;
    };
    let mut decoder = flate2::read::GzDecoder::new(file).take(raw_bytes.len() as u64 + 1);
    let mut decoded = Vec::with_capacity(raw_bytes.len());
    if decoder.read_to_end(&mut decoded).is_err() {
        return false;
    }
    decoded == raw_bytes
}

#[cfg(not(feature = "embedded-ui"))]
fn verify_gzip_matches_raw(_gz_path: &Path, _raw_bytes: &[u8]) -> bool {
    false
}

fn fnv1a_128_hex(bytes: &[u8]) -> String {
    const OFFSET: u128 = 0x6c62_272e_07bb_0142_62b8_2175_6295_c58d;
    const PRIME: u128 = 0x0000_0000_0100_0000_0000_0000_0000_013b;
    let mut hash = OFFSET;
    for &byte in bytes {
        hash ^= u128::from(byte);
        hash = hash.wrapping_mul(PRIME);
    }
    format!("{hash:032x}")
}

fn collect_assets(
    root: &Path,
    current: &Path,
    visited_dirs: &mut HashSet<PathBuf>,
    out: &mut Vec<(String, PathBuf)>,
) {
    if !visited_dirs.insert(current.to_path_buf()) {
        return;
    }
    println!("cargo:rerun-if-changed={}", current.display());
    let mut entries = fs::read_dir(current)
        .unwrap_or_else(|err| panic!("failed to read {}: {err}", current.display()))
        .map(|entry| {
            entry.unwrap_or_else(|err| {
                panic!("failed to read entry in {}: {err}", current.display())
            })
        })
        .collect::<Vec<_>>();
    entries.sort_by_key(|entry| entry.file_name());

    for entry in entries {
        let path = entry.path();
        let file_type = entry
            .file_type()
            .unwrap_or_else(|err| panic!("failed to read file type {}: {err}", path.display()));
        if file_type.is_symlink() {
            panic!(
                "refusing to embed symlink inside frontend dist directory: {}",
                path.display()
            );
        }
        let canonical = fs::canonicalize(&path)
            .unwrap_or_else(|err| panic!("failed to canonicalize {}: {err}", path.display()));
        if !canonical.starts_with(root) {
            panic!(
                "refusing to embed symlink outside frontend dist directory: {}",
                path.display()
            );
        }

        if canonical.is_dir() {
            collect_assets(root, &canonical, visited_dirs, out);
        } else if canonical.is_file() {
            if matches!(
                canonical.extension().and_then(|ext| ext.to_str()),
                Some("gz" | "br")
            ) {
                continue;
            }
            println!("cargo:rerun-if-changed={}", canonical.display());
            let relative = canonical
                .strip_prefix(root)
                .expect("asset inside dist root")
                .components()
                .map(|component| component.as_os_str().to_string_lossy().into_owned())
                .collect::<Vec<_>>()
                .join("/");
            out.push((relative, canonical));
        }
    }
}
