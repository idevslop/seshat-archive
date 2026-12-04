use std::ffi::{CStr, CString, c_char, c_int, c_void};
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use eframe::egui;
use windows_sys::Win32::Foundation::FreeLibrary;
use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};

type MpvHandle = *mut c_void;
type MpvRenderContext = *mut c_void;
type FnCreate = unsafe extern "system" fn() -> MpvHandle;
type FnInitialize = unsafe extern "system" fn(MpvHandle) -> c_int;
type FnDestroy = unsafe extern "system" fn(MpvHandle);
type FnSetOption = unsafe extern "system" fn(MpvHandle, *const c_char, *const c_char) -> c_int;
type FnSetProperty =
    unsafe extern "system" fn(MpvHandle, *const c_char, c_int, *mut c_void) -> c_int;
type FnGetProperty =
    unsafe extern "system" fn(MpvHandle, *const c_char, c_int, *mut c_void) -> c_int;
type FnCommand = unsafe extern "system" fn(MpvHandle, *const *const c_char) -> c_int;
type FnError = unsafe extern "system" fn(c_int) -> *const c_char;
type FnRenderCreate =
    unsafe extern "system" fn(*mut MpvRenderContext, MpvHandle, *mut MpvRenderParam) -> c_int;
type FnRenderUpdate = unsafe extern "system" fn(MpvRenderContext) -> u64;
type FnRender = unsafe extern "system" fn(MpvRenderContext, *mut MpvRenderParam) -> c_int;
type FnRenderFree = unsafe extern "system" fn(MpvRenderContext);

const FORMAT_FLAG: c_int = 3;
const FORMAT_DOUBLE: c_int = 5;
const RENDER_PARAM_API_TYPE: c_int = 1;
const RENDER_PARAM_SW_SIZE: c_int = 17;
const RENDER_PARAM_SW_FORMAT: c_int = 18;
const RENDER_PARAM_SW_STRIDE: c_int = 19;
const RENDER_PARAM_SW_POINTER: c_int = 20;
const RENDER_UPDATE_FRAME: u64 = 1;

const MAX_FRAME_WIDTH: usize = 1920;
const MAX_FRAME_HEIGHT: usize = 1080;

#[repr(C)]
struct MpvRenderParam {
    kind: c_int,
    data: *mut c_void,
}

struct MpvLibrary {
    module: *mut c_void,
    create: FnCreate,
    initialize: FnInitialize,
    destroy: FnDestroy,
    set_option: FnSetOption,
    set_property: FnSetProperty,
    get_property: FnGetProperty,
    command: FnCommand,
    error: FnError,
    render_create: FnRenderCreate,
    render_update: FnRenderUpdate,
    render: FnRender,
    render_free: FnRenderFree,
}

impl MpvLibrary {
    fn load(path: &Path) -> Result<Self, String> {
        let wide: Vec<u16> = path
            .as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        let module = unsafe { LoadLibraryW(wide.as_ptr()) };
        if module.is_null() {
            return Err(format!("could not load {}", path.display()));
        }
        unsafe {
            let result = (|| {
                Ok(Self {
                    module,
                    create: symbol(module, b"mpv_create\0")?,
                    initialize: symbol(module, b"mpv_initialize\0")?,
                    destroy: symbol(module, b"mpv_terminate_destroy\0")?,
                    set_option: symbol(module, b"mpv_set_option_string\0")?,
                    set_property: symbol(module, b"mpv_set_property\0")?,
                    get_property: symbol(module, b"mpv_get_property\0")?,
                    command: symbol(module, b"mpv_command\0")?,
                    error: symbol(module, b"mpv_error_string\0")?,
                    render_create: symbol(module, b"mpv_render_context_create\0")?,
                    render_update: symbol(module, b"mpv_render_context_update\0")?,
                    render: symbol(module, b"mpv_render_context_render\0")?,
                    render_free: symbol(module, b"mpv_render_context_free\0")?,
                })
            })();
            if result.is_err() {
                FreeLibrary(module);
            }
            result
        }
    }

    fn error_text(&self, code: c_int) -> String {
        unsafe {
            let pointer = (self.error)(code);
            if pointer.is_null() {
                format!("error {code}")
            } else {
                CStr::from_ptr(pointer).to_string_lossy().into_owned()
            }
        }
    }
}

impl Drop for MpvLibrary {
    fn drop(&mut self) {
        unsafe {
            FreeLibrary(self.module);
        }
    }
}

unsafe fn symbol<T: Copy>(module: *mut c_void, name: &[u8]) -> Result<T, String> {
    let Some(procedure) = (unsafe { GetProcAddress(module, name.as_ptr()) }) else {
        return Err(format!(
            "libmpv is missing {}",
            String::from_utf8_lossy(name).trim_end_matches('\0')
        ));
    };
    Ok(unsafe { std::mem::transmute_copy(&procedure) })
}

#[derive(Clone, Debug)]
pub struct PlaybackState {
    pub time: f64,
    pub duration: f64,
    pub paused: bool,
}

impl Default for PlaybackState {
    fn default() -> Self {
        Self {
            time: 0.0,
            duration: 0.0,
            paused: false,
        }
    }
}

pub fn find_library() -> Option<PathBuf> {
    let mut candidates = Vec::new();
    if let Some(path) = std::env::var_os("SESHAT_LIBMPV") {
        candidates.push(PathBuf::from(path));
    }
    if let Ok(executable) = std::env::current_exe() {
        if let Some(directory) = executable.parent() {
            candidates.push(directory.join("libmpv-2.dll"));
        }
    }
    if let Some(app_data) = std::env::var_os("APPDATA") {
        candidates.push(
            PathBuf::from(app_data)
                .join("SeshatArchive")
                .join("tools")
                .join("libmpv")
                .join("libmpv-2.dll"),
        );
    }
    if let Some(path) = std::env::var_os("PATH") {
        for directory in std::env::split_paths(&path) {
            candidates.push(directory.join("libmpv-2.dll"));
        }
    }
    candidates.into_iter().find(|path| path.is_file())
}

pub fn library_available() -> bool {
    static AVAILABLE: OnceLock<bool> = OnceLock::new();
    *AVAILABLE.get_or_init(|| find_library().is_some())
}

pub struct MpvPlayer {
    library: MpvLibrary,
    handle: MpvHandle,
    render: MpvRenderContext,
    texture: Option<egui::TextureHandle>,
    buffer: Vec<u8>,
    buffer_offset: usize,
    size: (usize, usize),
    force_render: bool,
    post_id: String,
    created: Instant,
}

impl MpvPlayer {
    pub fn open(
        post_id: &str,
        video: &Path,
        volume: f64,
        muted: bool,
        captions: bool,
        start_at: Option<f64>,
    ) -> Result<Self, String> {
        let library = MpvLibrary::load(
            &find_library().ok_or_else(|| "libmpv-2.dll was not found".to_owned())?,
        )?;
        let handle = unsafe { (library.create)() };
        if handle.is_null() {
            return Err("libmpv could not create a player".to_owned());
        }

        let set = |name: &str, value: &str| -> Result<(), String> {
            let name = CString::new(name).map_err(|error| error.to_string())?;
            let value = CString::new(value).map_err(|error| error.to_string())?;
            let code = unsafe { (library.set_option)(handle, name.as_ptr(), value.as_ptr()) };
            if code < 0 {
                Err(format!(
                    "{} ({})",
                    library.error_text(code),
                    name.to_string_lossy()
                ))
            } else {
                Ok(())
            }
        };
        for (name, value) in [
            ("terminal", "no"),
            ("config", "no"),
            ("vo", "libmpv"),
            ("idle", "yes"),
            ("keep-open", "no"),
            ("hwdec", "no"),
            ("osd-level", "0"),
            ("title", "Seshat Archive"),
            ("audio-client-name", "Seshat Archive"),
            (
                "demuxer-lavf-o",
                "protocol_whitelist=[file,http,https,tcp,tls,crypto,data]",
            ),
            ("http-header-fields", "Referer: https://www.patreon.com/"),
        ] {
            if let Err(error) = set(name, value) {
                eprintln!("[seshat] mpv option {name}: {error}");
            }
        }
        if let Some(start_at) = start_at.filter(|value| value.is_finite() && *value > 0.0) {
            let _ = set("start", &format!("{start_at:.3}"));
        }
        let _ = set("volume", &format!("{volume:.0}"));
        let _ = set("mute", if muted { "yes" } else { "no" });
        let _ = set("sub-visibility", if captions { "yes" } else { "no" });

        let code = unsafe { (library.initialize)(handle) };
        if code < 0 {
            let error = format!("libmpv could not start: {}", library.error_text(code));
            unsafe { (library.destroy)(handle) };
            return Err(error);
        }

        let api = b"sw\0";
        let mut params = [
            MpvRenderParam {
                kind: RENDER_PARAM_API_TYPE,
                data: api.as_ptr() as *mut c_void,
            },
            MpvRenderParam {
                kind: 0,
                data: std::ptr::null_mut(),
            },
        ];
        let mut render: MpvRenderContext = std::ptr::null_mut();
        let code = unsafe { (library.render_create)(&mut render, handle, params.as_mut_ptr()) };
        if code < 0 || render.is_null() {
            let error = format!("libmpv renderer unavailable: {}", library.error_text(code));
            unsafe { (library.destroy)(handle) };
            return Err(error);
        }

        let path = video.to_string_lossy().into_owned();
        let command = ["loadfile", path.as_str(), "replace"];
        let mut arguments = Vec::with_capacity(command.len() + 1);
        for argument in command {
            match CString::new(argument) {
                Ok(argument) => arguments.push(argument),
                Err(error) => {
                    unsafe {
                        (library.render_free)(render);
                        (library.destroy)(handle);
                    }
                    return Err(error.to_string());
                }
            }
        }
        let pointers = arguments
            .iter()
            .map(|argument| argument.as_ptr())
            .chain(std::iter::once(std::ptr::null()))
            .collect::<Vec<_>>();
        let code = unsafe { (library.command)(handle, pointers.as_ptr()) };
        if code < 0 {
            let error = format!("could not open the video: {}", library.error_text(code));
            unsafe {
                (library.render_free)(render);
                (library.destroy)(handle);
            }
            return Err(error);
        }

        Ok(Self {
            library,
            handle,
            render,
            texture: None,
            buffer: Vec::new(),
            buffer_offset: 0,
            size: (0, 0),
            force_render: true,
            post_id: post_id.to_owned(),
            created: Instant::now(),
        })
    }

    pub fn post_id(&self) -> &str {
        &self.post_id
    }

    fn get_double(&self, name: &str) -> Option<f64> {
        let name = CString::new(name).ok()?;
        let mut value = 0.0f64;
        let code = unsafe {
            (self.library.get_property)(
                self.handle,
                name.as_ptr(),
                FORMAT_DOUBLE,
                &mut value as *mut f64 as *mut c_void,
            )
        };
        (code >= 0).then_some(value)
    }

    fn get_flag(&self, name: &str) -> Option<bool> {
        let name = CString::new(name).ok()?;
        let mut value: c_int = 0;
        let code = unsafe {
            (self.library.get_property)(
                self.handle,
                name.as_ptr(),
                FORMAT_FLAG,
                &mut value as *mut c_int as *mut c_void,
            )
        };
        (code >= 0).then_some(value != 0)
    }

    fn set_flag(&self, name: &str, value: bool) {
        let Ok(name) = CString::new(name) else {
            return;
        };
        let mut value: c_int = if value { 1 } else { 0 };
        unsafe {
            (self.library.set_property)(
                self.handle,
                name.as_ptr(),
                FORMAT_FLAG,
                &mut value as *mut c_int as *mut c_void,
            );
        }
    }

    fn set_double(&self, name: &str, value: f64) {
        let Ok(name) = CString::new(name) else {
            return;
        };
        let mut value = value;
        unsafe {
            (self.library.set_property)(
                self.handle,
                name.as_ptr(),
                FORMAT_DOUBLE,
                &mut value as *mut f64 as *mut c_void,
            );
        }
    }

    pub fn state(&self) -> PlaybackState {
        PlaybackState {
            time: self.get_double("time-pos").unwrap_or(0.0),
            duration: self.get_double("duration").unwrap_or(0.0),
            paused: self.get_flag("pause").unwrap_or(false),
        }
    }

    pub fn is_finished(&self) -> bool {
        if self.get_flag("eof-reached").unwrap_or(false) {
            return true;
        }
        let idle = self.get_flag("idle-active").unwrap_or(false);
        if !idle {
            return false;
        }
        let time = self.get_double("time-pos").unwrap_or(0.0);
        let duration = self.get_double("duration").unwrap_or(0.0);
        (duration > 0.0 && time >= duration - 0.35)
            || (duration <= 0.0 && self.created.elapsed() > Duration::from_secs(4))
    }

    pub fn set_paused(&self, paused: bool) {
        self.set_flag("pause", paused);
    }

    pub fn seek(&self, seconds: f64) {
        if !seconds.is_finite() {
            return;
        }
        let Ok(path) = CString::new("seek") else {
            return;
        };
        let Ok(value) = CString::new(format!("{seconds}")) else {
            return;
        };
        let Ok(mode) = CString::new("absolute") else {
            return;
        };
        let pointers = [
            path.as_ptr(),
            value.as_ptr(),
            mode.as_ptr(),
            std::ptr::null(),
        ];
        unsafe {
            (self.library.command)(self.handle, pointers.as_ptr());
        }
    }

    pub fn set_volume(&self, volume: f64) {
        self.set_double("volume", volume.clamp(0.0, 100.0));
    }

    pub fn set_muted(&self, muted: bool) {
        self.set_flag("mute", muted);
    }

    pub fn set_captions(&self, captions: bool) {
        self.set_flag("sub-visibility", captions);
    }

    pub fn set_caption_delay(&self, seconds: f64) {
        self.set_double("sub-delay", seconds);
    }

    pub fn frame(
        &mut self,
        ctx: &egui::Context,
        size_points: egui::Vec2,
        pixels_per_point: f32,
    ) -> Option<egui::TextureId> {
        let mut width = (size_points.x * pixels_per_point).round().max(1.0) as usize;
        let mut height = (size_points.y * pixels_per_point).round().max(1.0) as usize;
        let scale = (MAX_FRAME_WIDTH as f32 / width as f32)
            .min(MAX_FRAME_HEIGHT as f32 / height as f32)
            .min(1.0);
        if scale < 1.0 {
            width = ((width as f32 * scale).round() as usize).max(1);
            height = ((height as f32 * scale).round() as usize).max(1);
        }

        let resized = self.size != (width, height);
        if resized {
            self.size = (width, height);
            let length = width * height * 4;
            self.buffer = vec![0u8; length + 64];
            let address = self.buffer.as_ptr() as usize;
            self.buffer_offset = (64 - (address % 64)) % 64;
            let image = egui::ColorImage::filled([width, height], egui::Color32::BLACK);
            self.texture = Some(ctx.load_texture(
                format!("seshat-video-{}-{width}x{height}", self.post_id),
                image,
                egui::TextureOptions::LINEAR,
            ));
            self.force_render = true;
        }

        let update = unsafe { (self.library.render_update)(self.render) };
        if update & RENDER_UPDATE_FRAME != 0 || self.force_render {
            let length = width * height * 4;
            let mut size = [width as c_int, height as c_int];
            let format = b"rgb0\0";
            let mut stride = width * 4;
            let pixels = unsafe { self.buffer.as_mut_ptr().add(self.buffer_offset) };
            let mut params = [
                MpvRenderParam {
                    kind: RENDER_PARAM_SW_SIZE,
                    data: size.as_mut_ptr() as *mut c_void,
                },
                MpvRenderParam {
                    kind: RENDER_PARAM_SW_FORMAT,
                    data: format.as_ptr() as *mut c_void,
                },
                MpvRenderParam {
                    kind: RENDER_PARAM_SW_STRIDE,
                    data: &mut stride as *mut usize as *mut c_void,
                },
                MpvRenderParam {
                    kind: RENDER_PARAM_SW_POINTER,
                    data: pixels as *mut c_void,
                },
                MpvRenderParam {
                    kind: 0,
                    data: std::ptr::null_mut(),
                },
            ];
            let code = unsafe { (self.library.render)(self.render, params.as_mut_ptr()) };
            if code >= 0 {
                self.force_render = false;
                let frame = &mut self.buffer[self.buffer_offset..self.buffer_offset + length];
                for pixel in frame.chunks_exact_mut(4) {
                    pixel[3] = 255;
                }
                let image = egui::ColorImage::from_rgba_unmultiplied([width, height], frame);
                if let Some(texture) = self.texture.as_mut() {
                    texture.set(image, egui::TextureOptions::LINEAR);
                }
            }
        }

        self.texture.as_ref().map(|texture| texture.id())
    }
}

impl Drop for MpvPlayer {
    fn drop(&mut self) {
        unsafe {
            (self.library.render_free)(self.render);
            (self.library.destroy)(self.handle);
        }
    }
}
