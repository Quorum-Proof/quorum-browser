//! Time and heap limits. A watchdog thread terminates a task that runs too long;
//! the near-heap-limit callback raises the limit a little and terminates, so V8
//! never reaches its fatal out-of-memory abort.
use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

struct WatchState { deadline: Option<Instant>, fired: bool, quit: bool }

pub struct Watchdog {
    shared: Arc<(Mutex<WatchState>, Condvar)>,
    thread: Option<JoinHandle<()>>,
}

impl Watchdog {
    pub fn new(handle: v8::IsolateHandle) -> Self {
        let shared = Arc::new((Mutex::new(WatchState { deadline: None, fired: false, quit: false }), Condvar::new()));
        let s2 = shared.clone();
        let thread = std::thread::Builder::new()
            .name("anvil-js-watchdog".into())
            .spawn(move || {
                let (lock, cv) = &*s2;
                let mut st = lock.lock().unwrap_or_else(|e| e.into_inner());
                loop {
                    if st.quit { return; }
                    match st.deadline {
                        None => st = cv.wait(st).unwrap_or_else(|e| e.into_inner()),
                        Some(d) => {
                            let now = Instant::now();
                            if now >= d {
                                // Under the lock, so `end` can never miss a firing.
                                handle.terminate_execution();
                                st.fired = true;
                                st.deadline = None;
                            } else {
                                st = cv.wait_timeout(st, d - now).unwrap_or_else(|e| e.into_inner()).0;
                            }
                        }
                    }
                }
            })
            .ok();
        Watchdog { shared, thread }
    }

    pub fn start(&self, ms: u64) {
        let (lock, cv) = &*self.shared;
        let mut st = lock.lock().unwrap_or_else(|e| e.into_inner());
        st.deadline = Some(Instant::now() + Duration::from_millis(ms));
        st.fired = false;
        cv.notify_one();
    }

    /// Ends the task window. True if the watchdog terminated it.
    pub fn end(&self) -> bool {
        let (lock, _) = &*self.shared;
        let mut st = lock.lock().unwrap_or_else(|e| e.into_inner());
        st.deadline = None;
        std::mem::take(&mut st.fired)
    }

    pub fn running(&self) -> bool { self.thread.is_some() }
}

impl Drop for Watchdog {
    fn drop(&mut self) {
        {
            let (lock, cv) = &*self.shared;
            lock.lock().unwrap_or_else(|e| e.into_inner()).quit = true;
            cv.notify_one();
        }
        if let Some(t) = self.thread.take() { let _ = t.join(); }
    }
}

pub struct HeapGuard {
    pub handle: v8::IsolateHandle,
    pub hit: AtomicBool,
}

pub unsafe extern "C" fn near_heap_limit(data: *mut c_void, current: usize, _initial: usize) -> usize {
    let guard = unsafe { &*(data as *const HeapGuard) };
    guard.hit.store(true, Ordering::SeqCst);
    guard.handle.terminate_execution();
    // Room for the termination to unwind; restored after the task.
    current + (current / 2).max(32 << 20)
}
