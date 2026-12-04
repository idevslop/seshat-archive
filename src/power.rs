#[cfg(target_os = "windows")]
pub fn set_display_required(required: bool) {
    use windows_sys::Win32::System::Power::{
        ES_CONTINUOUS, ES_DISPLAY_REQUIRED, ES_SYSTEM_REQUIRED, SetThreadExecutionState,
    };

    let mut flags = ES_CONTINUOUS;
    if required {
        flags |= ES_DISPLAY_REQUIRED | ES_SYSTEM_REQUIRED;
    }
    unsafe {
        SetThreadExecutionState(flags);
    }
}

#[cfg(not(target_os = "windows"))]
pub fn set_display_required(_required: bool) {}
