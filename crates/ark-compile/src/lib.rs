//! Compilador integrado de AutoRustKey (equivalente a Ahk2Exe).
//!
//! Empaqueta el texto fuente de un script en un "pie" (*footer*) que se
//! concatena al final del binario `ark.exe`. En tiempo de ejecución, `ark.exe`
//! detecta ese pie, extrae el script y lo ejecuta, de modo que el `.exe`
//! resultante es autónomo y no necesita `ark.exe` instalado en la máquina.
//!
//! El formato del pie es deliberadamente mínimo y localizable desde el **final**
//! del archivo, para no depender de ninguna librería externa (como exige el
//! proyecto: "Sin dependencias externas"):
//!
//! Version 1 stores `[script][script_len][script_crc][version][MAGIC]`.
//! Version 2 stores `[script][ui][script_len][ui_len][script_crc][ui_crc]
//! [version][MAGIC]`. Both versions are read so existing compiled scripts keep
//! working; new UI-less outputs retain the compact version-1 format.

pub const MAGIC: &[u8; 8] = b"ARKCMP1\x00";
pub const FORMAT_VERSION: u8 = 2;
/// `[parts][len u32][crc u32][3][MAGIC]`, each part with its length first: the
/// script, the `.arkui`, and the name and contents of each file.
pub const FILES_VERSION: u8 = 3;

/// Script embebido extraído de un ejecutable compilado.
pub struct Bundle {
    pub script: Vec<u8>,
    pub ui: Option<Vec<u8>>,
    /// Those of `FileInstall`: the name as written, and what it holds.
    pub files: Vec<(String, Vec<u8>)>,
}

impl Bundle {
    /// Lee el ejecutable actual (`ark.exe` compilado) y, si lleva un script
    /// embebido, lo devuelve. Devuelve `None` para un `ark.exe` normal (el
    /// intérprete sin compilar), que no lleva pie.
    pub fn from_current_exe() -> Option<Bundle> {
        let bytes = std::fs::read(std::env::current_exe().ok()?).ok()?;
        Bundle::unpack(&bytes)
    }

    /// Busca y extrae el pie embebido en `data` (el contenido de un `.exe`).
    ///
    /// Devuelve `None` si no hay `MAGIC` al final, la versión no coincide, el
    /// `script_len` se sale de rango, o el CRC32 no cuadra (script corrupto).
    pub fn unpack(data: &[u8]) -> Option<Bundle> {
        let len = data.len();
        // Version 1 footer: MAGIC(8) + version(1) + crc(4) + script_len(4).
        if len < 17 {
            return None;
        }
        let magic_start = len - 8;
        if &data[magic_start..len] != MAGIC {
            return None;
        }
        let version = data[len - 9];
        match version {
            1 => {
                let crc = read_u32_le(data, len - 13);
                let script_len = read_u32_le(data, len - 17) as usize;
                if script_len > len - 17 {
                    return None;
                }
                let script_start = len - 17 - script_len;
                let script = &data[script_start..len - 17];
                if crc32(script) != crc {
                    return None;
                }
                Some(Bundle {
                    script: script.to_vec(),
                    ui: None,
                    files: Vec::new(),
                })
            }
            2 => {
                // Version 2 stores both payload lengths and checksums immediately
                // before the version byte:
                // [script][ui][script_len][ui_len][script_crc][ui_crc][version][magic].
                if len < 25 {
                    return None;
                }
                let script_len = read_u32_le(data, len - 25) as usize;
                let ui_len = read_u32_le(data, len - 21) as usize;
                let script_crc = read_u32_le(data, len - 17);
                let ui_crc = read_u32_le(data, len - 13);
                let payload_len = script_len.checked_add(ui_len)?;
                if payload_len > len - 25 {
                    return None;
                }
                let payload_start = len - 25 - payload_len;
                let script_end = payload_start.checked_add(script_len)?;
                let script = &data[payload_start..script_end];
                let ui = &data[script_end..len - 25];
                if crc32(script) != script_crc || crc32(ui) != ui_crc {
                    return None;
                }
                Some(Bundle {
                    script: script.to_vec(),
                    ui: if ui_len == 0 { None } else { Some(ui.to_vec()) },
                    files: Vec::new(),
                })
            }
            FILES_VERSION => {
                let end = len.checked_sub(17)?;
                let all = read_u32_le(data, end) as usize;
                let payload = &data[end.checked_sub(all)?..end];
                if crc32(payload) != read_u32_le(data, end + 4) {
                    return None;
                }
                let mut rest = payload;
                let mut part = || {
                    let (size, after) = rest.split_at_checked(4)?;
                    let (part, after) = after.split_at_checked(read_u32_le(size, 0) as usize)?;
                    rest = after;
                    Some(part.to_vec())
                };
                let (script, ui) = (part()?, part()?);
                let mut files = Vec::new();
                while let Some(name) = part() {
                    files.push((String::from_utf8(name).ok()?, part()?));
                }
                Some(Bundle { script, ui: (!ui.is_empty()).then_some(ui), files })
            }
            _ => None,
        }
    }
}

/// Construye el pie a concatenar tras el binario del intérprete.
///
/// El orden pone `script_len` **junto al final** (justo antes del CRC), así
/// `unpack` puede localizar el pie desde el EOF sin conocer el prefijo: el
/// script ocupa `[0 .. script_len]` y el resto del pie está en posiciones
/// fijas respecto al final del archivo.
pub fn pack(script: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(script.len() + 4 + 4 + 1 + 8);
    out.extend_from_slice(script);
    out.extend_from_slice(&(script.len() as u32).to_le_bytes());
    out.extend_from_slice(&crc32(script).to_le_bytes());
    out.push(1);
    out.extend_from_slice(MAGIC);
    out
}

/// Builds a version-2 footer containing a script and its optional `.arkui`
/// document. `None` preserves the legacy version-1 format through [`pack`].
pub fn pack_project(script: &[u8], ui: Option<&[u8]>) -> Vec<u8> {
    let Some(ui) = ui else {
        return pack(script);
    };
    let mut out = Vec::with_capacity(script.len() + ui.len() + 25);
    out.extend_from_slice(script);
    out.extend_from_slice(ui);
    out.extend_from_slice(&(script.len() as u32).to_le_bytes());
    out.extend_from_slice(&(ui.len() as u32).to_le_bytes());
    out.extend_from_slice(&crc32(script).to_le_bytes());
    out.extend_from_slice(&crc32(ui).to_le_bytes());
    out.push(FORMAT_VERSION);
    out.extend_from_slice(MAGIC);
    out
}

/// `pack_project` with the files that `FileInstall` takes out.
pub fn pack_with_files(script: &[u8], ui: Option<&[u8]>, files: &[(String, Vec<u8>)]) -> Vec<u8> {
    if files.is_empty() {
        return pack_project(script, ui);
    }
    let mut out = Vec::new();
    let names = files.iter().flat_map(|(name, data)| [name.as_bytes(), data]);
    for part in [script, ui.unwrap_or_default()].into_iter().chain(names) {
        out.extend_from_slice(&(part.len() as u32).to_le_bytes());
        out.extend_from_slice(part);
    }
    let crc = crc32(&out);
    out.extend_from_slice(&(out.len() as u32).to_le_bytes());
    out.extend_from_slice(&crc.to_le_bytes());
    out.push(FILES_VERSION);
    out.extend_from_slice(MAGIC);
    out
}

#[inline]
fn read_u32_le(data: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([data[at], data[at + 1], data[at + 2], data[at + 3]])
}

// ---- Arquitectura del ejecutable -----------------------------------------
//
// El compilador copia un intérprete (`ark.exe`) y le pega el pie, así que la
// arquitectura del `.exe` producido **es** la del intérprete usado. Para poder
// ofrecer x64 y Win32 sin adivinar, se lee el campo `Machine` de la cabecera PE
// del binario. Sin crates: son 24 bytes de cabecera.

pub const MACHINE_I386: u16 = 0x014C;
pub const MACHINE_AMD64: u16 = 0x8664;
pub const MACHINE_ARM64: u16 = 0xAA64;

/// Arquitectura de un ejecutable Windows (campo `Machine` del PE).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PeArch {
    X86,
    X64,
    Arm64,
    Other(u16),
}

impl PeArch {
    pub fn from_machine(machine: u16) -> PeArch {
        match machine {
            MACHINE_I386 => PeArch::X86,
            MACHINE_AMD64 => PeArch::X64,
            MACHINE_ARM64 => PeArch::Arm64,
            other => PeArch::Other(other),
        }
    }

    pub fn machine(self) -> u16 {
        match self {
            PeArch::X86 => MACHINE_I386,
            PeArch::X64 => MACHINE_AMD64,
            PeArch::Arm64 => MACHINE_ARM64,
            PeArch::Other(m) => m,
        }
    }

    /// Sufijo corto para nombres de archivo (`ark-x86.exe`, `-x64-Setup`).
    pub fn slug(self) -> String {
        match self {
            PeArch::X86 => "x86".into(),
            PeArch::X64 => "x64".into(),
            PeArch::Arm64 => "arm64".into(),
            PeArch::Other(m) => format!("0x{m:04x}"),
        }
    }

    pub fn is_32_bit(self) -> bool {
        self == PeArch::X86
    }

    /// Interpreta el valor de `--arch`. Acepta los alias que la gente escribe:
    /// `x86`, `32`, `win32`, `i686`, `x64`, `64`, `x86_64`, `amd64`, `arm64`.
    pub fn parse(text: &str) -> Option<PeArch> {
        match text.trim().to_ascii_lowercase().as_str() {
            "x86" | "32" | "32-bit" | "win32" | "i686" | "x86-32" => Some(PeArch::X86),
            "x64" | "64" | "64-bit" | "x86_64" | "x86-64" | "amd64" => Some(PeArch::X64),
            "arm64" | "aarch64" => Some(PeArch::Arm64),
            _ => None,
        }
    }
}

impl std::fmt::Display for PeArch {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            PeArch::X86 => f.write_str("x86 (32 bits)"),
            PeArch::X64 => f.write_str("x64"),
            PeArch::Arm64 => f.write_str("ARM64"),
            PeArch::Other(m) => write!(f, "unknown (0x{m:04x})"),
        }
    }
}

/// Campo `Machine` del PE de `data`, o `None` si no es un PE válido.
pub fn pe_machine(data: &[u8]) -> Option<u16> {
    // MZ(2) + relleno hasta e_lfanew(0x3C) + PE\0\0(4) + Machine(2).
    if data.len() < 0x40 || &data[0..2] != b"MZ" {
        return None;
    }
    let lfanew = read_u32_le(data, 0x3C) as usize;
    let sig = lfanew.checked_add(6)?;
    if sig > data.len() || &data[lfanew..lfanew + 4] != b"PE\x00\x00" {
        return None;
    }
    Some(u16::from_le_bytes([
        data[lfanew + 4],
        data[lfanew + 5],
    ]))
}

/// Arquitectura del PE de `data`.
pub fn pe_arch(data: &[u8]) -> Option<PeArch> {
    pe_machine(data).map(PeArch::from_machine)
}

/// Arquitectura del ejecutable en `path` (`None` si no se puede leer o no es PE).
pub fn arch_of_file(path: impl AsRef<std::path::Path>) -> Option<PeArch> {
    let data = std::fs::read(path).ok()?;
    pe_arch(&data)
}


/// CRC32-IEEE 802.3 (el mismo que usa ZIP/PNG). Tabla generada una sola vez.
pub fn crc32(data: &[u8]) -> u32 {
    use std::sync::OnceLock;
    static TABLE: OnceLock<[u32; 256]> = OnceLock::new();
    let table = TABLE.get_or_init(|| {
        let mut t = [0u32; 256];
        for n in 0u32..256 {
            let mut c = n;
            for _ in 0..8 {
                c = if c & 1 != 0 {
                    0xEDB8_8320 ^ (c >> 1)
                } else {
                    c >> 1
                };
            }
            t[n as usize] = c;
        }
        t
    });
    let mut crc: u32 = 0xFFFF_FFFF;
    for &b in data {
        let idx = ((crc ^ b as u32) & 0xFF) as usize;
        crc = table[idx] ^ (crc >> 8);
    }
    crc ^ 0xFFFF_FFFF
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_packs_and_unpacks() {
        let script = b"#SingleInstance Force\nMsgBox 'hola'\n";
        let bundle = Bundle::unpack(&pack(script)).expect("debe desempaquetar el pie solo");
        assert_eq!(bundle.script, script);
        assert_eq!(bundle.ui, None);
    }

    #[test]
    fn round_trip_packs_a_script_with_its_ui_document() {
        let script = b"#ArkUI \"app.arkui\"\nMsgBox 'hola'\n";
        let ui = b"arkui 1\nwindow {\n}\n";
        let bundle = Bundle::unpack(&pack_project(script, Some(ui))).unwrap();
        assert_eq!(bundle.script, script);
        assert_eq!(bundle.ui.as_deref(), Some(ui.as_slice()));
    }

    #[test]
    fn version_two_footer_detects_corrupted_ui_payload() {
        let files = vec![("a.txt".to_string(), b"one".to_vec()), ("empty".into(), Vec::new())];
        for ui in [None, Some(&b"ui"[..])] {
            let bundle = Bundle::unpack(&pack_with_files(b"script", ui, &files)).unwrap();
            assert_eq!((&bundle.script[..], bundle.ui.as_deref(), bundle.files), (&b"script"[..], ui, files.clone()));
        }
        let mut footer = pack_project(b"script", Some(b"arkui data"));
        let last_ui_byte = footer.len() - 25 - 1;
        footer[last_ui_byte] ^= 0xFF;
        assert!(Bundle::unpack(&footer).is_none());
    }

    #[test]
    fn footer_survives_being_appended_to_a_binary() {
        // Simula el binario del intérprete delante del pie.
        let mut blob = vec![0xDE, 0xAD, 0xBE, 0xEF, 0x00, 0xFF, 0x41, 0x41];
        blob.extend_from_slice(&pack(b"x := 1"));
        let b = Bundle::unpack(&blob).expect("debe encontrar el pie tras el binario");
        assert_eq!(b.script, b"x := 1");
    }

    #[test]
    fn empty_script_round_trips() {
        let b = Bundle::unpack(&pack(b"")).expect("script vacío válido");
        assert!(b.script.is_empty());
    }

    #[test]
    fn no_magic_means_no_bundle() {
        assert!(Bundle::unpack(b"just some random text without a footer").is_none());
    }

    #[test]
    fn corrupted_crc_is_rejected() {
        let mut footer = pack(b"secret script");
        // Vuelca un byte del script (zona [4 .. len-9)).
        footer[5] ^= 0xFF;
        assert!(Bundle::unpack(&footer).is_none(), "el CRC debe fallar");
    }

    #[test]
    fn truncated_footer_is_rejected() {
        let footer = pack(b"hello world");
        assert!(Bundle::unpack(&footer[..footer.len() - 2]).is_none());
    }

    #[test]
    fn wrong_version_is_rejected() {
        let mut footer = pack(b"data");
        let last = footer.len() - 9; // posición de `version`
        footer[last] = 99;
        assert!(Bundle::unpack(&footer).is_none());
    }

    #[test]
    fn oversized_script_len_is_rejected() {
        let mut footer = pack(b"abc");
        // Fuerza un script_len imposible (mayor que el propio pie).
        let p = footer.len() - 17;
        footer[p..p + 4].copy_from_slice(&0xFFFF_FFFFu32.to_le_bytes());
        assert!(Bundle::unpack(&footer).is_none());
    }

    #[test]
    fn from_current_exe_is_none_for_uncompiled_binary() {
        // En los tests `current_exe` es el binario de prueba del crate, sin pie.
        assert!(Bundle::from_current_exe().is_none());
    }

    #[test]
    fn crc32_known_vector() {
        // "123456789" → 0xCBF4_3926 (vector de chequeo IEEE 802.3).
        assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
    }

    /// PE mínimo suficiente para leer `Machine`: MZ + e_lfanew + "PE\0\0".
    fn fake_pe(machine: u16) -> Vec<u8> {
        let mut v = vec![0u8; 0x80];
        v[0] = b'M';
        v[1] = b'Z';
        let lfanew: u32 = 0x40;
        v[0x3C..0x40].copy_from_slice(&lfanew.to_le_bytes());
        let at = lfanew as usize;
        v[at..at + 4].copy_from_slice(b"PE\x00\x00");
        v[at + 4..at + 6].copy_from_slice(&machine.to_le_bytes());
        v
    }

    #[test]
    fn pe_machine_reads_x86_and_x64() {
        assert_eq!(pe_machine(&fake_pe(MACHINE_I386)), Some(MACHINE_I386));
        assert_eq!(pe_machine(&fake_pe(MACHINE_AMD64)), Some(MACHINE_AMD64));
        assert_eq!(pe_arch(&fake_pe(MACHINE_I386)), Some(PeArch::X86));
        assert_eq!(pe_arch(&fake_pe(MACHINE_AMD64)), Some(PeArch::X64));
    }

    #[test]
    fn pe_machine_rejects_what_is_not_a_pe() {
        assert_eq!(pe_machine(b""), None);
        assert_eq!(pe_machine(b"MZ"), None);
        assert_eq!(pe_machine(&[0u8; 0x80]), None, "sin MZ");
        let mut bad_sig = fake_pe(MACHINE_AMD64);
        bad_sig[0x40] = b'X';
        assert_eq!(pe_machine(&bad_sig), None, "sin firma PE");
        let mut out_of_range = fake_pe(MACHINE_AMD64);
        out_of_range[0x3C..0x40].copy_from_slice(&0xFFFF_FFF0u32.to_le_bytes());
        assert_eq!(
            pe_machine(&out_of_range),
            None,
            "e_lfanew fuera del archivo"
        );
    }

    #[test]
    fn pe_arch_parse_accepts_the_usual_aliases() {
        for alias in ["x86", "32", "win32", "i686", "X86", " 32-bit "] {
            assert_eq!(PeArch::parse(alias), Some(PeArch::X86), "{alias}");
        }
        for alias in ["x64", "64", "x86_64", "amd64", "X64"] {
            assert_eq!(PeArch::parse(alias), Some(PeArch::X64), "{alias}");
        }
        assert_eq!(PeArch::parse("arm64"), Some(PeArch::Arm64));
        assert_eq!(PeArch::parse("mips"), None);
    }

    #[test]
    fn pe_arch_slug_and_width() {
        assert_eq!(PeArch::X86.slug(), "x86");
        assert_eq!(PeArch::X64.slug(), "x64");
        assert!(PeArch::X86.is_32_bit());
        assert!(!PeArch::X64.is_32_bit());
        assert_eq!(PeArch::Other(0x1234).slug(), "0x1234");
    }
}
