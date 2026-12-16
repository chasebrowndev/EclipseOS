// SPDX-License-Identifier: AGPL-3.0-only
//! Handles over the FreeType calls the generators make.
//!
//! Each method is one FreeType call with the arguments the C generators
//! passed. The checked-in atlases are compiled into the compositor and must
//! come out byte-for-byte the same, so nothing here hints, rounds or scales
//! on its own: the callers keep the C arithmetic.

use anyhow::{bail, Result};
use freetype::freetype_sys as ffi;
use std::ffi::CString;
use std::os::unix::ffi::OsStrExt;
use std::path::Path;
use std::ptr;

pub use ffi::{FT_Pos, FT_Size_Metrics};

/// A rendered glyph bitmap: `left` px right of the pen, `top` px above the
/// baseline, and `w * h` coverage bytes, row-major, top row first.
pub struct Bitmap {
    pub left: i32,
    pub top: i32,
    pub w: i32,
    pub h: i32,
    pub buf: Vec<u8>,
}

pub struct Library(ffi::FT_Library);

impl Library {
    pub fn new() -> Result<Self> {
        let mut lib = ptr::null_mut();
        if unsafe { ffi::FT_Init_FreeType(&mut lib) } != 0 {
            bail!("FT_Init_FreeType failed");
        }
        Ok(Library(lib))
    }
}

impl Drop for Library {
    fn drop(&mut self) {
        unsafe { ffi::FT_Done_FreeType(self.0) };
    }
}

pub struct Face {
    face: ffi::FT_Face,
}

impl Face {
    pub fn open(lib: &Library, path: &Path) -> Result<Self> {
        let c = CString::new(path.as_os_str().as_bytes())?;
        let mut face = ptr::null_mut();
        if unsafe { ffi::FT_New_Face(lib.0, c.as_ptr(), 0, &mut face) } != 0 {
            bail!("cannot open {}", path.display());
        }
        Ok(Face { face })
    }

    /// Glyph index of `cp` in this face, 0 when the face lacks it.
    pub fn char_index(&self, cp: u64) -> u32 {
        unsafe { ffi::FT_Get_Char_Index(self.face, cp) }
    }

    pub fn set_char_size(&self, char_height: ffi::FT_F26Dot6) {
        unsafe { ffi::FT_Set_Char_Size(self.face, 0, char_height, 72, 72) };
    }

    pub fn set_pixel_sizes(&self, px: u32) {
        unsafe { ffi::FT_Set_Pixel_Sizes(self.face, 0, px) };
    }

    pub fn units_per_em(&self) -> u16 {
        unsafe { (*self.face).units_per_EM }
    }

    pub fn ascender(&self) -> i16 {
        unsafe { (*self.face).ascender }
    }

    pub fn descender(&self) -> i16 {
        unsafe { (*self.face).descender }
    }

    /// The face's size metrics for the current pixel size (26.6 units).
    pub fn size_metrics(&self) -> FT_Size_Metrics {
        unsafe { (*(*self.face).size).metrics }
    }

    /// `FT_Load_Char` with `flags`; false on failure.
    pub fn load_char(&self, cp: u64, flags: i32) -> bool {
        unsafe { ffi::FT_Load_Char(self.face, cp, flags) == 0 }
    }

    /// Horizontal advance of the last loaded glyph, in font units under NO_SCALE.
    pub fn glyph_hori_advance(&self) -> FT_Pos {
        unsafe { (*(*self.face).glyph).metrics.horiAdvance }
    }

    /// Unhinted linear advance of the last loaded glyph, 16.16 pixels.
    pub fn glyph_linear_advance(&self) -> i64 {
        unsafe { (*(*self.face).glyph).linearHoriAdvance }
    }

    /// Control box of the last loaded glyph's outline.
    pub fn glyph_cbox(&self) -> (FT_Pos, FT_Pos, FT_Pos, FT_Pos) {
        let mut bb = ffi::FT_BBox {
            xMin: 0,
            yMin: 0,
            xMax: 0,
            yMax: 0,
        };
        unsafe { ffi::FT_Outline_Get_CBox(&(*(*self.face).glyph).outline, &mut bb) };
        (bb.xMin, bb.yMin, bb.xMax, bb.yMax)
    }

    /// `FT_Outline_EmboldenXY` then `FT_Outline_Translate` on the glyph slot.
    pub fn embolden_translate(&self, embolden: FT_Pos, dx: FT_Pos, dy: FT_Pos) {
        unsafe {
            let outline = &mut (*(*self.face).glyph).outline;
            ffi::FT_Outline_EmboldenXY(outline, embolden, 0);
            ffi::FT_Outline_Translate(outline, dx, dy);
        }
    }

    /// `FT_Outline_Translate` only.
    pub fn translate(&self, dx: FT_Pos, dy: FT_Pos) {
        unsafe { ffi::FT_Outline_Translate(&(*(*self.face).glyph).outline, dx, dy) };
    }

    /// `FT_Render_Glyph` on the loaded glyph, copied out of the slot.
    pub fn render(&self, mode: ffi::FT_Render_Mode) -> Result<Bitmap> {
        unsafe {
            let slot = (*self.face).glyph;
            if ffi::FT_Render_Glyph(slot, mode) != 0 {
                bail!("FT_Render_Glyph failed");
            }
            Ok(copy_bitmap(
                &(*slot).bitmap,
                (*slot).bitmap_left,
                (*slot).bitmap_top,
            ))
        }
    }

    /// The loaded glyph's own bitmap (after `FT_LOAD_RENDER`), copied out.
    pub fn slot_bitmap(&self) -> Bitmap {
        unsafe {
            let slot = (*self.face).glyph;
            copy_bitmap(&(*slot).bitmap, (*slot).bitmap_left, (*slot).bitmap_top)
        }
    }
}

impl Drop for Face {
    fn drop(&mut self) {
        unsafe { ffi::FT_Done_Face(self.face) };
    }
}

/// Copy a FreeType bitmap row by row, honouring its pitch.
unsafe fn copy_bitmap(s: &ffi::FT_Bitmap, left: i32, top: i32) -> Bitmap {
    let (w, h) = (s.width as usize, s.rows as usize);
    let mut buf = vec![0u8; w * h];
    for y in 0..h {
        let src = s.buffer.offset(y as isize * s.pitch as isize);
        std::ptr::copy_nonoverlapping(src, buf[y * w..].as_mut_ptr(), w);
    }
    Bitmap {
        left,
        top,
        w: w as i32,
        h: h as i32,
        buf,
    }
}
