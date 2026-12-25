#![allow(non_camel_case_types)]

use libloading::{Library, Symbol};
use std::ffi::{CStr, CString, c_char, c_int, c_void};
use std::path::Path;

pub(crate) const MPV_FORMAT_STRING: c_int = 1;
pub(crate) const MPV_FORMAT_FLAG: c_int = 3;
pub(crate) const MPV_FORMAT_INT64: c_int = 4;
pub(crate) const MPV_FORMAT_DOUBLE: c_int = 5;
pub(crate) const MPV_FORMAT_NODE: c_int = 6;
pub(crate) const MPV_FORMAT_NODE_ARRAY: c_int = 7;

pub(crate) const MPV_EVENT_NONE: c_int = 0;
pub(crate) const MPV_EVENT_SHUTDOWN: c_int = 1;
pub(crate) const MPV_EVENT_LOG_MESSAGE: c_int = 2;
pub(crate) const MPV_EVENT_START_FILE: c_int = 6;
pub(crate) const MPV_EVENT_END_FILE: c_int = 7;
pub(crate) const MPV_EVENT_FILE_LOADED: c_int = 8;
pub(crate) const MPV_EVENT_PROPERTY_CHANGE: c_int = 22;

pub(crate) const MPV_END_FILE_REASON_EOF: c_int = 0;
pub(crate) const MPV_END_FILE_REASON_STOP: c_int = 2;
pub(crate) const MPV_END_FILE_REASON_QUIT: c_int = 3;
pub(crate) const MPV_END_FILE_REASON_ERROR: c_int = 4;

pub(crate) const MPV_RENDER_PARAM_INVALID: c_int = 0;
pub(crate) const MPV_RENDER_PARAM_API_TYPE: c_int = 1;
pub(crate) const MPV_RENDER_PARAM_OPENGL_INIT_PARAMS: c_int = 2;
pub(crate) const MPV_RENDER_PARAM_OPENGL_FBO: c_int = 3;
pub(crate) const MPV_RENDER_PARAM_FLIP_Y: c_int = 4;
pub(crate) const MPV_RENDER_PARAM_BLOCK_FOR_TARGET_TIME: c_int = 7;

pub(crate) const MPV_RENDER_UPDATE_FRAME: u64 = 1;

#[repr(C)]
pub(crate) struct mpv_handle {
    _private: [u8; 0],
}

#[repr(C)]
pub(crate) struct mpv_render_context {
    _private: [u8; 0],
}

#[repr(C)]
pub(crate) struct mpv_event {
    pub(crate) event_id: c_int,
    pub(crate) error: c_int,
    pub(crate) reply_userdata: u64,
    pub(crate) data: *mut c_void,
}

#[repr(C)]
pub(crate) struct mpv_event_property {
    pub(crate) name: *const c_char,
    pub(crate) format: c_int,
    pub(crate) data: *mut c_void,
}

#[repr(C)]
pub(crate) struct mpv_event_end_file {
    pub(crate) reason: c_int,
    pub(crate) error: c_int,
    pub(crate) playlist_entry_id: i64,
}

#[repr(C)]
pub(crate) struct mpv_event_log_message {
    pub(crate) prefix: *const c_char,
    pub(crate) level: *const c_char,
    pub(crate) text: *const c_char,
    pub(crate) log_level: c_int,
}

#[repr(C)]
pub(crate) struct mpv_render_param {
    pub(crate) r#type: c_int,
    pub(crate) data: *mut c_void,
}

#[repr(C)]
pub(crate) struct mpv_opengl_init_params {
    pub(crate) get_proc_address:
        unsafe extern "C" fn(ctx: *mut c_void, name: *const c_char) -> *mut c_void,
    pub(crate) get_proc_address_ctx: *mut c_void,
}

#[repr(C)]
pub(crate) struct mpv_opengl_fbo {
    pub(crate) fbo: c_int,
    pub(crate) w: c_int,
    pub(crate) h: c_int,
    pub(crate) internal_format: c_int,
}

#[repr(C)]
pub(crate) union mpv_node_u {
    pub(crate) string: *mut c_char,
    pub(crate) flag: c_int,
    pub(crate) int64: i64,
    pub(crate) double_: f64,
    pub(crate) list: *mut mpv_node_list,
}

#[repr(C)]
pub(crate) struct mpv_node {
    pub(crate) u: mpv_node_u,
    pub(crate) format: c_int,
}

#[repr(C)]
pub(crate) struct mpv_node_list {
    pub(crate) num: c_int,
    pub(crate) values: *mut mpv_node,
    pub(crate) keys: *mut *mut c_char,
}

pub(crate) struct MpvApi {
    pub(crate) create: unsafe extern "C" fn() -> *mut mpv_handle,
    pub(crate) initialize: unsafe extern "C" fn(*mut mpv_handle) -> c_int,
    pub(crate) terminate_destroy: unsafe extern "C" fn(*mut mpv_handle),
    pub(crate) set_option_string:
        unsafe extern "C" fn(*mut mpv_handle, *const c_char, *const c_char) -> c_int,
    pub(crate) set_property:
        unsafe extern "C" fn(*mut mpv_handle, *const c_char, c_int, *mut c_void) -> c_int,
    pub(crate) set_property_string:
        unsafe extern "C" fn(*mut mpv_handle, *const c_char, *const c_char) -> c_int,
    pub(crate) command: unsafe extern "C" fn(*mut mpv_handle, *mut *const c_char) -> c_int,
    pub(crate) wait_event: unsafe extern "C" fn(*mut mpv_handle, f64) -> *mut mpv_event,
    pub(crate) observe_property:
        unsafe extern "C" fn(*mut mpv_handle, u64, *const c_char, c_int) -> c_int,
    pub(crate) request_log_messages: unsafe extern "C" fn(*mut mpv_handle, *const c_char) -> c_int,
    pub(crate) set_wakeup_callback: unsafe extern "C" fn(
        *mut mpv_handle,
        Option<unsafe extern "C" fn(*mut c_void)>,
        *mut c_void,
    ),
    pub(crate) error_string: unsafe extern "C" fn(c_int) -> *const c_char,
    pub(crate) render_context_create: unsafe extern "C" fn(
        *mut *mut mpv_render_context,
        *mut mpv_handle,
        *mut mpv_render_param,
    ) -> c_int,
    pub(crate) render_context_set_update_callback: unsafe extern "C" fn(
        *mut mpv_render_context,
        Option<unsafe extern "C" fn(*mut c_void)>,
        *mut c_void,
    ),
    pub(crate) render_context_update: unsafe extern "C" fn(*mut mpv_render_context) -> u64,
    pub(crate) render_context_render:
        unsafe extern "C" fn(*mut mpv_render_context, *mut mpv_render_param) -> c_int,
    pub(crate) render_context_report_swap: unsafe extern "C" fn(*mut mpv_render_context),
    pub(crate) render_context_free: unsafe extern "C" fn(*mut mpv_render_context),
    // Kept last so all resolved function pointers and mpv objects outlive the DLL handle.
    _lib: Library,
}

unsafe impl Send for MpvApi {}
unsafe impl Sync for MpvApi {}

unsafe fn load_sym<T: Copy>(lib: &Library, name: &[u8]) -> Result<T, String> {
    let sym: Symbol<'_, T> = unsafe { lib.get(name) }
        .map_err(|e| format!("Missing libmpv symbol {}: {e}", String::from_utf8_lossy(name)))?;
    Ok(*sym)
}

impl MpvApi {
    pub(crate) fn load_from_path(path: &Path) -> Result<Self, String> {
        let lib = unsafe { Library::new(path) }
            .map_err(|e| format!("Failed loading {}: {e}", path.display()))?;
        unsafe { Self::from_library(lib) }
    }

    pub(crate) fn load_default(names: &[&str]) -> Result<Self, String> {
        let mut last_err = String::from("libmpv not found");
        for name in names {
            match unsafe { Library::new(name) } {
                Ok(lib) => return unsafe { Self::from_library(lib) },
                Err(e) => last_err = format!("{name}: {e}"),
            }
        }
        Err(last_err)
    }

    unsafe fn from_library(lib: Library) -> Result<Self, String> {
        unsafe {
            Ok(Self {
                create: load_sym(&lib, b"mpv_create\0")?,
                initialize: load_sym(&lib, b"mpv_initialize\0")?,
                terminate_destroy: load_sym(&lib, b"mpv_terminate_destroy\0")?,
                set_option_string: load_sym(&lib, b"mpv_set_option_string\0")?,
                set_property: load_sym(&lib, b"mpv_set_property\0")?,
                set_property_string: load_sym(&lib, b"mpv_set_property_string\0")?,
                command: load_sym(&lib, b"mpv_command\0")?,
                wait_event: load_sym(&lib, b"mpv_wait_event\0")?,
                observe_property: load_sym(&lib, b"mpv_observe_property\0")?,
                request_log_messages: load_sym(&lib, b"mpv_request_log_messages\0")?,
                set_wakeup_callback: load_sym(&lib, b"mpv_set_wakeup_callback\0")?,
                error_string: load_sym(&lib, b"mpv_error_string\0")?,
                render_context_create: load_sym(&lib, b"mpv_render_context_create\0")?,
                render_context_set_update_callback: load_sym(
                    &lib,
                    b"mpv_render_context_set_update_callback\0",
                )?,
                render_context_update: load_sym(&lib, b"mpv_render_context_update\0")?,
                render_context_render: load_sym(&lib, b"mpv_render_context_render\0")?,
                render_context_report_swap: load_sym(&lib, b"mpv_render_context_report_swap\0")?,
                render_context_free: load_sym(&lib, b"mpv_render_context_free\0")?,
                _lib: lib,
            })
        }
    }

    pub(crate) fn error_text(&self, code: c_int) -> String {
        unsafe {
            let ptr = (self.error_string)(code);
            if ptr.is_null() {
                format!("mpv error {code}")
            } else {
                CStr::from_ptr(ptr).to_string_lossy().into_owned()
            }
        }
    }

    pub(crate) fn set_option(&self, handle: *mut mpv_handle, key: &str, val: &str) -> Result<(), String> {
        let c_key = CString::new(key).map_err(|e| e.to_string())?;
        let c_val = CString::new(val).map_err(|e| e.to_string())?;
        let rc = unsafe { (self.set_option_string)(handle, c_key.as_ptr(), c_val.as_ptr()) };
        if rc < 0 {
            Err(format!("mpv option {key}={val}: {}", self.error_text(rc)))
        } else {
            Ok(())
        }
    }

    pub(crate) fn set_prop_str(&self, handle: *mut mpv_handle, key: &str, val: &str) -> Result<(), String> {
        let c_key = CString::new(key).map_err(|e| e.to_string())?;
        let c_val = CString::new(val).map_err(|e| e.to_string())?;
        let rc = unsafe { (self.set_property_string)(handle, c_key.as_ptr(), c_val.as_ptr()) };
        if rc < 0 {
            Err(format!("mpv property {key}={val}: {}", self.error_text(rc)))
        } else {
            Ok(())
        }
    }

    pub(crate) fn set_prop_f64(&self, handle: *mut mpv_handle, key: &str, mut val: f64) -> Result<(), String> {
        let c_key = CString::new(key).map_err(|e| e.to_string())?;
        let rc = unsafe {
            (self.set_property)(
                handle,
                c_key.as_ptr(),
                MPV_FORMAT_DOUBLE,
                (&mut val as *mut f64).cast::<c_void>(),
            )
        };
        if rc < 0 {
            Err(format!("mpv property {key}={val}: {}", self.error_text(rc)))
        } else {
            Ok(())
        }
    }

    pub(crate) fn set_prop_flag(&self, handle: *mut mpv_handle, key: &str, val: bool) -> Result<(), String> {
        let c_key = CString::new(key).map_err(|e| e.to_string())?;
        let mut flag: c_int = i32::from(val);
        let rc = unsafe {
            (self.set_property)(
                handle,
                c_key.as_ptr(),
                MPV_FORMAT_FLAG,
                (&mut flag as *mut c_int).cast::<c_void>(),
            )
        };
        if rc < 0 {
            Err(format!("mpv flag {key}={val}: {}", self.error_text(rc)))
        } else {
            Ok(())
        }
    }

    pub(crate) fn set_prop_str_list(
        &self,
        handle: *mut mpv_handle,
        key: &str,
        items: &[&str],
    ) -> Result<(), String> {
        let c_key = CString::new(key).map_err(|e| e.to_string())?;
        let c_items: Vec<CString> = items
            .iter()
            .map(|s| CString::new(*s))
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())?;
        let mut nodes: Vec<mpv_node> = c_items
            .iter()
            .map(|cs| mpv_node {
                u: mpv_node_u {
                    string: cs.as_ptr().cast_mut(),
                },
                format: MPV_FORMAT_STRING,
            })
            .collect();
        let mut list = mpv_node_list {
            num: nodes.len() as c_int,
            values: if nodes.is_empty() {
                std::ptr::null_mut()
            } else {
                nodes.as_mut_ptr()
            },
            keys: std::ptr::null_mut(),
        };
        let mut root = mpv_node {
            u: mpv_node_u {
                list: &mut list as *mut mpv_node_list,
            },
            format: MPV_FORMAT_NODE_ARRAY,
        };
        let rc = unsafe {
            (self.set_property)(
                handle,
                c_key.as_ptr(),
                MPV_FORMAT_NODE,
                (&mut root as *mut mpv_node).cast::<c_void>(),
            )
        };
        if rc < 0 {
            Err(format!("mpv string-list {key}: {}", self.error_text(rc)))
        } else {
            Ok(())
        }
    }

    pub(crate) fn command_args(&self, handle: *mut mpv_handle, args: &[&str]) -> Result<(), String> {
        let c_args: Vec<CString> = args
            .iter()
            .map(|s| CString::new(*s))
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())?;
        let mut ptrs: Vec<*const c_char> = c_args.iter().map(|s| s.as_ptr()).collect();
        ptrs.push(std::ptr::null());
        let rc = unsafe { (self.command)(handle, ptrs.as_mut_ptr()) };
        if rc < 0 {
            Err(format!(
                "mpv command {:?}: {}",
                args,
                self.error_text(rc)
            ))
        } else {
            Ok(())
        }
    }
}

