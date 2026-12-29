//! The thread of the script. As in AutoHotkey it is a single one with its
//! window messages and its COM apartment (STA): native hooks, windows made with
//! `DllCall` and COM objects belong to it.

use crate::*;
use std::sync::atomic::{AtomicIsize, AtomicU32, AtomicU8, Ordering::SeqCst};

static THREAD: AtomicU32 = AtomicU32::new(0);
static WAKE: AtomicIsize = AtomicIsize::new(0);
static WINDOW: AtomicIsize = AtomicIsize::new(0);

const RUN: u32 = 0x8000; // WM_APP

#[link(name = "ole32")]
extern "system" {
    fn OleInitialize(reserved: *mut c_void) -> i32;
}

#[link(name = "user32")]
extern "system" {
    fn MsgWaitForMultipleObjectsEx(count: u32, handles: *const HANDLE, ms: u32, mask: u32, flags: u32) -> u32;
}

/// Work another thread asked for. `state`: 0 waiting, 1 taken, 2 done, 3 dropped.
struct Job {
    state: AtomicU8,
    work: std::cell::UnsafeCell<Option<Box<dyn FnOnce()>>>,
}

unsafe extern "system" fn window_proc(hwnd: HWND, msg: u32, w: usize, l: isize) -> isize {
    if msg == RUN && l != 0 {
        let job = std::sync::Arc::from_raw(l as *const Job);
        if job.state.compare_exchange(0, 1, SeqCst, SeqCst).is_ok() {
            if let Some(work) = (*job.work.get()).take() {
                work();
            }
            job.state.store(2, SeqCst);
        }
        return 0;
    }
    DefWindowProcW(hwnd, msg, w, l)
}

/// Make this thread the one of the script.
pub fn begin() {
    unsafe {
        THREAD.store(GetCurrentThreadId(), SeqCst);
        OleInitialize(std::ptr::null_mut());
        WAKE.store(CreateEventW(std::ptr::null_mut(), 0, 0, std::ptr::null()) as isize, SeqCst);
        // `HWND_MESSAGE`: nobody sees it in a list of windows.
        let hwnd = CreateWindowExW(
            0, wide("Static").as_ptr(), std::ptr::null(), 0, 0, 0, 0, 0, -3isize as HWND, std::ptr::null_mut(), std::ptr::null_mut(),
            std::ptr::null_mut(),
        );
        SetWindowLongPtrW(hwnd, -4, window_proc as *const () as isize); // GWLP_WNDPROC
        WINDOW.store(hwnd as isize, SeqCst);
    }
}

pub fn is_current() -> bool {
    THREAD.load(SeqCst) == unsafe { GetCurrentThreadId() }
}

/// There is something for the script to attend.
pub fn wake() {
    let event = WAKE.load(SeqCst);
    if event != 0 {
        unsafe { SetEvent(event as HANDLE) };
    }
}

/// Wait up to `ms`, or until [`wake`], attending the messages of this thread.
pub fn wait(ms: u32) {
    let event = WAKE.load(SeqCst) as HANDLE;
    let count = (is_current() && !event.is_null()) as u32;
    unsafe { MsgWaitForMultipleObjectsEx(count, &event, ms, 0x04FF, 4) }; // QS_ALLINPUT, MWMO_INPUTAVAILABLE
    pump_thread_messages();
}

/// Wait the whole of `ms`.
pub fn wait_all(ms: u32) {
    let started = std::time::Instant::now();
    while let Some(left) = (ms as u128).checked_sub(started.elapsed().as_millis()).filter(|l| *l > 0) {
        wait(left as u32);
    }
}

/// Do `f` on the thread of the script: a COM object lives there. If that thread
/// is busy in a native call `f` runs here, for objects that allow it.
pub fn run<R>(f: impl FnOnce() -> R) -> R {
    let window = WINDOW.load(SeqCst);
    if window == 0 || is_current() {
        return f();
    }
    let mut result = None;
    let mut f = Some(f);
    let work: Box<dyn FnOnce() + '_> = Box::new(|| result = f.take().map(|f| f()));
    // Nobody has the job past this function: it is waited for, or dropped.
    let work: Box<dyn FnOnce()> = unsafe { std::mem::transmute::<Box<dyn FnOnce() + '_>, Box<dyn FnOnce()>>(work) };
    let job = std::sync::Arc::new(Job { state: AtomicU8::new(0), work: std::cell::UnsafeCell::new(Some(work)) });
    unsafe { PostMessageW(window as HWND, RUN, 0, std::sync::Arc::into_raw(job.clone()) as isize) };
    let started = std::time::Instant::now();
    while job.state.load(SeqCst) != 2 {
        if started.elapsed().as_millis() > 200 && job.state.compare_exchange(0, 3, SeqCst, SeqCst).is_ok() {
            if let Some(work) = unsafe { (*job.work.get()).take() } {
                work();
            }
            break;
        }
        wait_answering(1);
    }
    result.expect("the work was done")
}

/// The window threads that share the input of the script's.
static JOINED: std::sync::Mutex<Vec<u32>> = std::sync::Mutex::new(Vec::new());

/// The windows of a script are all on its thread in AHK: this one, that has
/// one of them, shares with it the focus, the active window and the capture.
pub fn join() {
    let (me, script) = (unsafe { crate::GetCurrentThreadId() }, THREAD.load(SeqCst));
    if script != 0 && script != me && unsafe { crate::AttachThreadInput(me, script, 1) } != 0 {
        JOINED.lock().unwrap_or_else(|e| e.into_inner()).push(me);
    }
}

pub fn leave() {
    let me = unsafe { crate::GetCurrentThreadId() };
    JOINED.lock().unwrap_or_else(|e| e.into_inner()).retain(|t| *t != me);
}

/// Shares for a moment the input of two threads; `false` if there is nothing
/// to undo with `AttachThreadInput(…, 0)`.
pub fn attach(me: u32, them: u32) -> bool {
    me != them && them != 0 && !together(me, them) && unsafe { crate::AttachThreadInput(me, them, 1) } != 0
}

/// Whether two threads of the script share their input for good.
pub fn together(me: u32, them: u32) -> bool {
    let ours = |t: u32| t == THREAD.load(SeqCst) || JOINED.lock().unwrap_or_else(|e| e.into_inner()).contains(&t);
    me != them && ours(me) && ours(them)
}

/// A thread for windows: functions of the script run on it, so it has the stack
/// of the script (see `build.rs` of `ark-cli`).
pub fn window_thread(f: impl FnOnce() + Send + 'static) -> std::thread::JoinHandle<()> {
    let mb = if usize::BITS == 32 { 16 } else { 64 };
    std::thread::Builder::new().stack_size(mb << 20).spawn(f).expect("thread of a window")
}
