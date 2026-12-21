#[cfg(target_os = "windows")]
pub(crate) fn boost_audio_thread_priority(highest: bool) {
    const THREAD_PRIORITY_ABOVE_NORMAL: i32 = 1;
    const THREAD_PRIORITY_HIGHEST: i32 = 2;
    unsafe extern "system" {
        fn GetCurrentThread() -> isize;
        fn SetThreadPriority(h_thread: isize, n_priority: i32) -> i32;
    }
    let prio = if highest {
        THREAD_PRIORITY_HIGHEST
    } else {
        THREAD_PRIORITY_ABOVE_NORMAL
    };
    unsafe {
        if SetThreadPriority(GetCurrentThread(), prio) == 0 {
            tracing::debug!("SetThreadPriority({prio}) failed");
        }
    }
}

#[cfg(not(target_os = "windows"))]
pub(crate) fn boost_audio_thread_priority(_highest: bool) {}

/// Lowers background worker thread priority so waveform/analysis I/O never stalls audio decoding.
#[cfg(target_os = "windows")]
pub fn lower_background_thread_priority() {
    const THREAD_PRIORITY_BELOW_NORMAL: i32 = -1;
    unsafe extern "system" {
        fn GetCurrentThread() -> isize;
        fn SetThreadPriority(h_thread: isize, n_priority: i32) -> i32;
    }
    unsafe {
        if SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL) == 0 {
            tracing::debug!("SetThreadPriority(BELOW_NORMAL) failed");
        }
    }
}

#[cfg(not(target_os = "windows"))]
pub fn lower_background_thread_priority() {}

#[cfg(target_os = "windows")]
pub(crate) struct TimerPeriodGuard(u32);

#[cfg(target_os = "windows")]
impl TimerPeriodGuard {
    pub(crate) fn acquire(period_ms: u32) -> Self {
        #[link(name = "winmm")]
        unsafe extern "system" {
            fn timeBeginPeriod(u_period: u32) -> u32;
        }
        unsafe {
            let res = timeBeginPeriod(period_ms);
            if res != 0 {
                tracing::debug!("timeBeginPeriod({period_ms}) returned {res}");
            }
        }
        Self(period_ms)
    }
}

#[cfg(target_os = "windows")]
impl Drop for TimerPeriodGuard {
    fn drop(&mut self) {
        #[link(name = "winmm")]
        unsafe extern "system" {
            fn timeEndPeriod(u_period: u32) -> u32;
        }
        unsafe {
            let res = timeEndPeriod(self.0);
            if res != 0 {
                tracing::debug!("timeEndPeriod({}) returned {res}", self.0);
            }
        }
    }
}

#[cfg(not(target_os = "windows"))]
pub(crate) struct TimerPeriodGuard;

#[cfg(not(target_os = "windows"))]
impl TimerPeriodGuard {
    pub(crate) fn acquire(_period_ms: u32) -> Self {
        Self
    }
}

