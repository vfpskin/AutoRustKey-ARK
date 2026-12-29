//! Volumen maestro y silencio del dispositivo de salida por defecto, con Core
//! Audio (`IAudioEndpointVolume`): Windows 7 en adelante, sin crates externos.
//! Lo usan `SoundGetVolume`, `SoundSetVolume`, `SoundGetMute` y `SoundSetMute`.

use crate::com::{check, method, release, start_com, CoCreateInstance, ComError, Guid, Ptr};
use std::ptr::null_mut;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::{channel, Receiver};

const CLSID_MM_DEVICE_ENUMERATOR: Guid =
    Guid(0xbcde0395, 0xe52f, 0x467c, [0x8e, 0x3d, 0xc4, 0x57, 0x92, 0x91, 0x69, 0x2e]);
const IID_MM_DEVICE_ENUMERATOR: Guid =
    Guid(0xa95664d2, 0x9614, 0x4f35, [0xa7, 0x46, 0xde, 0x8d, 0xb6, 0x36, 0x17, 0xe6]);
const IID_AUDIO_ENDPOINT_VOLUME: Guid =
    Guid(0x5cdf2c82, 0x841e, 0x4546, [0x97, 0x22, 0x0c, 0xf7, 0x40, 0x78, 0x22, 0x9a]);
#[link(name = "winmm")]
extern "system" {
    fn mciSendStringW(command: *const u16, answer: *mut u16, len: u32, callback: crate::HWND) -> u32;
}

#[link(name = "ole32")]
extern "system" {
    fn CoTaskMemFree(p: Ptr);
}

/// Raised by every `play`: the sound before it stops.
static PLAYING: AtomicU32 = AtomicU32::new(0);

/// Plays a file (`SoundPlay`). `Ok`: a channel that closes when it ends;
/// `Err`: it cannot be played. The device belongs to the thread that opened
/// it, so each sound has its own.
pub fn play(file: &str) -> Result<Receiver<()>, ()> {
    let turn = PLAYING.fetch_add(1, Ordering::SeqCst) + 1;
    let (opened, wait_open) = channel();
    let (_playing, done) = channel::<()>();
    let file = file.to_string();
    std::thread::spawn(move || {
        let _playing = _playing;
        let send = |command: String| -> Result<String, u32> {
            let mut answer = [0u16; 64];
            match unsafe { mciSendStringW(crate::wide(&command).as_ptr(), answer.as_mut_ptr(), 64, null_mut()) } {
                0 => Ok(crate::from_utf16(&answer).trim_end_matches('\0').to_string()),
                e => Err(e),
            }
        };
        let name = format!("ark_sound_{turn}");
        let started = send(format!("open \"{file}\" alias {name}")).and_then(|_| send(format!("play {name}")));
        let _ = opened.send(started.is_ok());
        if started.is_ok() {
            while PLAYING.load(Ordering::SeqCst) == turn && send(format!("status {name} mode")).is_ok_and(|m| m == "playing") {
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
        }
        let _ = send(format!("close {name}"));
    });
    if wait_open.recv() == Ok(true) { Ok(done) } else { Err(()) }
}

const CLSCTX_ALL: u32 = 23;
const E_RENDER: i32 = 0;
const E_CAPTURE: i32 = 1;
const E_ALL: i32 = 2;
const E_CONSOLE: i32 = 0;
/// DEVICE_STATE_ACTIVE | DEVICE_STATE_UNPLUGGED
const PRESENT: u32 = 1 | 8;
const IID_MM_ENDPOINT: Guid = Guid(0x1be09788, 0x6894, 0x4089, [0x85, 0x86, 0x9a, 0x2a, 0x6c, 0x26, 0x5a, 0xc5]);
const IID_DEVICE_TOPOLOGY: Guid = Guid(0x2a07407e, 0x6497, 0x4a18, [0x97, 0x87, 0x32, 0xf7, 0x9b, 0xd0, 0xd9, 0x8f]);
const IID_PART: Guid = Guid(0xae2de0e4, 0x5bca, 0x4f2d, [0xaa, 0x46, 0x5d, 0x13, 0xf8, 0xfd, 0xb3, 0xa9]);
const IID_AUDIO_VOLUME_LEVEL: Guid = Guid(0x7fb7b48f, 0x531d, 0x44a2, [0xbc, 0xb3, 0x5a, 0xd5, 0xa1, 0x34, 0xb3, 0xdc]);
const IID_AUDIO_MUTE: Guid = Guid(0xdf45aeea, 0xb74a, 0x4b6b, [0xaf, 0xad, 0x23, 0x66, 0xb6, 0xaa, 0x01, 0x2e]);

/// Puntero COM que se libera al soltarlo.
struct Com(Ptr);

impl Drop for Com {
    fn drop(&mut self) {
        unsafe { release(self.0) };
    }
}

/// Calls the method `$at` of a COM pointer.
macro_rules! com {
    ($p:expr, $at:expr, $($t:ty: $a:expr),*) => {{
        let f: unsafe extern "system" fn(Ptr, $($t),*) -> i32 = std::mem::transmute(method($p.0, $at));
        check(f($p.0, $($a),*))
    }};
}

macro_rules! com_get {
    ($p:expr, $at:expr, $($t:ty: $a:expr),*) => {{
        let mut out = null_mut();
        com!($p, $at, $($t: $a,)* *mut Ptr: &mut out).map(|_| Com(out))
    }};
}

/// What stops a sound function, with AHK's words.
#[derive(Debug)]
pub enum SoundError {
    Device,
    Component,
    /// The component has no volume or no mute.
    Control,
    Com(ComError),
}

impl From<ComError> for SoundError {
    fn from(e: ComError) -> Self {
        SoundError::Com(e)
    }
}

/// `Name`, `3` or `Name:3`: the text and which of those that match.
fn search(what: &str) -> (&str, usize) {
    let (name, number) = match what.rsplit_once(':') {
        Some((name, n)) => (name, n),
        None if what.trim().parse::<i64>().is_ok() => ("", what),
        None => return (what, 1),
    };
    (name, number.trim().parse().unwrap_or(0))
}

unsafe fn device_name(device: &Com) -> Option<String> {
    const FRIENDLY_NAME: (Guid, u32) =
        (Guid(0xa45c254e, 0xdf1c, 0x4efd, [0x80, 0x20, 0x67, 0xd1, 0x46, 0xa8, 0x50, 0xe0]), 14);
    let store = com_get!(device, 4, u32: 0).ok()?;
    let mut value = [0u64; 3]; // PROPVARIANT, here VT_LPWSTR.
    com!(store, 5, *const (Guid, u32): &FRIENDLY_NAME, *mut u64: value.as_mut_ptr()).ok()?;
    let text = value[1] as usize as *mut u16;
    if text.is_null() {
        return None;
    }
    Some(taken(text))
}

/// Text that COM allocated: it is freed here.
unsafe fn taken(text: *mut u16) -> String {
    let len = (0..).take_while(|i| *text.add(*i) != 0).count();
    let out = crate::from_utf16(std::slice::from_raw_parts(text, len));
    CoTaskMemFree(text.cast());
    out
}

/// The device of the `Device` parameter; "": the default speakers.
unsafe fn device(which: &str) -> Result<Com, SoundError> {
    start_com();
    let mut p = null_mut();
    check(CoCreateInstance(&CLSID_MM_DEVICE_ENUMERATOR, null_mut(), CLSCTX_ALL, &IID_MM_DEVICE_ENUMERATOR, &mut p))?;
    let all = Com(p);
    if which.is_empty() {
        return com_get!(all, 4, i32: E_RENDER, i32: E_CONSOLE).map_err(|_| SoundError::Device);
    }
    let (name, mut left) = search(which);
    let list = com_get!(all, 3, i32: E_ALL, u32: PRESENT)?;
    let mut count = 0u32;
    com!(list, 3, *mut u32: &mut count)?;
    for i in 0..count {
        let one = com_get!(list, 4, u32: i)?;
        if name.is_empty() || device_name(&one).is_some_and(|n| n.to_lowercase().starts_with(&name.to_lowercase())) {
            left = left.wrapping_sub(1);
            if left == 0 {
                return Ok(one);
            }
        }
    }
    Err(SoundError::Device)
}

unsafe fn activate(device: &Com, id: &Guid) -> Result<Com, ComError> {
    com_get!(device, 3, *const Guid: id, u32: CLSCTX_ALL, Ptr: null_mut())
}

struct Search<'a> {
    name: &'a str,
    left: usize,
    capture: bool,
    want: Option<&'a Guid>,
    part: Option<Com>,
    control: Option<Com>,
    /// The nodes nearer the device belong to other components too.
    shared: bool,
}

/// Goes from the device to the connector that is the component; on the way
/// back takes the first control of the kind that is wanted.
unsafe fn find_part(root: &Com, s: &mut Search) -> bool {
    let Ok(parts) = com_get!(root, if s.capture { 11 } else { 10 },) else { return false };
    let mut count = 0u32;
    let _ = com!(parts, 3, *mut u32: &mut count);
    for i in 0..count {
        let Ok(part) = com_get!(parts, 4, u32: i) else { continue };
        let mut kind = 0i32;
        if com!(part, 6, *mut i32: &mut kind).is_err() {
            continue;
        }
        if kind == 0 {
            // A connector: only one with a path of its own.
            if count == 1 && (s.name.is_empty() || part_name(&part).is_some_and(|n| n.to_lowercase() == s.name.to_lowercase())) {
                s.left = s.left.wrapping_sub(1);
                if s.left == 0 {
                    s.part = Some(part);
                    return true;
                }
            }
        } else if find_part(&part, s) {
            if let (None, false, Some(id)) = (&s.control, s.shared, s.want) {
                s.control = com_get!(part, 13, u32: CLSCTX_ALL, *const Guid: id).ok();
                s.shared = count > 1;
            }
            return true;
        }
    }
    false
}

unsafe fn part_name(part: &Com) -> Option<String> {
    let mut text: *mut u16 = null_mut();
    com!(part, 3, *mut *mut u16: &mut text).ok()?;
    (!text.is_null()).then(|| taken(text))
}

unsafe fn component(device: &Com, which: &str, want: Option<&Guid>) -> Result<(Com, Option<Com>), SoundError> {
    let (name, left) = search(which);
    let mut found = Search { name, left, capture: false, want, part: None, control: None, shared: false };
    let mut flow = E_RENDER;
    let mut end = null_mut();
    if query(device.0, &IID_MM_ENDPOINT, &mut end) == 0 {
        let end = Com(end);
        com!(end, 3, *mut i32: &mut flow)?;
    }
    found.capture = flow == E_CAPTURE;
    let topology = activate(device, &IID_DEVICE_TOPOLOGY)?;
    let root = (|| -> Result<Com, ComError> {
        let connector = com_get!(topology, 4, u32: 0)?;
        let other = com_get!(connector, 8,)?;
        let mut part = null_mut();
        check(query(other.0, &IID_PART, &mut part))?;
        Ok(Com(part))
    })();
    if root.is_ok_and(|root| find_part(&root, &mut found)) {
        if let Some(part) = found.part {
            return Ok((part, found.control));
        }
    }
    Err(SoundError::Component)
}

unsafe fn query(p: Ptr, id: &Guid, out: *mut Ptr) -> i32 {
    let f: unsafe extern "system" fn(Ptr, *const Guid, *mut Ptr) -> i32 = std::mem::transmute(method(p, 0));
    f(p, id, out)
}

/// `SoundGetName`.
pub fn name(comp: &str, dev: &str) -> Result<String, SoundError> {
    unsafe {
        let device = device(dev)?;
        let name = if comp.is_empty() { device_name(&device) } else { part_name(&component(&device, comp, None)?.0) };
        Ok(name.unwrap_or_default())
    }
}

/// `SoundGetInterface`: a pointer that the caller releases, or 0.
pub fn interface(id: &Guid, comp: &str, dev: &str) -> Result<usize, SoundError> {
    unsafe {
        let device = device(dev)?;
        let found = if comp.is_empty() { activate(&device, id).ok() } else { component(&device, comp, Some(id))?.1 };
        Ok(found.map_or(0, |p| std::mem::ManuallyDrop::new(p).0 as usize))
    }
}

/// The levels of a component by channel: now, the lowest and the range, all as
/// a part of the whole.
unsafe fn levels(volume: &Com) -> Result<Vec<[f32; 3]>, ComError> {
    let mut count = 0u32;
    com!(volume, 3, *mut u32: &mut count)?;
    (0..count)
        .map(|i| {
            let (mut now, mut min, mut max, mut step) = (0f32, 0f32, 0f32, 0f32);
            com!(volume, 5, u32: i, *mut f32: &mut now)?;
            com!(volume, 4, u32: i, *mut f32: &mut min, *mut f32: &mut max, *mut f32: &mut step)?;
            let part = |db: f32| 10f32.powf(db / 20.0);
            let (min, range) = (part(min), part(max) - part(min));
            Ok([(part(now) - min) / range, min, range])
        })
        .collect()
}

/// `SoundGetVolume`, 0 to 100, and `SoundSetVolume` with `change`: the percent
/// and whether it is added to the one there is.
pub fn volume(comp: &str, dev: &str, change: Option<(f64, bool)>) -> Result<f64, SoundError> {
    unsafe {
        let device = device(dev)?;
        let wanted = |now: f32| {
            change.map(|(n, add)| ((n / 100.0) as f32 + if add { now } else { 0.0 }).clamp(0.0, 1.0))
        };
        if comp.is_empty() {
            let v = activate(&device, &IID_AUDIO_ENDPOINT_VOLUME)?;
            let mut now = 0f32;
            com!(v, 9, *mut f32: &mut now)?;
            if let Some(level) = wanted(now) {
                com!(v, 7, f32: level, *const Guid: std::ptr::null())?;
            }
            return Ok(f64::from(now * 100.0));
        }
        let v = component(&device, comp, Some(&IID_AUDIO_VOLUME_LEVEL))?.1.ok_or(SoundError::Control)?;
        let levels = levels(&v)?;
        // Windows shows the highest one as that of the whole.
        let now = levels.iter().map(|l| l[0]).fold(0f32, f32::max);
        if let Some(level) = wanted(now) {
            let new: Vec<f32> = levels
                .iter()
                .map(|[one, min, range]| 20.0 * (min + level * if now > 0.0 { one / now } else { 1.0 } * range).log10())
                .collect();
            com!(v, 8, *const f32: new.as_ptr(), u32: new.len() as u32, *const Guid: std::ptr::null())?;
        }
        Ok(f64::from(now * 100.0))
    }
}

/// `SoundGetMute`; with `change`, `SoundSetMute`: `None` in it is the other one.
pub fn mute(comp: &str, dev: &str, change: Option<Option<bool>>) -> Result<bool, SoundError> {
    unsafe {
        let device = device(dev)?;
        let (m, get, set) = if comp.is_empty() {
            (activate(&device, &IID_AUDIO_ENDPOINT_VOLUME)?, 15, 14)
        } else {
            (component(&device, comp, Some(&IID_AUDIO_MUTE))?.1.ok_or(SoundError::Control)?, 4, 3)
        };
        let mut now = 0i32;
        com!(m, get, *mut i32: &mut now)?;
        if let Some(new) = change {
            com!(m, set, i32: new.unwrap_or(now == 0) as i32, *const Guid: std::ptr::null())?;
        }
        Ok(now != 0)
    }
}

#[link(name = "winmm")]
extern "system" {
    fn midiOutOpen(out: *mut Ptr, device: u32, callback: usize, instance: usize, flags: u32) -> u32;
    fn midiOutShortMsg(out: Ptr, msg: u32) -> u32;
}

/// Sintetizador General MIDI de Windows, abierto una sola vez. `None` = no hay.
fn midi() -> Option<usize> {
    static OUT: std::sync::OnceLock<Option<usize>> = std::sync::OnceLock::new();
    *OUT.get_or_init(|| {
        const MIDI_MAPPER: u32 = u32::MAX;
        let mut out: Ptr = null_mut();
        let status = unsafe { midiOutOpen(&mut out, MIDI_MAPPER, 0, 0, 0) };
        (status == 0).then_some(out as usize)
    })
}

fn midi_send(status: u32, a: u32, b: u32) {
    if let Some(out) = midi() {
        unsafe { midiOutShortMsg(out as Ptr, status | a << 8 | b << 16) };
    }
}

/// Toca una nota MIDI (60 = do central) sin esperar a que termine.
/// `volume` 0..100, `instrument` 0..127 (General MIDI: 0 = piano).
pub fn play_note(note: u8, ms: u32, volume: u8, instrument: u8) {
    let (note, instrument) = (u32::from(note.min(127)), u32::from(instrument.min(127)));
    // Un canal por instrumento; el 10 es percusión.
    // shortcut: dos instrumentos con el mismo resto comparten canal.
    let channel = instrument % 9;
    midi_send(0xC0 | channel, instrument, 0);
    midi_send(0x90 | channel, note, u32::from(volume.min(100)) * 127 / 100);
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(ms.into()));
        midi_send(0x80 | channel, note, 0);
    });
}

/// Corta todo lo que esté sonando.
pub fn stop_notes() {
    const ALL_SOUND_OFF: u32 = 120;
    (0..16).for_each(|channel| midi_send(0xB0 | channel, ALL_SOUND_OFF, 0));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn volume_and_mute_round_trip() {
        // Sin placa de sonido (servidor, CI) no hay dispositivo: nada que probar.
        let Ok(before) = volume("", "", None) else { return };
        let muted = mute("", "", None).unwrap();
        let now = || volume("", "", None).unwrap();
        let by = if before > 50.0 { -7.0 } else { 7.0 };
        volume("", "", Some((by, true))).unwrap();
        assert!((now() - before - by).abs() < 0.5);
        mute("", "", Some(None)).unwrap();
        assert_eq!(mute("", "", None).unwrap(), !muted);
        // Dejarlo como estaba.
        mute("", "", Some(Some(muted))).unwrap();
        volume("", "", Some((before, false))).unwrap();
        assert!((now() - before).abs() < 0.5);
    }

    #[test]
    fn a_device_or_component_is_a_name_a_number_or_both() {
        assert_eq!(search("Speakers"), ("Speakers", 1));
        assert_eq!(search("3"), ("", 3));
        assert_eq!(search("Wave:2"), ("Wave", 2));
    }
}
