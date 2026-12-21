use std::process::Command;

fn main() {
    println!("cargo:rerun-if-env-changed=SNAKE_REV");
    let rev = std::env::var("SNAKE_REV").ok().or_else(|| {
        let out = Command::new("git").args(["rev-parse", "HEAD"]).output().ok()?;
        if !out.status.success() {
            return None;
        }
        Some(String::from_utf8_lossy(&out.stdout).trim().to_string())
    });
    let short = match rev {
        Some(v) if v.len() == 40 => v[..7].to_string(),
        Some(v) if !v.is_empty() => v,
        _ => "unknown".to_string(),
    };
    println!("cargo:rustc-env=SNAKE_REV_SHORT={short}");
}
