#[cfg(target_os = "windows")]
pub(crate) struct MmcssGuard(isize);

#[cfg(target_os = "windows")]
impl Drop for MmcssGuard {
    fn drop(&mut self) {
        if self.0 != 0 {
            #[link(name = "avrt")]
            unsafe extern "system" {
                fn AvRevertMmThreadCharacteristics(avrt_handle: isize) -> i32;
            }
            unsafe {
                let _ = AvRevertMmThreadCharacteristics(self.0);
            }
        }
    }
}

#[cfg(not(target_os = "windows"))]
pub(crate) struct MmcssGuard;

#[cfg(target_os = "windows")]
fn register_mmcss_pro_audio() -> isize {
    #[link(name = "avrt")]
    unsafe extern "system" {
        fn AvSetMmThreadCharacteristicsW(task_name: *const u16, task_index: *mut u32) -> isize;
    }
    const PRO_AUDIO_UTF16: [u16; 10] = [
        b'P' as u16,
        b'r' as u16,
        b'o' as u16,
        b' ' as u16,
        b'A' as u16,
        b'u' as u16,
        b'd' as u16,
        b'i' as u16,
        b'o' as u16,
        0,
    ];
    let mut task_index = 0_u32;
    let handle = unsafe { AvSetMmThreadCharacteristicsW(PRO_AUDIO_UTF16.as_ptr(), &mut task_index) };
    if handle == 0 {
        tracing::debug!("AvSetMmThreadCharacteristicsW(Pro Audio) failed");
    }
    handle
}

/// Promotes the current thread to Windows MMCSS "Pro Audio" + time-critical priority for RT callbacks.
#[cfg(target_os = "windows")]
pub(crate) fn promote_realtime_audio_thread() -> MmcssGuard {
    let mmcss = register_mmcss_pro_audio();
    const THREAD_PRIORITY_TIME_CRITICAL: i32 = 15;
    const THREAD_PRIORITY_HIGHEST: i32 = 2;
    unsafe extern "system" {
        fn GetCurrentThread() -> isize;
        fn SetThreadPriority(h_thread: isize, n_priority: i32) -> i32;
    }
    unsafe {
        if SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_TIME_CRITICAL) == 0
            && SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_HIGHEST) == 0
        {
            tracing::debug!("SetThreadPriority(TIME_CRITICAL/HIGHEST) failed");
        }
    }
    MmcssGuard(mmcss)
}

#[cfg(not(target_os = "windows"))]
pub(crate) fn promote_realtime_audio_thread() -> MmcssGuard {
    MmcssGuard
}

/// Promotes a library-owned RT callback thread (e.g. CPAL) without reverting from another thread on drop.
#[cfg(target_os = "windows")]
pub(crate) fn boost_cpal_callback_thread() {
    std::mem::forget(promote_realtime_audio_thread());
}

#[cfg(not(target_os = "windows"))]
pub(crate) fn boost_cpal_callback_thread() {}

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

