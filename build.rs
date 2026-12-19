use std::fs;
use std::path::Path;
use std::process::Command;

fn strip_leading_v(raw: &str) -> &str {
    let trimmed = raw.trim();
    if let Some(rest) = trimmed.strip_prefix('v').or_else(|| trimmed.strip_prefix('V'))
        && rest.starts_with(|c: char| c.is_ascii_digit())
    {
        rest
    } else {
        trimmed
    }
}

fn git_output(args: &[&str]) -> Option<String> {
    let output = Command::new("git").args(args).output().ok()?;
    if !output.status.success() {
        return None;
    }
    let text = String::from_utf8(output.stdout).ok()?;
    let trimmed = text.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    }
}

fn main() {
    println!("cargo:rerun-if-env-changed=APP_VERSION");

    let git_head = Path::new(".git/HEAD");
    if git_head.exists() {
        println!("cargo:rerun-if-changed=.git/HEAD");
        if let Ok(head_contents) = fs::read_to_string(git_head)
            && let Some(ref_path) = head_contents.trim().strip_prefix("ref: ")
        {
            let full_ref = Path::new(".git").join(ref_path.trim());
            if full_ref.exists() {
                println!("cargo:rerun-if-changed={}", full_ref.display());
            }
        }
    }

    let env_version = std::env::var("APP_VERSION")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());

    let pkg_version = std::env::var("CARGO_PKG_VERSION").unwrap_or_else(|_| "0.0.0".to_string());

    let raw_version = env_version
        .or_else(|| git_output(&["describe", "--tags", "--exact-match"]))
        .unwrap_or(pkg_version);
    let app_version = strip_leading_v(&raw_version).to_string();

    let app_git_sha =
        git_output(&["rev-parse", "--short", "HEAD"]).unwrap_or_else(|| "unknown".to_string());
    let app_target = std::env::var("TARGET").unwrap_or_else(|_| "unknown".to_string());

    println!("cargo:rustc-env=APP_VERSION={app_version}");
    println!("cargo:rustc-env=APP_GIT_SHA={app_git_sha}");
    println!("cargo:rustc-env=APP_TARGET={app_target}");

    #[cfg(windows)]
    {
        let target_os = std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
        if target_os == "windows" {
            println!("cargo:rerun-if-changed=assets/icon.ico");
            println!("cargo:rerun-if-changed=assets/windows/app.rc");
            embed_resource::compile(
                "assets/windows/app.rc",
                embed_resource::ParamsIncludeDirs(["assets"]),
            )
            .manifest_required()
            .unwrap();
        }
    }
}
