use std::ffi::{CStr, CString, c_char, c_int, c_void};
use std::fmt;
use std::path::Path;
use std::ptr;
use zeroize::Zeroize;

const PAM_SUCCESS: c_int = 0;
const PAM_PROMPT_ECHO_OFF: c_int = 1;
const PAM_PROMPT_ECHO_ON: c_int = 2;
const PAM_ERROR_MSG: c_int = 3;
const PAM_TEXT_INFO: c_int = 4;
const PAM_CONV_ERR: c_int = 19;

#[repr(C)]
struct PamHandle {
    _private: [u8; 0],
}

#[repr(C)]
struct PamMessage {
    msg_style: c_int,
    msg: *const c_char,
}

#[repr(C)]
struct PamResponse {
    resp: *mut c_char,
    resp_retcode: c_int,
}

#[repr(C)]
struct PamConv {
    conv: unsafe extern "C" fn(
        num_msg: c_int,
        msg: *const *const PamMessage,
        resp: *mut *mut PamResponse,
        appdata_ptr: *mut c_void,
    ) -> c_int,
    appdata_ptr: *mut c_void,
}

#[link(name = "pam")]
unsafe extern "C" {
    fn pam_start(
        service_name: *const c_char,
        user: *const c_char,
        pam_conversation: *const PamConv,
        pamh: *mut *mut PamHandle,
    ) -> c_int;
    fn pam_authenticate(pamh: *mut PamHandle, flags: c_int) -> c_int;
    fn pam_end(pamh: *mut PamHandle, pam_status: c_int) -> c_int;
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AuthError {
    EmptyPassword,
    InvalidInput,
    UserLookupFailed,
    AuthenticationFailed(i32),
    PamStartFailed(i32),
}

impl fmt::Display for AuthError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::EmptyPassword => write!(f, "Parola bos olamaz."),
            Self::InvalidInput => write!(f, "Gecersiz karakter iceren girdi."),
            Self::UserLookupFailed => write!(f, "Aktif sistem kullanicisi belirlenemedi."),
            Self::AuthenticationFailed(code) => {
                write!(f, "Parola dogrulanamadi (PAM kodu: {code}).")
            }
            Self::PamStartFailed(code) => {
                write!(f, "PAM oturumu baslatilamadi (PAM kodu: {code}).")
            }
        }
    }
}

impl std::error::Error for AuthError {}

pub fn current_username() -> Result<String, AuthError> {
    let uid = unsafe { libc::getuid() };
    let pw = unsafe { libc::getpwuid(uid) };
    if pw.is_null() {
        return Err(AuthError::UserLookupFailed);
    }
    let name_ptr = unsafe { (*pw).pw_name };
    if name_ptr.is_null() {
        return Err(AuthError::UserLookupFailed);
    }
    let cstr = unsafe { CStr::from_ptr(name_ptr) };
    cstr.to_str()
        .map(str::to_owned)
        .map_err(|_| AuthError::UserLookupFailed)
}

pub fn resolve_pam_service(preferred: &str) -> String {
    if Path::new("/etc/pam.d").join(preferred).exists() {
        return preferred.to_owned();
    }
    for fallback in ["swaylock", "login"] {
        if Path::new("/etc/pam.d").join(fallback).exists() {
            return fallback.to_owned();
        }
    }
    preferred.to_owned()
}

pub fn authenticate_current_user(
    password: &mut String,
    preferred_service: &str,
) -> Result<String, AuthError> {
    if password.is_empty() {
        return Err(AuthError::EmptyPassword);
    }
    if password.as_bytes().contains(&0) {
        password.zeroize();
        return Err(AuthError::InvalidInput);
    }

    let username = current_username()?;
    let service = resolve_pam_service(preferred_service);

    let c_service = CString::new(service.as_str()).map_err(|_| AuthError::InvalidInput)?;
    let c_user = CString::new(username.as_str()).map_err(|_| AuthError::InvalidInput)?;

    let mut secret_buf = Vec::with_capacity(password.len() + 1);
    secret_buf.extend_from_slice(password.as_bytes());
    secret_buf.push(0);
    password.zeroize();

    let conv = PamConv {
        conv: conv_callback,
        appdata_ptr: secret_buf.as_ptr().cast::<c_void>().cast_mut(),
    };

    let mut handle: *mut PamHandle = ptr::null_mut();
    let start_rc = unsafe { pam_start(c_service.as_ptr(), c_user.as_ptr(), &conv, &mut handle) };
    if start_rc != PAM_SUCCESS || handle.is_null() {
        secret_buf.zeroize();
        return Err(AuthError::PamStartFailed(start_rc));
    }

    let auth_rc = unsafe { pam_authenticate(handle, 0) };
    unsafe {
        pam_end(handle, auth_rc);
    }
    secret_buf.zeroize();

    if auth_rc == PAM_SUCCESS {
        Ok(service)
    } else {
        Err(AuthError::AuthenticationFailed(auth_rc))
    }
}

unsafe fn free_responses(responses: *mut PamResponse, initialized: usize) {
    for i in 0..initialized {
        let ptr = unsafe { (*responses.add(i)).resp };
        if !ptr.is_null() {
            unsafe { libc::free(ptr.cast::<c_void>()) };
        }
    }
    unsafe { libc::free(responses.cast::<c_void>()) };
}

unsafe extern "C" fn conv_callback(
    num_msg: c_int,
    msg: *const *const PamMessage,
    resp: *mut *mut PamResponse,
    appdata_ptr: *mut c_void,
) -> c_int {
    if num_msg <= 0 || msg.is_null() || resp.is_null() || appdata_ptr.is_null() {
        return PAM_CONV_ERR;
    }

    let count = num_msg as usize;
    let responses =
        unsafe { libc::calloc(count, std::mem::size_of::<PamResponse>()) }.cast::<PamResponse>();
    if responses.is_null() {
        return PAM_CONV_ERR;
    }

    let secret_cstr = appdata_ptr.cast::<c_char>();

    for i in 0..count {
        let message_ptr = unsafe { *msg.add(i) };
        if message_ptr.is_null() {
            unsafe { free_responses(responses, i) };
            return PAM_CONV_ERR;
        }
        let style = unsafe { (*message_ptr).msg_style };
        match style {
            PAM_PROMPT_ECHO_OFF | PAM_PROMPT_ECHO_ON => {
                let dup = unsafe { libc::strdup(secret_cstr) };
                if dup.is_null() {
                    unsafe { free_responses(responses, i) };
                    return PAM_CONV_ERR;
                }
                unsafe {
                    (*responses.add(i)).resp = dup;
                    (*responses.add(i)).resp_retcode = 0;
                }
            }
            PAM_ERROR_MSG | PAM_TEXT_INFO => {}
            _ => {
                unsafe { free_responses(responses, i) };
                return PAM_CONV_ERR;
            }
        }
    }

    unsafe {
        *resp = responses;
    }
    PAM_SUCCESS
}
