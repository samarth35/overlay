//! Read a screenshot in memory with the bundled Tesseract runtime.

use crate::answers::AnswerError;
use std::ffi::{c_char, c_float, c_int, c_void, CStr};
use std::fs;
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use windows::core::{PCSTR, PCWSTR};
use windows::Win32::Foundation::{FreeLibrary, HMODULE};
use windows::Win32::System::LibraryLoader::{
    AddDllDirectory, GetProcAddress, LoadLibraryExW, RemoveDllDirectory,
    SetDefaultDllDirectories, LOAD_LIBRARY_SEARCH_DEFAULT_DIRS, LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR,
    LOAD_LIBRARY_SEARCH_USER_DIRS,
};

fn find_runtime_dir() -> Option<PathBuf> {
    let mut candidates = Vec::new();
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            candidates.push(dir.join("ocr_runtime"));
            candidates.push(dir.join("assets").join("ocr_runtime"));
        }
    }
    if let Ok(cwd) = std::env::current_dir() {
        candidates.push(cwd.join("ocr_runtime"));
        candidates.push(cwd.join("assets").join("ocr_runtime"));
    }
    candidates
        .into_iter()
        .find(|p| p.join("tessdata").join("eng.traineddata").is_file())
}

pub fn available() -> bool {
    cfg!(target_arch = "x86_64") && find_runtime_dir().is_some()
}

fn loader_path(path: &Path) -> String {
    let abs = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let value = abs.to_string_lossy();
    if value.starts_with(r"\\?\") {
        value.into_owned()
    } else if let Some(rest) = value.strip_prefix(r"\\") {
        format!(r"\\?\UNC\{rest}")
    } else {
        format!(r"\\?\{value}")
    }
}

fn to_wide_null(s: &str) -> Vec<u16> {
    std::ffi::OsStr::new(s)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect()
}

pub fn dark_background(image: &[u8], width: i32, height: i32) -> bool {
    if image.len() < 54 || width <= 0 || height <= 0 {
        return false;
    }
    let offset = u32::from_le_bytes(image[10..14].try_into().unwrap_or([0; 4])) as usize;
    let w = width as usize;
    let h = height as usize;
    let y_step = (h / 16).max(1);
    let x_step = (w / 16).max(1);

    let mut dark = 0usize;
    let mut total = 0usize;
    for y in (0..h).step_by(y_step) {
        for x in (0..w).step_by(x_step) {
            let idx = offset + (y * w + x) * 4 + 1;
            if let Some(&green) = image.get(idx) {
                if green < 128 {
                    dark += 1;
                }
                total += 1;
            }
        }
    }
    total > 0 && (dark as f64) > (total as f64) * 0.75
}

struct DllDirectoryCookie(*mut c_void);
impl Drop for DllDirectoryCookie {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                let _ = RemoveDllDirectory(self.0);
            }
        }
    }
}

struct LibraryHandle(HMODULE);
impl Drop for LibraryHandle {
    fn drop(&mut self) {
        if !self.0.is_invalid() {
            unsafe {
                let _ = FreeLibrary(self.0);
            }
        }
    }
}

fn find_dll(libs_dir: &Path, prefix: &str) -> Option<PathBuf> {
    let entries = fs::read_dir(libs_dir).ok()?;
    for entry in entries.flatten() {
        let path = entry.path();
        if let Some(name) = path.file_name().and_then(|n| n.to_str()) {
            let lower = name.to_ascii_lowercase();
            if lower.starts_with(prefix) && lower.ends_with(".dll") {
                return Some(path);
            }
        }
    }
    None
}

unsafe fn proc_ptr<T>(module: HMODULE, symbol: &[u8]) -> Result<T, AnswerError> {
    let addr = GetProcAddress(module, PCSTR::from_raw(symbol.as_ptr())).ok_or_else(|| {
        AnswerError::new(
            "Could not load local Tesseract. Extract the whole ZIP again or use Vision mode.",
        )
    })?;
    Ok(std::mem::transmute_copy(&addr))
}

struct PixGuard {
    ptr: *mut c_void,
    destroy: unsafe extern "C" fn(*mut *mut c_void),
}

impl PixGuard {
    fn new(ptr: *mut c_void, destroy: unsafe extern "C" fn(*mut *mut c_void)) -> Self {
        Self { ptr, destroy }
    }
}

impl Drop for PixGuard {
    fn drop(&mut self) {
        if !self.ptr.is_null() {
            unsafe {
                (self.destroy)(&mut self.ptr);
            }
        }
    }
}

struct EngineGuard {
    ptr: *mut c_void,
    delete: unsafe extern "C" fn(*mut c_void),
}

impl Drop for EngineGuard {
    fn drop(&mut self) {
        if !self.ptr.is_null() {
            unsafe {
                (self.delete)(self.ptr);
            }
        }
    }
}

struct TessTextGuard {
    ptr: *mut c_char,
    free: unsafe extern "C" fn(*mut c_char),
}

impl Drop for TessTextGuard {
    fn drop(&mut self) {
        if !self.ptr.is_null() {
            unsafe {
                (self.free)(self.ptr);
            }
        }
    }
}

pub fn read_tesseract(image: &[u8]) -> Result<String, AnswerError> {
    if !cfg!(target_arch = "x86_64") {
        return Err(AnswerError::new(
            "Local Tesseract needs 64-bit x86 Windows and the full extracted ZIP. Use Vision mode instead.",
        ));
    }

    let runtime = find_runtime_dir().ok_or_else(|| {
        AnswerError::new(
            "Local Tesseract needs the full extracted ZIP with ocr_runtime. Use Vision mode instead.",
        )
    })?;
    let libraries = runtime.join("tesserocr.libs");
    let model_path = runtime.join("tessdata").join("eng.traineddata");

    let tesseract_dll = find_dll(&libraries, "tesseract").ok_or_else(|| {
        AnswerError::new(
            "Could not load local Tesseract. Extract the whole ZIP again or use Vision mode.",
        )
    })?;
    let leptonica_dll = find_dll(&libraries, "leptonica").ok_or_else(|| {
        AnswerError::new(
            "Could not load local Tesseract. Extract the whole ZIP again or use Vision mode.",
        )
    })?;

    let load_err = || {
        AnswerError::new(
            "Could not load local Tesseract. Extract the whole ZIP again or use Vision mode.",
        )
    };

    let model = fs::read(&model_path).map_err(|_| {
        AnswerError::new(
            "Tesseract could not load its English model. Extract the whole ZIP again.",
        )
    })?;

    unsafe {
        let _ = SetDefaultDllDirectories(
            LOAD_LIBRARY_SEARCH_DEFAULT_DIRS | LOAD_LIBRARY_SEARCH_USER_DIRS,
        );
        let libs_wide = to_wide_null(&loader_path(&libraries));
        let cookie = AddDllDirectory(PCWSTR::from_raw(libs_wide.as_ptr()));
        let _cookie_guard = DllDirectoryCookie(cookie);

        let flags = LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR
            | LOAD_LIBRARY_SEARCH_DEFAULT_DIRS
            | LOAD_LIBRARY_SEARCH_USER_DIRS;

        let tess_wide = to_wide_null(&loader_path(&tesseract_dll));
        let tess_mod =
            LoadLibraryExW(PCWSTR::from_raw(tess_wide.as_ptr()), None, flags).map_err(|_| load_err())?;
        let _tess_guard = LibraryHandle(tess_mod);

        let lep_wide = to_wide_null(&loader_path(&leptonica_dll));
        let lep_mod =
            LoadLibraryExW(PCWSTR::from_raw(lep_wide.as_ptr()), None, flags).map_err(|_| load_err())?;
        let _lep_guard = LibraryHandle(lep_mod);

        type FnCreate = unsafe extern "C" fn() -> *mut c_void;
        type FnInit5 = unsafe extern "C" fn(
            *mut c_void,
            *const u8,
            c_int,
            *const c_char,
            c_int,
            *const *const c_char,
            c_int,
            *const *const c_char,
            *const *const c_char,
            usize,
            c_int,
        ) -> c_int;
        type FnDelete = unsafe extern "C" fn(*mut c_void);
        type FnSetPsm = unsafe extern "C" fn(*mut c_void, c_int);
        type FnSetImage2 = unsafe extern "C" fn(*mut c_void, *mut c_void);
        type FnSetDpi = unsafe extern "C" fn(*mut c_void, c_int);
        type FnGetText = unsafe extern "C" fn(*mut c_void) -> *mut c_char;
        type FnFreeText = unsafe extern "C" fn(*mut c_char);
        type FnReadBmp = unsafe extern "C" fn(*const u8, usize) -> *mut c_void;
        type FnDestroyPix = unsafe extern "C" fn(*mut *mut c_void);
        type FnConvertTo8 = unsafe extern "C" fn(*mut c_void, c_int) -> *mut c_void;
        type FnInvert = unsafe extern "C" fn(*mut c_void, *mut c_void) -> *mut c_void;
        type FnScale = unsafe extern "C" fn(*mut c_void, c_float, c_float) -> *mut c_void;

        let create: FnCreate = proc_ptr(tess_mod, b"TessBaseAPICreate\0")?;
        let init5: FnInit5 = proc_ptr(tess_mod, b"TessBaseAPIInit5\0")?;
        let delete: FnDelete = proc_ptr(tess_mod, b"TessBaseAPIDelete\0")?;
        let set_psm: FnSetPsm = proc_ptr(tess_mod, b"TessBaseAPISetPageSegMode\0")?;
        let set_image: FnSetImage2 = proc_ptr(tess_mod, b"TessBaseAPISetImage2\0")?;
        let set_dpi: FnSetDpi = proc_ptr(tess_mod, b"TessBaseAPISetSourceResolution\0")?;
        let get_text: FnGetText = proc_ptr(tess_mod, b"TessBaseAPIGetUTF8Text\0")?;
        let free_text: FnFreeText = proc_ptr(tess_mod, b"TessDeleteText\0")?;

        let read_bmp: FnReadBmp = proc_ptr(lep_mod, b"pixReadMemBmp\0")?;
        let free_pix: FnDestroyPix = proc_ptr(lep_mod, b"pixDestroy\0")?;
        let grayscale: FnConvertTo8 = proc_ptr(lep_mod, b"pixConvertTo8\0")?;
        let invert: FnInvert = proc_ptr(lep_mod, b"pixInvert\0")?;
        let scale_pix: FnScale = proc_ptr(lep_mod, b"pixScale\0")?;

        let engine_raw = create();
        if engine_raw.is_null() {
            return Err(AnswerError::new("Could not create the local OCR engine."));
        }
        let engine = EngineGuard {
            ptr: engine_raw,
            delete,
        };

        // Pass model bytes directly so Unicode extraction paths work reliably.
        let default_oem = 3; // OEM_DEFAULT
        if init5(
            engine.ptr,
            model.as_ptr(),
            model.len() as c_int,
            c"eng".as_ptr(),
            default_oem,
            std::ptr::null(),
            0,
            std::ptr::null(),
            std::ptr::null(),
            0,
            0,
        ) != 0
        {
            return Err(AnswerError::new(
                "Tesseract could not load its English model. Extract the whole ZIP again.",
            ));
        }

        let pixels = PixGuard::new(read_bmp(image.as_ptr(), image.len()), free_pix);
        if pixels.ptr.is_null() {
            return Err(AnswerError::new(
                "Tesseract could not read the captured image.",
            ));
        }

        if image.len() < 26 {
            return Err(AnswerError::new(
                "Tesseract could not read the captured image.",
            ));
        }
        let width = i32::from_le_bytes(image[18..22].try_into().unwrap());
        let height = i32::from_le_bytes(image[22..26].try_into().unwrap());

        let gray = PixGuard::new(grayscale(pixels.ptr, 0), free_pix);
        if !gray.ptr.is_null() && dark_background(image, width, height) {
            invert(gray.ptr, gray.ptr);
        }

        let base_for_scale = if !gray.ptr.is_null() {
            gray.ptr
        } else {
            pixels.ptr
        };
        let scaled = if (width as i64) * (height as i64) <= 1_500_000 && width.max(height) <= 1600
        {
            PixGuard::new(scale_pix(base_for_scale, 2.0, 2.0), free_pix)
        } else {
            PixGuard::new(std::ptr::null_mut(), free_pix)
        };

        let active_pix = if !scaled.ptr.is_null() {
            scaled.ptr
        } else {
            base_for_scale
        };

        set_psm(engine.ptr, 6);
        set_image(engine.ptr, active_pix);
        set_dpi(engine.ptr, if !scaled.ptr.is_null() { 192 } else { 96 });

        let text_guard = TessTextGuard {
            ptr: get_text(engine.ptr),
            free: free_text,
        };

        let question = if !text_guard.ptr.is_null() {
            CStr::from_ptr(text_guard.ptr)
                .to_string_lossy()
                .trim()
                .to_string()
        } else {
            String::new()
        };

        if question.is_empty() {
            return Err(AnswerError::new(
                "No text found. Select the full question and its choices, or zoom in and try again.",
            ));
        }
        Ok(question)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_solid_bmp(width: i32, height: i32, bgr: [u8; 3]) -> Vec<u8> {
        let size = (width * height * 4) as usize;
        let mut bmp = Vec::with_capacity(54 + size);
        bmp.extend_from_slice(b"BM");
        bmp.extend_from_slice(&((54 + size) as u32).to_le_bytes());
        bmp.extend_from_slice(&0u32.to_le_bytes());
        bmp.extend_from_slice(&54u32.to_le_bytes());
        bmp.extend_from_slice(&40u32.to_le_bytes());
        bmp.extend_from_slice(&width.to_le_bytes());
        bmp.extend_from_slice(&height.to_le_bytes());
        bmp.extend_from_slice(&1u16.to_le_bytes());
        bmp.extend_from_slice(&32u16.to_le_bytes());
        bmp.extend_from_slice(&0u32.to_le_bytes());
        bmp.extend_from_slice(&(size as u32).to_le_bytes());
        bmp.extend_from_slice(&0u64.to_le_bytes());
        bmp.extend_from_slice(&0u64.to_le_bytes());
        for _ in 0..(width * height) {
            bmp.extend_from_slice(&[bgr[0], bgr[1], bgr[2], 255]);
        }
        bmp
    }

    #[test]
    fn detects_dark_and_light_backgrounds() {
        let dark = make_solid_bmp(32, 32, [20, 20, 20]);
        assert!(dark_background(&dark, 32, 32));
        let light = make_solid_bmp(32, 32, [240, 240, 240]);
        assert!(!dark_background(&light, 32, 32));
    }
}
