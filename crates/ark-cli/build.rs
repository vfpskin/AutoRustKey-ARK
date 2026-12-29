//! Stamps the binary with the commit and the build date, so `ark --version`
//! answers the only question that matters when a bug is reported: **which
//! source produced this .exe**. Without it, an installed build and a repo can
//! drift apart silently (that is exactly what a portability report mistook for
//! "the source tree is outdated").
//!
//! No external crates: `git` is invoked as a subprocess and the local time
//! comes from `GetLocalTime`.

use std::path::PathBuf;
use std::process::Command;
use std::time::UNIX_EPOCH;

#[repr(C)]
struct WinSystemTime {
    year: u16,
    month: u16,
    day_of_week: u16,
    day: u16,
    hour: u16,
    minute: u16,
    second: u16,
    milliseconds: u16,
}

extern "system" {
    fn GetLocalTime(out: *mut WinSystemTime);
}

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    // A new commit or a dirty tree must retrigger the build.
    println!("cargo:rerun-if-changed=../../.git/HEAD");
    println!("cargo:rerun-if-changed=../../.git/index");

    // Icono + ficha de version del .exe (ark.rc -> imgs/ico/AutoRustKey.ico).
    compile_resources();

    let commit = git(&["rev-parse", "--short", "HEAD"]).unwrap_or_else(|| "no-git".to_string());
    let dirty = Command::new("git")
        .args(["status", "--porcelain"])
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .output()
        .map(|o| !o.stdout.is_empty())
        .unwrap_or(false);
    let commit = if dirty { format!("{commit}+") } else { commit };
    println!("cargo:rustc-env=ARK_COMMIT={commit}");

    let mut st = WinSystemTime {
        year: 0,
        month: 0,
        day_of_week: 0,
        day: 0,
        hour: 0,
        minute: 0,
        second: 0,
        milliseconds: 0,
    };
    let stamp = unsafe {
        GetLocalTime(&mut st);
        format!(
            "{:04}-{:02}-{:02} {:02}:{:02}",
            st.year, st.month, st.day, st.hour, st.minute
        )
    };
    // Fall back to the epoch if the FFI call ever fails to fill the struct.
    let stamp = if st.year >= 2000 {
        stamp
    } else {
        let secs = std::time::SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        format!("epoch+{secs}s")
    };
    println!("cargo:rustc-env=ARK_BUILD_DATE={stamp}");
}

fn git(args: &[&str]) -> Option<String> {
    let out = Command::new("git")
        .args(args)
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if text.is_empty() {
        None
    } else {
        Some(text)
    }
}

/// Compila `ark.rc` (icono oficial + ficha de version) y se lo pasa al enlazador.
///
/// Sin crates: se usa el `rc.exe` del Windows SDK, igual que un proyecto de C.
/// Si no está instalado, el `.exe` se compila **sin** icono y sale un aviso: un
/// binario sin icono sigue siendo utilizable, pero es un fallo visible, así que
/// se avisa en voz alta en vez de callarse.
///
/// Nota: `cargo:rustc-link-arg` no entrecomilla la ruta, así que el árbol de
/// compilación no puede vivir en una ruta con espacios (el `OUT_DIR` de este
/// proyecto no los tiene).
fn compile_resources() {
    // Script calls nest on the Rust stack: with the 1 MB of Windows a function
    // could not call itself 200 times. This reserves addresses, not memory; a
    // 32-bit program has fewer to spare.
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        let mb = if std::env::var("CARGO_CFG_TARGET_POINTER_WIDTH").as_deref() == Ok("32") { 16 } else { 64 };
        println!("cargo:rustc-link-arg-bins=/STACK:{}", mb * 1024 * 1024);
    }
    let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let rc_file = manifest.join("ark.rc");
    println!("cargo:rerun-if-changed=ark.rc");
    println!("cargo:rerun-if-changed=ark.manifest");
    println!("cargo:rerun-if-changed=../../imgs/ico/AutoRustKey.ico");
    if !rc_file.is_file() {
        println!("cargo:warning=ark.rc does not exist: the .exe is built without an icon");
        return;
    }
    let Some(rc) = find_rc() else {
        println!(
            "cargo:warning=rc.exe not found (Windows SDK): the .exe is built WITHOUT an icon or version resource"
        );
        return;
    };
    let out_dir = PathBuf::from(std::env::var("OUT_DIR").unwrap_or_default());
    let res = out_dir.join("ark.res");
    let result = Command::new(&rc)
        .arg("/nologo")
        .arg("/fo")
        .arg(&res)
        .arg(&rc_file)
        // Las rutas del .rc son relativas a `crates\ark-cli`.
        .current_dir(&manifest)
        .status();
    match result {
        Ok(status) if status.success() && res.is_file() => {
            println!("cargo:rustc-link-arg={}", res.display());
        }
        Ok(status) => println!("cargo:warning=rc.exe exited with {status}: the .exe is built without an icon"),
        Err(e) => println!("cargo:warning=could not run rc.exe ({e}): the .exe is built without an icon"),
    }
}

/// Busca `rc.exe`: primero en el `PATH`, luego en `Windows Kits\10\bin`, de la
/// version mas nueva a la mas vieja.
///
/// `rc.exe` es una herramienta de **host**: la variante `x86` produce recursos
/// igual de validos para un binario de 32 o de 64 bits. Aun asi se prefiere la
/// del target y despues `x64` y `x86`, para no fallar en una imagen del SDK que
/// solo traiga una de las dos.
fn find_rc() -> Option<PathBuf> {
    if let Ok(out) = Command::new("where").arg("rc.exe").output() {
        if out.status.success() {
            let text = String::from_utf8_lossy(&out.stdout);
            if let Some(first) = text.lines().next() {
                let path = PathBuf::from(first.trim());
                if path.is_file() {
                    return Some(path);
                }
            }
        }
    }
    let target = std::env::var("CARGO_CFG_TARGET_ARCH").unwrap_or_default();
    let preferred = match target.as_str() {
        "x86" => "x86",
        "aarch64" => "arm64",
        _ => "x64",
    };
    let subdirs = [preferred, "x64", "x86"];
    let mut kits: Vec<PathBuf> = Vec::new();
    for var in ["ProgramFiles(x86)", "ProgramFiles"] {
        if let Ok(base) = std::env::var(var) {
            kits.push(
                PathBuf::from(base)
                    .join("Windows Kits")
                    .join("10")
                    .join("bin"),
            );
        }
    }
    let mut best: Option<(Vec<u32>, PathBuf)> = None;
    for kit in kits {
        let Ok(entries) = std::fs::read_dir(&kit) else {
            continue;
        };
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            // Solo los directorios con forma de version (10.0.19041.0).
            let version: Vec<u32> = name.split('.').filter_map(|p| p.parse().ok()).collect();
            if version.len() != 4 {
                continue;
            }
            let exe = subdirs
                .iter()
                .map(|sub| entry.path().join(sub).join("rc.exe"))
                .find(|p| p.is_file());
            let Some(exe) = exe else {
                continue;
            };
            if best.as_ref().map_or(true, |(v, _)| version > *v) {
                best = Some((version, exe));
            }
        }
    }
    best.map(|(_, exe)| exe)
}
