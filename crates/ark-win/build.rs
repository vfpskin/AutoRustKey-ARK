//! Suma `uia_local.rs` a `uia.rs` solo si existe en esta PC.

use std::path::Path;

const FOLDER: &str = "../../privado";
const LOCAL: &str = "../../privado/uia_local.rs";

fn main() {
    println!("cargo::rustc-check-cfg=cfg(ark_uia_local)");
    println!("cargo::rerun-if-changed=build.rs");
    // Se vigila la carpeta, por si el archivo aparece después. Si no hay carpeta,
    // nada: vigilar algo que no existe haría recompilar todo cada vez.
    if Path::new(FOLDER).exists() {
        println!("cargo::rerun-if-changed={FOLDER}");
    }
    if Path::new(LOCAL).exists() {
        println!("cargo::rustc-cfg=ark_uia_local");
    }
}
