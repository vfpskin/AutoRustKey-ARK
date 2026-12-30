//! Directivas de tiempo de carga de AHK v2.
//!
//! `#Include` / `#IncludeAgain`, `#Requires` y `#SingleInstance` no son
//! sentencias: AHK las resuelve **antes** de parsear, expandiendo el texto de
//! los ficheros incluidos en el punto exacto de la directiva. Hacerlo aquí (y
//! no en el runtime) permite que `--check`, el parser y los tests unitarios
//! vean exactamente el mismo código.
//!
//! Las demás directivas (`#HotIf`, `#If*`, `#Warn`, `#SuspendExempt`) se dejan
//! pasar tal cual: las consume `ark-cli` como `Item::Directive`.

use std::collections::HashSet;
use std::path::{Component, Path, PathBuf};

/// Límite de anidamiento de `#Include`. Un ciclo se detecta antes por `stack`,
/// pero esto evita explosiones exponenciales con grafos grandes.
const MAX_DEPTH: usize = 32;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SingleInstanceMode {
    /// Sin directiva (o `#SingleInstance Off`): no se controla nada.
    Off,
    /// Comportamiento por defecto de AHK v2: la nueva instancia se cierra.
    Ignore,
    /// Cierra la instancia anterior y continúa.
    Force,
    /// Sin diálogo modal en línea de comandos: avisa y se cierra como `Ignore`.
    Prompt,
}

impl Default for SingleInstanceMode {
    fn default() -> Self {
        Self::Off
    }
}

#[derive(Debug, Clone)]
pub struct Preprocessed {
    /// Fuente con los includes expandidos y las directivas consumidas
    /// convertidas en comentarios (para no perder la numeración de línea).
    pub source: String,
    /// Script principal + todos los ficheros incluidos, en orden de expansión.
    pub files: Vec<PathBuf>,
    /// Texto de cada `#Requires` encontrado.
    pub requires: Vec<(String, usize)>,
    /// Última directiva `#SingleInstance` del conjunto de ficheros.
    pub single_instance: SingleInstanceMode,
    /// The file (of `files`) and its line that each line of `source` comes from.
    pub origins: Vec<(usize, usize)>,
}

type Origins = (Vec<PathBuf>, Vec<(usize, usize)>);
static ORIGINS: std::sync::RwLock<Option<Origins>> = std::sync::RwLock::new(None);

impl Preprocessed {
    /// Makes [`origin`] answer for the lines of this script.
    pub fn remember_origins(&self) {
        *ORIGINS.write().unwrap_or_else(|p| p.into_inner()) = Some((self.files.clone(), self.origins.clone()));
    }
}

/// The file and the line of it that a line of the expanded source comes from.
/// The file is `None` in the main script.
pub fn origin(line: usize) -> (Option<String>, usize) {
    let known = ORIGINS.read().unwrap_or_else(|p| p.into_inner());
    let at = known.as_ref().and_then(|(files, lines)| {
        let (file, line) = *lines.get(line.checked_sub(1)?)?;
        Some(((file > 0).then(|| files[file].to_string_lossy().into_owned()), line))
    });
    at.unwrap_or((None, line))
}

/// Ruta absoluta **sin** `Path::canonicalize()`.
///
/// `canonicalize()` devuelve `\\?\C:\...` en Windows, y ese prefijo no lo
/// aceptan todas las APIs que consumen rutas escritas por un script (ya causo
/// un `SQLITE_CANTOPEN` con `A_ScriptDir`). Aqui solo
/// se necesita una forma comparable del path, asi que basta con resolver
/// `.` y `..` lexicamente.
fn normalize_path(path: &Path) -> PathBuf {
    let absolute = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()
            .unwrap_or_default()
            .join(path)
    };
    let mut out = PathBuf::new();
    for part in absolute.components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

/// Clave para detectar inclusiones repetidas y ciclos. En Windows las rutas
/// no distinguen mayusculas, asi que se compara la forma normalizada en
/// minusculas; con `PathBuf` a secas `Lib\A.ark` y `lib\a.ark` parecen dos
/// ficheros distintos.
fn path_key(path: &Path) -> String {
    normalize_path(path).to_string_lossy().to_ascii_lowercase()
}

/// Why a script does not load, and where.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoadError {
    pub file: PathBuf,
    pub line: usize,
    /// `Message`, or `Message\n  Specifically: text`.
    pub message: String,
}

impl std::fmt::Display for LoadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} ({}) : ==> {}", self.file.display(), self.line, self.message)
    }
}

/// Resuelve las directivas de carga de `source`, que pertenece a `script_path`.
pub fn preprocess(source: &str, script_path: &Path) -> Result<Preprocessed, LoadError> {
    let root = normalize_path(script_path);
    let mut out = Preprocessed {
        source: String::new(),
        files: vec![root.clone()],
        requires: Vec::new(),
        single_instance: SingleInstanceMode::Prompt,
        origins: Vec::new(),
    };
    let mut stack = vec![path_key(&root)];
    let mut seen = HashSet::new();
    seen.insert(path_key(&root));
    expand(source, &root, &root, &mut stack, &mut seen, &mut out)?;
    Ok(out)
}

/// Devuelve el resto de la línea si empieza por `word` como palabra completa.
fn keyword<'a>(line: &'a str, word: &str) -> Option<&'a str> {
    let t = line.trim_start();
    let lower = t.to_ascii_lowercase();
    if !lower.starts_with(word) {
        return None;
    }
    let rest = &t[word.len()..];
    if rest.chars().next().map_or(true, |c| c.is_whitespace()) {
        Some(rest.trim())
    } else {
        None
    }
}

fn expand(
    source: &str,
    current: &Path,
    root: &Path,
    stack: &mut Vec<String>,
    seen: &mut HashSet<String>,
    out: &mut Preprocessed,
) -> Result<(), LoadError> {
    if stack.len() > MAX_DEPTH {
        return Err(LoadError { file: current.into(), line: 1, message: format!("#Include nesting deeper than {MAX_DEPTH} files") });
    }
    let file = out.files.len() - 1;
    // A file saved as UTF-8 with BOM: its first line can be a directive too.
    let source = source.trim_start_matches('\u{feff}');
    for (index, raw) in source.lines().enumerate() {
        let line = raw.trim_end_matches('\r');
        let line_no = index + 1;
        let t = line.trim_start();
        // Whatever this line includes goes before it.
        if keyword(t, "#includeagain").is_none() && keyword(t, "#include").is_none() {
            out.origins.push((file, line_no));
        }

        if let Some(rest) = keyword(t, "#includeagain") {
            include(rest, true, current, root, stack, seen, out, line_no)?;
            out.origins.push((file, line_no));
            out.source.push_str("; ARK #IncludeAgain ");
            out.source.push_str(rest);
            out.source.push('\n');
            continue;
        }
        if let Some(rest) = keyword(t, "#include") {
            include(rest, false, current, root, stack, seen, out, line_no)?;
            out.origins.push((file, line_no));
            out.source.push_str("; ARK #Include ");
            out.source.push_str(rest);
            out.source.push('\n');
            continue;
        }
        if let Some(rest) = keyword(t, "#requires") {
            out.requires.push((rest.to_string(), out.origins.len()));
            out.source.push_str("; ARK #Requires ");
            out.source.push_str(rest);
            out.source.push('\n');
            continue;
        }
        if let Some(rest) = keyword(t, "#singleinstance") {
            out.single_instance = parse_single_instance(rest).ok_or_else(|| LoadError {
                file: current.into(),
                line: line_no,
                message: format!("Parameter #1 invalid.\n  Specifically: {}", t.trim_end()),
            })?;
            out.source.push_str("; ARK #SingleInstance ");
            out.source.push_str(rest);
            out.source.push('\n');
            continue;
        }
        out.source.push_str(line);
        out.source.push('\n');
    }
    Ok(())
}

fn parse_single_instance(rest: &str) -> Option<SingleInstanceMode> {
    let word = rest.split(" ;").next().unwrap_or("").trim().to_ascii_lowercase();
    Some(match word.as_str() {
        "ignore" => SingleInstanceMode::Ignore,
        "" | "force" => SingleInstanceMode::Force,
        "prompt" => SingleInstanceMode::Prompt,
        "off" => SingleInstanceMode::Off,
        _ => return None,
    })
}

fn include(
    rest: &str,
    again: bool,
    current: &Path,
    root: &Path,
    stack: &mut Vec<String>,
    seen: &mut HashSet<String>,
    out: &mut Preprocessed,
    line_no: usize,
) -> Result<(), LoadError> {
    let wrong = |message: String| LoadError { file: current.into(), line: line_no, message };
    // AHK v2 allows a comment after the name: `#Include x.ark ; note`.
    let comment = rest.char_indices().find(|&(i, c)| c == ';' && rest[..i].ends_with([' ', '\t']));
    let mut spec = rest[..comment.map_or(rest.len(), |(i, _)| i)].trim();
    let mut optional = false;
    if spec.len() >= 2 && spec[..2].eq_ignore_ascii_case("*i") {
        optional = true;
        spec = spec[2..].trim_start();
    }
    let library = spec.starts_with('<') && spec.ends_with('>');
    let raw_target = spec
        .trim_matches(|c| c == '"' || c == '\'' || c == '<' || c == '>')
        .trim();
    if raw_target.is_empty() {
        return Err(wrong(format!("Parameter #1 required\n  Specifically: #Include{}", if again { "Again" } else { "" })));
    }
    let target = expand_vars(raw_target, current, root);
    let Some(path) = resolve(&target, library, current, root) else {
        if optional {
            return Ok(());
        }
        return Err(wrong(format!("#Include file \"{target}\" cannot be opened.")));
    };
    // `#Include` incluye cada fichero una sola vez; `#IncludeAgain` lo repite.
    let key = path_key(&path);
    if !again && seen.contains(&key) {
        return Ok(());
    }
    if stack.contains(&key) {
        return Err(wrong(format!("recursive #Include of {}", path.display())));
    }
    seen.insert(key.clone());
    let text = std::fs::read_to_string(&path).map_err(|e| wrong(format!("#Include file \"{target}\" cannot be opened. {e}")))?;
    let text = crate::strip_block_comments(text.trim_start_matches('\u{feff}')).map_err(|e| LoadError { file: path.clone(), line: 1, message: e.to_string() })?;
    out.files.push(path.clone());
    stack.push(key);
    let result = expand(&text, &path, root, stack, seen, out);
    stack.pop();
    result
}

/// Sustituye `%A_ScriptDir%`, `%A_LineFile%`, `%A_WorkingDir%`,
/// `%A_ScriptName%` y variables de entorno `%NOMBRE%`.
fn expand_vars(target: &str, current: &Path, root: &Path) -> String {
    let script_dir = root
        .parent()
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or_default();
    let cwd = std::env::current_dir()
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or_default();
    let script_name = root
        .file_name()
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or_default();

    let mut out = String::with_capacity(target.len());
    let mut rest = target;
    while let Some(start) = rest.find('%') {
        out.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        let Some(end) = after.find('%') else {
            out.push_str(&rest[start..]);
            return out;
        };
        let name = &after[..end];
        let value = match name.to_ascii_lowercase().as_str() {
            "a_scriptdir" => Some(script_dir.clone()),
            "a_linefile" => Some(current.to_string_lossy().to_string()),
            "a_scriptfullpath" => Some(root.to_string_lossy().to_string()),
            "a_workingdir" => Some(cwd.clone()),
            "a_scriptname" => Some(script_name.clone()),
            _ => std::env::var(name).ok(),
        };
        out.push_str(value.as_deref().unwrap_or(&format!("%{name}%")));
        rest = &after[end + 1..];
    }
    out.push_str(rest);
    out
}

/// Busca el fichero: ruta absoluta, relativa al fichero que incluye, al
/// directorio de trabajo y a las carpetas `Lib` de AHK v2. Se prueban también
/// las extensiones `.ark` y `.ahk`.
fn resolve(target: &str, library: bool, current: &Path, root: &Path) -> Option<PathBuf> {
    let p = Path::new(target);
    let mut candidates: Vec<PathBuf> = Vec::new();
    if p.is_absolute() {
        candidates.push(p.to_path_buf());
    } else if library {
        if let Some(d) = root.parent() {
            candidates.push(d.join("Lib").join(target));
        }
        if let Ok(home) = std::env::var("USERPROFILE") {
            candidates.push(
                Path::new(&home)
                    .join("Documents")
                    .join("AutoHotkey")
                    .join("Lib")
                    .join(target),
            );
        }
        if let Ok(exe) = std::env::current_exe() {
            if let Some(d) = exe.parent() {
                candidates.push(d.join("Lib").join(target));
            }
        }
    } else {
        if let Some(d) = current.parent() {
            candidates.push(d.join(target));
        }
        if let Ok(cwd) = std::env::current_dir() {
            candidates.push(cwd.join(target));
        }
        if let Some(d) = root.parent() {
            candidates.push(d.join("Lib").join(target));
        }
    }
    for candidate in candidates {
        for ext in ["", ".ark", ".ahk"] {
            let with_ext = if ext.is_empty() {
                candidate.clone()
            } else {
                PathBuf::from(format!("{}{}", candidate.display(), ext))
            };
            if with_ext.is_file() {
                return Some(normalize_path(&with_ext));
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sandbox(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "ark_include_{}_{}",
            name,
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn include_expands_the_file_in_place_and_dedupes() {
        let dir = sandbox("basico");
        let main = dir.join("main.ark");
        let lib = dir.join("lib.ark");
        std::fs::write(&lib, "LIBFUNC() {\n    return 42\n}\n").unwrap();
        std::fs::write(
            &main,
            "#Include lib.ark\n#Include lib.ark\nx := LIBFUNC()\n",
        )
        .unwrap();
        let pre = preprocess(&std::fs::read_to_string(&main).unwrap(), &main).unwrap();
        assert_eq!(pre.files.len(), 2);
        assert_eq!(pre.source.matches("LIBFUNC() {").count(), 1);
        assert!(pre.source.contains("x := LIBFUNC()"));
        assert!(pre.source.contains("; ARK #Include lib.ark"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Notepad saves "UTF-8 with BOM": the first line is a directive all the same.
    #[test]
    fn include_on_the_first_line_after_a_bom() {
        let dir = sandbox("bom");
        std::fs::write(dir.join("a.ark"), "A() {\n}\n").unwrap();
        let out = preprocess("\u{feff}#Include a.ark\nx := 1\n", &dir.join("main.ark")).unwrap();
        assert_eq!(out.files.len(), 2);
        assert!(out.source.contains("A() {"));
    }

    #[test]
    fn include_again_repeats_the_file() {
        let dir = sandbox("again");
        let main = dir.join("main.ark");
        let lib = dir.join("lib.ark");
        std::fs::write(&lib, "y := 1\n").unwrap();
        std::fs::write(
            &main,
            "#Include lib.ark ; note\n#IncludeAgain \"lib.ark\" ; note\n#IncludeAgain lib\n",
        )
        .unwrap();
        let pre = preprocess(&std::fs::read_to_string(&main).unwrap(), &main).unwrap();
        assert_eq!(pre.source.matches("y := 1").count(), 3);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn nested_include_resolves_relative_to_the_including_file() {
        let dir = sandbox("anidado");
        let sub = dir.join("sub");
        std::fs::create_dir_all(&sub).unwrap();
        let main = dir.join("main.ark");
        std::fs::write(sub.join("hoja.ark"), "hoja := 1\n").unwrap();
        std::fs::write(sub.join("rama.ark"), "#Include hoja.ark\nrama := 2\n").unwrap();
        std::fs::write(&main, "#Include sub/rama.ark\n").unwrap();
        let pre = preprocess(&std::fs::read_to_string(&main).unwrap(), &main).unwrap();
        assert_eq!(pre.files.len(), 3);
        assert!(pre.source.contains("hoja := 1"));
        assert!(pre.source.contains("rama := 2"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn recursive_include_is_rejected() {
        let dir = sandbox("ciclo");
        let main = dir.join("main.ark");
        std::fs::write(&main, "#IncludeAgain main.ark\n").unwrap();
        let err = preprocess(&std::fs::read_to_string(&main).unwrap(), &main).unwrap_err();
        assert!(err.message.contains("ecursive"), "{}", err.message);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn optional_include_ignores_a_missing_file() {
        let dir = sandbox("opcional");
        let main = dir.join("main.ark");
        std::fs::write(&main, "#Include *i no-existe.ark\nz := 3\n").unwrap();
        let pre = preprocess(&std::fs::read_to_string(&main).unwrap(), &main).unwrap();
        assert!(pre.source.contains("z := 3"));
        let err = preprocess("#Include no-existe.ark\n", &main).unwrap_err();
        assert_eq!(err.message, "#Include file \"no-existe.ark\" cannot be opened.");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn requires_and_single_instance_are_collected_as_metadata() {
        let dir = sandbox("directivas");
        let main = dir.join("main.ark");
        std::fs::write(
            &main,
            "#Requires AutoHotkey v2.0\n#SingleInstance Force\na := 1\n#HotIf WinActive(\"x\")\n",
        )
        .unwrap();
        let pre = preprocess(&std::fs::read_to_string(&main).unwrap(), &main).unwrap();
        assert_eq!(pre.requires, vec![("AutoHotkey v2.0".to_string(), 1)]);
        assert_eq!(pre.single_instance, SingleInstanceMode::Force);
        assert!(pre.source.contains("#HotIf WinActive(\"x\")"));
        // La directiva se CONSUME pero su linea se conserva como comentario
        // para no perder la numeracion de linea del fichero incluido. Lo que
        // no debe quedar es una linea ejecutable que empiece por `#Requires`.
        assert!(pre
            .source
            .lines()
            .all(|l| !l.trim_start().starts_with("#Requires")));
        assert!(pre.source.contains("; ARK #Requires AutoHotkey v2.0"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn percent_variables_expand_in_includes() {
        let dir = sandbox("vars");
        let main = dir.join("main.ark");
        std::fs::write(dir.join("extra.ark"), "w := 9\n").unwrap();
        std::fs::write(&main, "#Include %A_ScriptDir%\\extra.ark\n").unwrap();
        let pre = preprocess(&std::fs::read_to_string(&main).unwrap(), &main).unwrap();
        assert!(pre.source.contains("w := 9"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// `Path::canonicalize()` mete `\\?\` en Windows y ese prefijo rompe las
    /// rutas que un script construye con `%A_ScriptDir%` (SQLITE_CANTOPEN).
    #[test]
    fn paths_never_carry_the_windows_extended_prefix() {
        let dir = sandbox("prefijo");
        let main = dir.join("main.ark");
        std::fs::write(&main, "#Include no-existe.ark\n").unwrap();
        let err = preprocess(&std::fs::read_to_string(&main).unwrap(), &main).unwrap_err();
        assert!(!err.message.contains(r"\\?\"), "canonicalize() metio el prefijo: {}", err.message);
        let pre = preprocess("x := 1\n", &main).unwrap();
        assert!(!pre.files[0].to_string_lossy().contains(r"\\?\"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn include_dedupe_ignores_case() {
        let dir = sandbox("mayusculas");
        let main = dir.join("main.ark");
        std::fs::write(dir.join("Lib.ark"), "k := 1\n").unwrap();
        std::fs::write(&main, "#Include Lib.ark\n#Include lib.ark\n").unwrap();
        let pre = preprocess(&std::fs::read_to_string(&main).unwrap(), &main).unwrap();
        if cfg!(windows) {
            assert_eq!(pre.source.matches("k := 1").count(), 1);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
