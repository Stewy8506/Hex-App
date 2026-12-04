use std::path::Path;
use std::process::Command;

fn main() {
    let sha = Command::new("git")
        .args(["rev-parse", "--short", "HEAD"])
        .output()
        .ok()
        .filter(|out| out.status.success())
        .and_then(|out| String::from_utf8(out.stdout).ok())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "dev".to_string());

    println!("cargo:rustc-env=HEX_GIT_SHA={sha}");
    if let Ok(profile) = std::env::var("PROFILE") {
        println!("cargo:rustc-env=HEX_BUILD_PROFILE={profile}");
    } else {
        println!("cargo:rustc-env=HEX_BUILD_PROFILE=unknown");
    }

    let git_head = Path::new("../../.git/HEAD");
    if git_head.exists() {
        println!("cargo:rerun-if-changed={}", git_head.display());
    }
    println!("cargo:rerun-if-env-changed=PROFILE");
}
