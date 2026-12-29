//! `CallbackCreate`: native function pointers that call back into the script.
//!
//! Each one is a few bytes of code written at run time, as AutoHotkey does: it
//! passes its number and the address of its parameters to [`arrived`].

use std::sync::{Mutex, OnceLock};

/// Runs callback `id`; `args` is the address of its parameters, one after the
/// other. Its result goes to the native caller.
pub type Dispatch = fn(id: usize, args: *const usize) -> usize;

static DISPATCH: OnceLock<Dispatch> = OnceLock::new();

/// Install the function every callback forwards to (once per process).
pub fn set_dispatch(f: Dispatch) {
    let _ = DISPATCH.set(f);
}

unsafe extern "system" fn arrived(id: usize, args: *const usize) -> usize {
    DISPATCH.get().map_or(0, |f| f(id, args))
}

// The first four parameters arrive in registers; the caller leaves room for
// them next to the others.
#[cfg(target_arch = "x86_64")]
std::arch::global_asm!(
    ".globl ark_callback",
    ".seh_proc ark_callback",
    "ark_callback:",
    "mov [rsp+8], rcx",
    "mov [rsp+16], rdx",
    "mov [rsp+24], r8",
    "mov [rsp+32], r9",
    "sub rsp, 40",
    ".seh_stackalloc 40",
    ".seh_endprologue",
    "mov rcx, rax",
    "lea rdx, [rsp+48]",
    "call {arrived}",
    "add rsp, 40",
    "ret",
    ".seh_endproc",
    arrived = sym arrived,
);

/// Bytes kept for each one.
const SIZE: usize = 32;
const PAGE: usize = 4096;

#[link(name = "kernel32")]
extern "system" {
    fn VirtualAlloc(at: *mut u8, size: usize, kind: u32, protect: u32) -> *mut u8;
}

/// The pages of code and the numbers that nobody uses.
static CODE: Mutex<(Vec<usize>, Vec<usize>)> = Mutex::new((Vec::new(), Vec::new()));

#[cfg(target_arch = "x86_64")]
fn code(id: usize, _params: usize, _cdecl: bool) -> Vec<u8> {
    extern "C" {
        fn ark_callback();
    }
    let mut code = vec![0xB8]; // mov eax, id
    code.extend((id as u32).to_le_bytes());
    code.extend([0x49, 0xBB]); // mov r11, ark_callback
    code.extend((ark_callback as *const () as u64).to_le_bytes());
    code.extend([0x41, 0xFF, 0xE3]); // jmp r11
    code
}

#[cfg(target_arch = "x86")]
fn code(id: usize, params: usize, cdecl: bool) -> Vec<u8> {
    let mut code = vec![0x8D, 0x44, 0x24, 0x04, 0x50, 0x68]; // lea eax, [esp+4]; push eax; push id
    code.extend((id as u32).to_le_bytes());
    code.push(0xB8); // mov eax, arrived
    code.extend((arrived as *const () as u32).to_le_bytes());
    code.extend([0xFF, 0xD0]); // call eax
    if cdecl {
        code.push(0xC3); // ret
    } else {
        code.push(0xC2); // ret 4 * params
        code.extend((params as u16 * 4).to_le_bytes());
    }
    code
}

/// A new callback: `(id, function address)`; `None` without memory.
pub fn alloc(params: usize, cdecl: bool) -> Option<(usize, usize)> {
    const COMMIT_RESERVE: u32 = 0x3000;
    const EXECUTE_READWRITE: u32 = 0x40;
    let mut state = CODE.lock().unwrap_or_else(|p| p.into_inner());
    let (pages, free) = &mut *state;
    if free.is_empty() {
        let page = unsafe { VirtualAlloc(std::ptr::null_mut(), PAGE, COMMIT_RESERVE, EXECUTE_READWRITE) } as usize;
        if page == 0 {
            return None;
        }
        let first = pages.len() * (PAGE / SIZE);
        pages.push(page);
        free.extend((first..first + PAGE / SIZE).rev());
    }
    let id = free.pop()?;
    let at = pages[id / (PAGE / SIZE)] + id % (PAGE / SIZE) * SIZE;
    let code = code(id, params, cdecl);
    unsafe { std::ptr::copy_nonoverlapping(code.as_ptr(), at as *mut u8, code.len()) };
    Some((id, at))
}

/// Give a callback back (`CallbackFree`).
pub fn free(id: usize) {
    CODE.lock().unwrap_or_else(|p| p.into_inner()).1.push(id);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_callback_gets_its_number_and_its_parameters() {
        set_dispatch(|id, args| unsafe { id * 1000 + (0..6).fold(0, |all, i| all * 2 + *args.add(i)) });
        // More than what one page holds.
        let all: Vec<_> = (0..200).map(|_| alloc(6, false).unwrap()).collect();
        for (id, at) in &all {
            let f: unsafe extern "system" fn(usize, usize, usize, usize, usize, usize) -> usize = unsafe { std::mem::transmute(*at) };
            assert_eq!(unsafe { f(1, 0, 1, 0, 1, 3) }, id * 1000 + 45);
        }
        let (id, at) = all[7];
        free(id);
        assert_eq!(alloc(6, false), Some((id, at)));
    }
}
