use std::fs;
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-env-changed=CELLD_BUILD_COMMIT");
    println!("cargo:rerun-if-env-changed=GITHUB_SHA");
    println!("cargo:rerun-if-changed=litestream-release.env");
    track_git_head();

    let source = std::env::var("CELLD_BUILD_COMMIT")
        .or_else(|_| std::env::var("GITHUB_SHA"))
        .ok()
        .or_else(git_commit)
        .unwrap_or_else(|| "unknown".to_string());
    if source != "unknown" && !valid_commit(&source) {
        panic!("CELLD_BUILD_COMMIT/GITHUB_SHA must be a full lowercase hexadecimal commit");
    }
    println!("cargo:rustc-env=CELLD_BUILD_COMMIT={source}");

    let release =
        fs::read_to_string("litestream-release.env").expect("read the pinned Litestream release");
    let version = release_value(&release, "LITESTREAM_VERSION")
        .expect("LITESTREAM_VERSION in litestream-release.env");
    let commit = release_value(&release, "LITESTREAM_SHA")
        .expect("LITESTREAM_SHA in litestream-release.env");
    if !version.starts_with('v') || !valid_commit(commit) {
        panic!("invalid pinned Litestream release");
    }
    println!("cargo:rustc-env=CELLD_LITESTREAM_VERSION={version}");
    println!("cargo:rustc-env=CELLD_LITESTREAM_COMMIT={commit}");
}

fn track_git_head() {
    let mut names = vec!["HEAD".to_string()];
    if let Ok(output) = Command::new("git").args(["symbolic-ref", "HEAD"]).output() {
        if output.status.success() {
            names.push(String::from_utf8_lossy(&output.stdout).trim().to_string());
        }
    }
    for name in names {
        let Ok(output) = Command::new("git")
            .args(["rev-parse", "--git-path", &name])
            .output()
        else {
            continue;
        };
        if output.status.success() {
            println!(
                "cargo:rerun-if-changed={}",
                String::from_utf8_lossy(&output.stdout).trim()
            );
        }
    }
}

fn git_commit() -> Option<String> {
    let output = Command::new("git")
        .args(["rev-parse", "HEAD"])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    Some(String::from_utf8(output.stdout).ok()?.trim().to_string())
}

fn release_value<'a>(release: &'a str, name: &str) -> Option<&'a str> {
    release
        .lines()
        .find_map(|line| line.strip_prefix(name)?.strip_prefix('='))
}

fn valid_commit(value: &str) -> bool {
    matches!(value.len(), 40 | 64)
        && value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}
