//! Calls to any function of a DLL, by its address, with any arguments. An
//! exception in the function comes back as an error instead of ending the program.

use std::ffi::c_void;

#[cfg(target_arch = "x86_64")]
std::arch::global_asm!(
    ".def ark_foreign_call",
    ".scl 2",
    ".type 32",
    ".endef",
    ".globl ark_foreign_call",
    ".seh_proc ark_foreign_call",
    "ark_foreign_call:",
    "push rbp",
    ".seh_pushreg rbp",
    "push rbx",
    ".seh_pushreg rbx",
    "push rsi",
    ".seh_pushreg rsi",
    "push rdi",
    ".seh_pushreg rdi",
    "sub rsp, 40",
    ".seh_stackalloc 40",
    "mov rbp, rsp",
    ".seh_setframe rbp, 0",
    ".seh_handler {handler}, @except",
    ".seh_endprologue",
    "mov rbx, r9",
    "mov r10, rcx",
    "mov rsi, rdx",
    // Room for four words at least, and the stack aligned to 16.
    "mov rax, r8",
    "cmp rax, 4",
    "jae 2f",
    "mov eax, 4",
    "2:",
    "lea rax, [rax*8+15]",
    "and rax, -16",
    "sub rsp, rax",
    "mov rdi, rsp",
    "mov rcx, r8",
    "cld",
    "rep movsq",
    // The first four also where a function looks for its decimals.
    "mov rcx, [rsp]",
    "mov rdx, [rsp+8]",
    "mov r8, [rsp+16]",
    "mov r9, [rsp+24]",
    "movsd xmm0, qword ptr [rsp]",
    "movsd xmm1, qword ptr [rsp+8]",
    "movsd xmm2, qword ptr [rsp+16]",
    "movsd xmm3, qword ptr [rsp+24]",
    "call r10",
    "mov [rbx], rax",
    "movsd qword ptr [rbx+8], xmm0",
    "3:",
    "lea rsp, [rbp+40]",
    "pop rdi",
    "pop rsi",
    "pop rbx",
    "pop rbp",
    "ret",
    ".globl ark_foreign_fault",
    "ark_foreign_fault:",
    "mov [rbx+16], rax",
    "jmp 3b",
    ".seh_endproc",
    handler = sym caught,
);

#[cfg(target_arch = "x86")]
std::arch::global_asm!(
    ".safeseh _ark_foreign_handler",
    ".globl _ark_foreign_call",
    "_ark_foreign_call:",
    "push ebp",
    "mov ebp, esp",
    "push ebx",
    "push esi",
    "push edi",
    "mov eax, offset _ark_foreign_handler",
    "push eax",
    "push dword ptr fs:[0]",
    "mov fs:[0], esp",
    "mov ecx, [ebp+16]",
    "lea eax, [ecx*4]",
    "sub esp, eax",
    "mov edi, esp",
    "mov esi, [ebp+12]",
    "cld",
    "rep movsd",
    "call dword ptr [ebp+8]",
    "mov ecx, [ebp+20]",
    "mov [ecx], eax",
    "mov [ecx+4], edx",
    // `edi` is where the arguments end: what the function left on the stack.
    "sub edi, esp",
    "mov [ecx+20], edi",
    "cmp dword ptr [ebp+24], 0",
    "je 3f",
    "fstp qword ptr [ecx+8]",
    "3:",
    // Whoever has to clean the stack, it is back in its place.
    "lea esp, [ebp-20]",
    "pop dword ptr fs:[0]",
    "pop eax",
    "pop edi",
    "pop esi",
    "pop ebx",
    "pop ebp",
    "ret",
    "_ark_foreign_handler:",
    "mov eax, [esp+4]",
    "test dword ptr [eax+4], 0x66",
    "jnz 4f",
    "push ebp",
    "mov ebp, esp",
    "push 0",
    "push dword ptr [ebp+8]",
    "mov eax, offset _ark_foreign_unwound",
    "push eax",
    "push dword ptr [ebp+12]",
    "call {unwind}",
    "_ark_foreign_unwound:",
    "mov eax, [ebp+8]",
    "mov eax, [eax]",
    "mov edx, [ebp+12]",
    "lea ebp, [edx+20]",
    "mov ecx, [ebp+20]",
    "mov [ecx+16], eax",
    "jmp 3b",
    "4:",
    "mov eax, 1",
    "ret",
    unwind = sym RtlUnwind,
);

#[cfg(target_arch = "x86")]
#[link(name = "kernel32")]
extern "system" {
    fn RtlUnwind(frame: *mut c_void, target: *mut c_void, record: *mut c_void, value: *mut c_void);
}

#[cfg(target_arch = "x86_64")]
#[link(name = "kernel32")]
extern "system" {
    fn RtlUnwindEx(frame: *mut c_void, target: *const c_void, record: *mut c_void, value: usize, context: *mut c_void, history: *mut c_void) -> !;
}

extern "C" {
    fn ark_foreign_call(proc: *const c_void, args: *const usize, count: usize, out: *mut [u64; 3], float: u32);
    #[cfg(target_arch = "x86_64")]
    fn ark_foreign_fault();
}

/// What Windows calls when there is an exception in the function.
#[cfg(target_arch = "x86_64")]
unsafe extern "system" fn caught(record: *mut u32, frame: *mut c_void, context: *mut c_void, _: *mut c_void) -> i32 {
    const UNWINDING: u32 = 0x66;
    if *record.add(1) & UNWINDING != 0 {
        return 1;
    }
    RtlUnwindEx(frame, ark_foreign_fault as *const c_void, record as *mut c_void, *record as usize, context, std::ptr::null_mut())
}

/// The bits of what a function gives: as an integer and as a number with
/// decimals (`f32` in 64 bits when it gives a `float`).
pub struct Returned {
    pub int: u64,
    pub float: u64,
    /// In 32 bits, the bytes of the arguments that the function did not take
    /// off the stack; negative if it took more.
    pub left: i32,
}

/// Call `proc` with the words `args`: in 32 bits, two of them for an `Int64` or
/// a `Double`. `float`: it gives a number with decimals. The code of the
/// exception if there is one.
///
/// # Safety
/// `proc` has to be a function that takes those arguments.
pub unsafe fn call(proc: *const c_void, args: &[usize], float: bool) -> Result<Returned, u32> {
    let mut out = [0u64; 3];
    ark_foreign_call(proc, args.as_ptr(), args.len(), &mut out, float as u32);
    match out[2] as u32 {
        0 => Ok(Returned { int: out[0], float: out[1], left: (out[2] >> 32) as i32 }),
        code => Err(code),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    extern "system" fn mix(a: i32, b: f64, c: i64, d: f32, e: f64, f: u8) -> f64 {
        a as f64 + b * 10.0 + c as f64 * 100.0 + d as f64 * 1000.0 + e * 10000.0 + f as f64 * 100000.0
    }

    extern "C" fn cdecl(a: i32, b: i32) -> i64 {
        ((a as i64) << 32) | b as i64
    }

    #[test]
    fn decimals_and_words() {
        let mut args = Vec::new();
        let mut wide = |v: u64| {
            args.push(v as usize);
            if usize::BITS == 32 {
                args.push((v >> 32) as usize);
            }
        };
        wide(2.0f64.to_bits());
        wide(3);
        let tail = {
            let mut all = vec![1usize];
            all.append(&mut args);
            all.push(4.0f32.to_bits() as usize);
            let e = 5.0f64.to_bits();
            all.push(e as usize);
            if usize::BITS == 32 {
                all.push((e >> 32) as usize);
            }
            all.push(6);
            all
        };
        let got = unsafe { call(mix as *const c_void, &tail, true) }.ok().unwrap();
        assert_eq!(f64::from_bits(got.float), 654321.0);
        let got = unsafe { call(cdecl as *const c_void, &[7, 9], false) }.ok().unwrap();
        assert_eq!(got.int, (7 << 32) | 9);
    }

    #[test]
    fn an_exception_is_an_error() {
        let copy = crate::foreign_proc("kernel32", "RtlMoveMemory").unwrap();
        for _ in 0..3 {
            assert_eq!(unsafe { call(copy, &[16, 8, 8], false) }.err(), Some(0xC0000005));
        }
    }
}
