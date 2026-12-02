//! Read and sample a user-selected Windows desktop region without saving a screenshot.

use crate::answers::AnswerError;
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Gdi::{
    BitBlt, CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GdiFlush, GetDC,
    ReleaseDC, SelectObject, SetStretchBltMode, StretchBlt, BITMAPINFO, BITMAPINFOHEADER,
    BI_RGB, CAPTUREBLT, DIB_RGB_COLORS, HALFTONE, HBITMAP, HDC, HGDIOBJ, SRCCOPY,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CaptureRegion {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl CaptureRegion {
    pub fn width(self) -> i32 {
        self.right - self.left
    }

    pub fn height(self) -> i32 {
        self.bottom - self.top
    }
}

struct ScreenDcGuard(HDC);
impl Drop for ScreenDcGuard {
    fn drop(&mut self) {
        if !self.0.is_invalid() {
            unsafe {
                ReleaseDC(HWND::default(), self.0);
            }
        }
    }
}

struct MemoryDcGuard(HDC);
impl Drop for MemoryDcGuard {
    fn drop(&mut self) {
        if !self.0.is_invalid() {
            unsafe {
                let _ = DeleteDC(self.0);
            }
        }
    }
}

struct BitmapGuard(HBITMAP);
impl Drop for BitmapGuard {
    fn drop(&mut self) {
        if !self.0.is_invalid() {
            unsafe {
                let _ = DeleteObject(HGDIOBJ(self.0.0));
            }
        }
    }
}

struct SelectedObjectGuard {
    dc: HDC,
    previous: HGDIOBJ,
}
impl Drop for SelectedObjectGuard {
    fn drop(&mut self) {
        if !self.dc.is_invalid() && !self.previous.is_invalid() {
            unsafe {
                SelectObject(self.dc, self.previous);
            }
        }
    }
}

/// Return a 32-bit bottom-up BMP of `(left, top, right, bottom)` in physical desktop pixels.
pub fn capture(region: CaptureRegion) -> Result<Vec<u8>, AnswerError> {
    let width = region.width();
    let height = region.height();
    let area = (width as i64) * (height as i64);
    if width < 40 || height < 40 || width.max(height) > 8192 || area > 12_000_000 {
        return Err(AnswerError::new(
            "Select a smaller area containing one full question and its choices.",
        ));
    }

    let size = (area as usize) * 4;
    let capture_err = || {
        AnswerError::new(
            "Windows could not capture that area. Return to your practice question and try again.",
        )
    };

    unsafe {
        let screen_raw = GetDC(HWND::default());
        if screen_raw.is_invalid() {
            return Err(capture_err());
        }
        let screen = ScreenDcGuard(screen_raw);

        let memory_raw = CreateCompatibleDC(screen.0);
        if memory_raw.is_invalid() {
            return Err(capture_err());
        }
        let memory = MemoryDcGuard(memory_raw);

        let header = BITMAPINFOHEADER {
            biSize: 40,
            biWidth: width,
            biHeight: height,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            biSizeImage: size as u32,
            biXPelsPerMeter: 0,
            biYPelsPerMeter: 0,
            biClrUsed: 0,
            biClrImportant: 0,
        };
        let bmi = BITMAPINFO {
            bmiHeader: header,
            bmiColors: Default::default(),
        };

        let mut address: *mut std::ffi::c_void = std::ptr::null_mut();
        let bitmap_raw =
            CreateDIBSection(screen.0, &bmi, DIB_RGB_COLORS, &mut address, None, 0)
                .map_err(|_| capture_err())?;
        if bitmap_raw.is_invalid() || address.is_null() {
            return Err(capture_err());
        }
        let bitmap = BitmapGuard(bitmap_raw);

        let old = SelectObject(memory.0, HGDIOBJ(bitmap.0 .0));
        if old.is_invalid() || old.0 == (-1isize as *mut std::ffi::c_void) {
            return Err(capture_err());
        }
        let _selected = SelectedObjectGuard {
            dc: memory.0,
            previous: old,
        };

        if BitBlt(
            memory.0,
            0,
            0,
            width,
            height,
            screen.0,
            region.left,
            region.top,
            SRCCOPY | CAPTUREBLT,
        )
        .is_err()
        {
            return Err(capture_err());
        }
        let _ = GdiFlush();

        let pixels = std::slice::from_raw_parts(address as *const u8, size);
        let file_size = (54 + size) as u32;

        let mut bmp = Vec::with_capacity(54 + size);
        bmp.extend_from_slice(b"BM");
        bmp.extend_from_slice(&file_size.to_le_bytes());
        bmp.extend_from_slice(&0u16.to_le_bytes());
        bmp.extend_from_slice(&0u16.to_le_bytes());
        bmp.extend_from_slice(&54u32.to_le_bytes());
        bmp.extend_from_slice(&40u32.to_le_bytes());
        bmp.extend_from_slice(&width.to_le_bytes());
        bmp.extend_from_slice(&height.to_le_bytes());
        bmp.extend_from_slice(&1u16.to_le_bytes());
        bmp.extend_from_slice(&32u16.to_le_bytes());
        bmp.extend_from_slice(&0u32.to_le_bytes());
        bmp.extend_from_slice(&(size as u32).to_le_bytes());
        bmp.extend_from_slice(&0i32.to_le_bytes());
        bmp.extend_from_slice(&0i32.to_le_bytes());
        bmp.extend_from_slice(&0u32.to_le_bytes());
        bmp.extend_from_slice(&0u32.to_le_bytes());
        bmp.extend_from_slice(pixels);

        Ok(bmp)
    }
}

/// Return a coarse luma grid `(columns x rows)` for change detection.
/// Cells whose centre falls inside an ignored screen rectangle become `None`.
pub fn sample(
    region: CaptureRegion,
    columns: usize,
    rows: usize,
    ignore: &[(i32, i32, i32, i32)],
) -> Result<Vec<Option<u8>>, AnswerError> {
    let width = region.width();
    let height = region.height();
    if width < 40 || height < 40 {
        return Err(AnswerError::new(
            "Select a smaller area containing one full question and its choices.",
        ));
    }

    let size = columns * rows * 4;
    let err = || {
        AnswerError::new(
            "Windows could not read that area. Return to your question and try again.",
        )
    };

    let pixels_vec: Vec<u8> = unsafe {
        let screen_raw = GetDC(HWND::default());
        if screen_raw.is_invalid() {
            return Err(err());
        }
        let screen = ScreenDcGuard(screen_raw);

        let memory_raw = CreateCompatibleDC(screen.0);
        if memory_raw.is_invalid() {
            return Err(err());
        }
        let memory = MemoryDcGuard(memory_raw);

        // Negative height keeps rows top-down so ignored cells map directly.
        let header = BITMAPINFOHEADER {
            biSize: 40,
            biWidth: columns as i32,
            biHeight: -(rows as i32),
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            biSizeImage: size as u32,
            biXPelsPerMeter: 0,
            biYPelsPerMeter: 0,
            biClrUsed: 0,
            biClrImportant: 0,
        };
        let bmi = BITMAPINFO {
            bmiHeader: header,
            bmiColors: Default::default(),
        };

        let mut address: *mut std::ffi::c_void = std::ptr::null_mut();
        let bitmap_raw =
            CreateDIBSection(screen.0, &bmi, DIB_RGB_COLORS, &mut address, None, 0)
                .map_err(|_| err())?;
        if bitmap_raw.is_invalid() || address.is_null() {
            return Err(err());
        }
        let bitmap = BitmapGuard(bitmap_raw);

        let old = SelectObject(memory.0, HGDIOBJ(bitmap.0 .0));
        if old.is_invalid() || old.0 == (-1isize as *mut std::ffi::c_void) {
            return Err(err());
        }
        let _selected = SelectedObjectGuard {
            dc: memory.0,
            previous: old,
        };

        let _ = SetStretchBltMode(memory.0, HALFTONE);
        if !StretchBlt(
            memory.0,
            0,
            0,
            columns as i32,
            rows as i32,
            screen.0,
            region.left,
            region.top,
            width,
            height,
            SRCCOPY,
        )
        .as_bool()
        {
            return Err(err());
        }
        let _ = GdiFlush();

        std::slice::from_raw_parts(address as *const u8, size).to_vec()
    };

    let mut cells = Vec::with_capacity(columns * rows);
    for row in 0..rows {
        for col in 0..columns {
            let point_x = region.left + (((col as f64 + 0.5) * width as f64 / columns as f64) as i32);
            let point_y = region.top + (((row as f64 + 0.5) * height as f64 / rows as f64) as i32);
            if ignore
                .iter()
                .any(|&(l, t, r, b)| l <= point_x && point_x < r && t <= point_y && point_y < b)
            {
                cells.push(None);
                continue;
            }
            let idx = (row * columns + col) * 4;
            let blue = pixels_vec[idx] as u32;
            let green = pixels_vec[idx + 1] as u32;
            let red = pixels_vec[idx + 2] as u32;
            let luma = ((red * 299 + green * 587 + blue * 114) / 1000) as u8;
            cells.push(Some(luma));
        }
    }
    Ok(cells)
}

/// Return `(mean_luma_change, fraction_of_cells_changed_clearly)`.
pub fn change_score(first: &[Option<u8>], second: &[Option<u8>], limit: u8) -> (f64, f64) {
    let mut total: u64 = 0;
    let mut changed: u64 = 0;
    let mut count: u64 = 0;

    for (a, b) in first.iter().zip(second.iter()) {
        if let (Some(va), Some(vb)) = (a, b) {
            let delta = va.abs_diff(*vb);
            total += delta as u64;
            if delta >= limit {
                changed += 1;
            }
            count += 1;
        }
    }

    if count < 150 {
        return (0.0, 0.0);
    }
    (total as f64 / count as f64, changed as f64 / count as f64)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn change_score_computes_mean_and_fraction() {
        let mut a = vec![Some(100u8); 200];
        let mut b = vec![Some(100u8); 200];
        for i in 0..20 {
            b[i] = Some(120); // delta = 20 >= 8
        }
        // 10% changed, mean = 2.0
        let (mean, frac) = change_score(&a, &b, 8);
        assert!((mean - 2.0).abs() < 1e-6);
        assert!((frac - 0.1).abs() < 1e-6);

        // Fewer than 150 comparable cells returns zeros
        for i in 0..80 {
            a[i] = None;
        }
        assert_eq!(change_score(&a, &b, 8), (0.0, 0.0));
    }
}
