//! Однострочные текстовые поля, рисуемые в backbuffer (без нативных EDIT).

use std::ffi::c_void;
use std::ptr;

use super::draw::{Font, G, TextFlags};
use super::Rect;
use super::theme;

/// Однострочное поле ввода. `caret`/`anchor` — байтовые индексы в `text`
/// (всегда на границе символа UTF-8).
#[derive(Clone, Debug, Default)]
pub struct TextField {
    pub text: String,
    pub caret: usize,
    pub anchor: Option<usize>,
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

impl TextField {
    pub fn new(text: &str) -> Self {
        TextField {
            text: text.to_string(),
            caret: text.len(),
            anchor: None,
        }
    }

    pub fn clear(&mut self) {
        self.text.clear();
        self.caret = 0;
        self.anchor = None;
    }

    pub fn set_text(&mut self, s: &str) {
        self.text = s.to_string();
        self.caret = self.text.len();
        self.anchor = None;
    }

    fn clamp(&self, idx: usize) -> usize {
        let mut i = idx.min(self.text.len());
        while i > 0 && !self.text.is_char_boundary(i) {
            i -= 1;
        }
        i
    }

    fn prev_boundary(&self, idx: usize) -> usize {
        let i = self.clamp(idx);
        if i == 0 {
            return 0;
        }
        let mut j = i - 1;
        while j > 0 && !self.text.is_char_boundary(j) {
            j -= 1;
        }
        j
    }

    fn next_boundary(&self, idx: usize) -> usize {
        let i = self.clamp(idx);
        if i >= self.text.len() {
            return self.text.len();
        }
        let ch = self.text[i..].chars().next().unwrap();
        i + ch.len_utf8()
    }

    /// Выделение как (start, end) с start <= end, если anchor != caret.
    pub fn sel_range(&self) -> Option<(usize, usize)> {
        let a = self.clamp(self.anchor?);
        let c = self.clamp(self.caret);
        if a == c {
            None
        } else if a < c {
            Some((a, c))
        } else {
            Some((c, a))
        }
    }

    /// Строка выделения (для copy/cut), пустая если нет выделения.
    pub fn selected(&self) -> &str {
        match self.sel_range() {
            Some((a, b)) => &self.text[a..b],
            None => "",
        }
    }

    fn replace_range(&mut self, start: usize, end: usize, s: &str) {
        self.text.replace_range(start..end, s);
        self.caret = start + s.len();
        self.anchor = None;
    }

    /// Вставить строку вместо выделения; caret встаёт в конец вставки, anchor=None.
    pub fn insert(&mut self, s: &str) {
        // Многострочный буфер в однострочном поле: переводы строк и табы
        // превращаются в пробелы (CRLF — один пробел).
        let mut clean = String::with_capacity(s.len());
        let mut chars = s.chars().peekable();
        while let Some(ch) = chars.next() {
            match ch {
                '\r' => {
                    if chars.peek() == Some(&'\n') {
                        chars.next();
                    }
                    clean.push(' ');
                }
                '\n' | '\t' => clean.push(' '),
                _ => clean.push(ch),
            }
        }
        if let Some((a, b)) = self.sel_range() {
            self.replace_range(a, b, &clean);
        } else {
            let c = self.clamp(self.caret);
            self.replace_range(c, c, &clean);
        }
    }

    /// Удалить выделение или символ слева от каретки. true — текст изменился.
    pub fn backspace(&mut self) -> bool {
        if let Some((a, b)) = self.sel_range() {
            self.replace_range(a, b, "");
            return true;
        }
        let c = self.clamp(self.caret);
        if c == 0 {
            self.anchor = None;
            return false;
        }
        let p = self.prev_boundary(c);
        self.replace_range(p, c, "");
        true
    }

    /// Удалить выделение или символ справа от каретки. true — текст изменился.
    pub fn delete(&mut self) -> bool {
        if let Some((a, b)) = self.sel_range() {
            self.replace_range(a, b, "");
            return true;
        }
        let c = self.clamp(self.caret);
        if c >= self.text.len() {
            self.anchor = None;
            return false;
        }
        let n = self.next_boundary(c);
        self.replace_range(c, n, "");
        true
    }

    fn move_to(&mut self, target: usize, shift: bool) {
        let target = self.clamp(target);
        if shift {
            if self.anchor.is_none() {
                self.anchor = Some(self.clamp(self.caret));
            }
        } else {
            self.anchor = None;
        }
        self.caret = target;
    }

    pub fn move_left(&mut self, shift: bool) {
        if !shift {
            if let Some((a, _)) = self.sel_range() {
                self.caret = a;
                self.anchor = None;
                return;
            }
        }
        let t = self.prev_boundary(self.caret);
        self.move_to(t, shift);
    }

    pub fn move_right(&mut self, shift: bool) {
        if !shift {
            if let Some((_, b)) = self.sel_range() {
                self.caret = b;
                self.anchor = None;
                return;
            }
        }
        let t = self.next_boundary(self.caret);
        self.move_to(t, shift);
    }

    pub fn move_home(&mut self, shift: bool) {
        self.move_to(0, shift);
    }

    pub fn move_end(&mut self, shift: bool) {
        self.move_to(self.text.len(), shift);
    }

    // Ctrl+←: до границы предыдущего слова/пробела.
    pub fn move_word_left(&mut self, shift: bool) {
        let mut i = self.clamp(self.caret);
        while i > 0 {
            let p = self.prev_boundary(i);
            let ch = self.text[p..i].chars().next().unwrap_or(' ');
            if is_word(ch) {
                break;
            }
            i = p;
        }
        while i > 0 {
            let p = self.prev_boundary(i);
            let ch = self.text[p..i].chars().next().unwrap_or(' ');
            if !is_word(ch) {
                break;
            }
            i = p;
        }
        self.move_to(i, shift);
    }

    // Ctrl+→: до начала следующего слова.
    pub fn move_word_right(&mut self, shift: bool) {
        let len = self.text.len();
        let mut i = self.clamp(self.caret);
        while i < len {
            let ch = self.text[i..].chars().next().unwrap();
            if !is_word(ch) {
                break;
            }
            i += ch.len_utf8();
        }
        while i < len {
            let ch = self.text[i..].chars().next().unwrap();
            if is_word(ch) {
                break;
            }
            i += ch.len_utf8();
        }
        self.move_to(i, shift);
    }

    pub fn select_all(&mut self) {
        if self.text.is_empty() {
            self.anchor = None;
            self.caret = 0;
        } else {
            self.anchor = Some(0);
            self.caret = self.text.len();
        }
    }

    /// Снять выделение (anchor = None), каретку не двигать.
    pub fn deselect(&mut self) {
        self.anchor = None;
    }
}

const CF_UNICODETEXT: u32 = 13;
const GMEM_MOVEABLE: u32 = 0x0002;

#[link(name = "user32")]
extern "system" {
    fn OpenClipboard(hwnd: *mut c_void) -> i32;
    fn CloseClipboard() -> i32;
    fn EmptyClipboard() -> i32;
    fn IsClipboardFormatAvailable(format: u32) -> i32;
    fn GetClipboardData(format: u32) -> *mut c_void;
    fn SetClipboardData(format: u32, mem: *mut c_void) -> *mut c_void;
}

#[link(name = "kernel32")]
extern "system" {
    fn GlobalAlloc(flags: u32, bytes: usize) -> *mut c_void;
    fn GlobalLock(mem: *mut c_void) -> *mut c_void;
    fn GlobalUnlock(mem: *mut c_void) -> i32;
    fn GlobalFree(mem: *mut c_void) -> *mut c_void;
}

/// Текст из буфера обмена Windows (CF_UNICODETEXT) или None.
pub fn clipboard_get() -> Option<String> {
    unsafe {
        if IsClipboardFormatAvailable(CF_UNICODETEXT) == 0 {
            return None;
        }
        if OpenClipboard(ptr::null_mut()) == 0 {
            return None;
        }
        let out = (|| {
            let h = GetClipboardData(CF_UNICODETEXT);
            if h.is_null() {
                return None;
            }
            let p = GlobalLock(h) as *const u16;
            if p.is_null() {
                return None;
            }
            let mut len = 0usize;
            while len < 1_000_000 && *p.add(len) != 0 {
                len += 1;
            }
            let slice = std::slice::from_raw_parts(p, len);
            let text = String::from_utf16_lossy(slice);
            GlobalUnlock(h);
            Some(text)
        })();
        CloseClipboard();
        out
    }
}

/// Положить текст в буфер обмена Windows (CF_UNICODETEXT).
pub fn clipboard_set(s: &str) {
    let wide: Vec<u16> = s.encode_utf16().chain(std::iter::once(0)).collect();
    let bytes = wide.len() * std::mem::size_of::<u16>();
    unsafe {
        let h = GlobalAlloc(GMEM_MOVEABLE, bytes);
        if h.is_null() {
            return;
        }
        if OpenClipboard(ptr::null_mut()) == 0 {
            GlobalFree(h);
            return;
        }
        EmptyClipboard();
        let p = GlobalLock(h);
        if p.is_null() {
            GlobalFree(h);
            CloseClipboard();
            return;
        }
        ptr::copy_nonoverlapping(wide.as_ptr() as *const u8, p as *mut u8, bytes);
        GlobalUnlock(h);
        if SetClipboardData(CF_UNICODETEXT, h).is_null() {
            GlobalFree(h);
        }
        CloseClipboard();
    }
}

/// Видна ли каретка в фокусе: первые 600 мс после ввода/фокуса — всегда
/// (не мигает, пока пользователь печатает), дальше мигает с периодом 530 мс.
pub fn caret_visible(since_edit_ms: u64) -> bool {
    since_edit_ms < 600 || ((since_edit_ms - 600) / 530) % 2 == 0
}

/// Как рисовать поле.
pub struct FieldLook<'a> {
    pub placeholder: &'a str,
    pub secret: bool,
    pub focused: bool,
    pub radius: f32,
    pub caret_visible: bool,
    pub pad: i32,
    pub dpi: u32,
}

fn display_prefix(field: &TextField, upto_byte: usize, secret: bool) -> String {
    let upto = field.clamp(upto_byte);
    let chars = field.text[..upto].chars().count();
    if secret {
        "•".repeat(chars)
    } else {
        field.text[..upto].to_string()
    }
}

/// Рисует поле в backbuffer: фон CARD, рамка BORDER (в фокусе — ACCENT),
/// текст или подсказка TEXT_DIM, выделение, каретка. Горизонтальную
/// прокрутку текста считает сама, чтобы каретка всегда была видна.
pub fn paint_field(g: &G, r: Rect, field: &TextField, font: &Font, look: &FieldLook) {
    let s = |v: i32| theme::s(v, look.dpi);
    let scale = look.dpi as f32 / 96.0;
    g.fill_round(r, look.radius, theme::CARD);
    g.stroke_round(
        r,
        look.radius,
        if look.focused { theme::ACCENT } else { theme::BORDER },
        if look.focused { 1.5 * scale } else { scale },
    );

    let pad = look.pad;
    let inner = Rect::new(r.x + pad, r.y, (r.w - 2 * pad).max(1), r.h);
    let display: String = if look.secret {
        "•".repeat(field.text.chars().count())
    } else {
        field.text.clone()
    };

    let (tw, _th) = g.measure_text(&display, font);
    let caret_byte = field.clamp(field.caret);
    let caret_prefix = display_prefix(field, caret_byte, look.secret);
    let caret_px = g.measure_text(&caret_prefix, font).0;
    let scroll = if look.focused {
        (caret_px + pad as f32 - inner.w as f32).max(0.0)
    } else {
        0.0
    };

    let state = g.save_state();
    g.clip(inner);
    if field.text.is_empty() {
        if !look.placeholder.is_empty() {
            g.text(
                look.placeholder,
                font,
                inner,
                theme::TEXT_DIM,
                TextFlags::LEFT | TextFlags::VCENTER | TextFlags::ELLIPSIS,
            );
        }
    } else {
        let py = s(5);
        if look.focused {
            if let Some((a, b)) = field.sel_range() {
                let pa = display_prefix(field, a, look.secret);
                let pb = display_prefix(field, b, look.secret);
                let xa = inner.x as f32 - scroll + g.measure_text(&pa, font).0;
                let xb = inner.x as f32 - scroll + g.measure_text(&pb, font).0;
                g.fill_rect(
                    Rect::new(
                        xa.round() as i32,
                        r.y + py,
                        (xb - xa).round().max(1.0) as i32,
                        (r.h - 2 * py).max(1),
                    ),
                    theme::mix(theme::CARD, theme::ACCENT, 0.35),
                );
            }
        }
        g.text(
            &display,
            font,
            Rect::new(
                inner.x - scroll.round() as i32,
                r.y,
                tw.ceil() as i32 + 8,
                r.h,
            ),
            theme::TEXT,
            TextFlags::LEFT | TextFlags::VCENTER,
        );
    }
    if look.focused && look.caret_visible {
        let cx = inner.x as f32 - scroll + caret_px;
        let cw = s(2).max(1);
        let top = s(7);
        g.fill_rect(
            Rect::new(
                cx.round() as i32,
                r.y + top,
                cw,
                (r.h - 2 * top).max(2),
            ),
            theme::TEXT,
        );
    }
    g.restore_state(state);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typing_resonance_and_deleting() {
        let mut f = TextField::default();
        for ch in "resonance".chars() {
            f.insert(&ch.to_string());
        }
        assert_eq!(f.text, "resonance");
        assert_eq!(f.caret, 9);
        assert!(f.backspace());
        assert_eq!(f.text, "resonanc");
        assert!(!f.delete());
        f.move_home(false);
        assert!(f.delete());
        assert_eq!(f.text, "esonanc");
    }

    #[test]
    fn cyrillic_utf8_boundaries_are_kept() {
        let mut f = TextField::new("привет");
        assert!(f.backspace());
        assert_eq!(f.text, "приве");
        f.move_home(false);
        assert!(f.delete());
        assert_eq!(f.text, "риве");
        f.move_end(false);
        assert!(f.backspace());
        assert_eq!(f.text, "рив");
        assert!(std::str::from_utf8(f.text.as_bytes()).is_ok());
    }

    #[test]
    fn selection_is_replaced_on_input() {
        let mut f = TextField::new("hello world");
        f.move_home(false);
        f.move_right(true);
        f.move_right(true);
        f.move_right(true);
        f.move_right(true);
        f.move_right(true);
        assert_eq!(f.sel_range(), Some((0, 5)));
        assert_eq!(f.selected(), "hello");
        f.insert("привет");
        assert_eq!(f.text, "привет world");
        assert_eq!(f.caret, "привет".len());
        assert_eq!(f.anchor, None);
        f.select_all();
        assert_eq!(f.selected(), "привет world");
        f.insert("");
        assert_eq!(f.text, "");
        assert_eq!(f.caret, 0);
    }

    #[test]
    fn shift_home_end_and_arrows() {
        let mut f = TextField::new("abcdef");
        f.move_left(true);
        assert_eq!(f.sel_range(), Some((5, 6)));
        f.move_left(true);
        assert_eq!(f.sel_range(), Some((4, 6)));
        f.move_left(false);
        assert_eq!(f.caret, 4);
        assert_eq!(f.sel_range(), None);
        f.move_right(true);
        f.move_right(true);
        assert_eq!(f.sel_range(), Some((4, 6)));
        f.move_right(false);
        assert_eq!(f.caret, 6);
        f.move_home(true);
        assert_eq!(f.sel_range(), Some((0, 6)));
        f.move_end(false);
        assert_eq!(f.caret, 6);
        assert_eq!(f.sel_range(), None);
        f.move_home(false);
        assert_eq!(f.caret, 0);
    }

    #[test]
    fn ctrl_arrows_jump_by_words() {
        let mut f = TextField::new("hello big_world 42");
        f.move_home(false);
        f.move_word_right(false);
        assert_eq!(&f.text[..f.caret], "hello ");
        f.move_word_right(false);
        assert_eq!(&f.text[..f.caret], "hello big_world ");
        f.move_word_right(false);
        assert_eq!(f.caret, f.text.len());
        f.move_word_left(false);
        assert_eq!(&f.text[..f.caret], "hello big_world ");
        f.move_word_left(false);
        assert_eq!(&f.text[..f.caret], "hello ");
        f.move_word_left(false);
        assert_eq!(f.caret, 0);
        f.move_word_right(true);
        assert_eq!(f.sel_range(), Some((0, 6)));
    }

    #[test]
    fn multiline_paste_becomes_spaces() {
        let mut f = TextField::default();
        f.insert("one\r\ntwo\nthree\tfour\rfive");
        assert_eq!(f.text, "one two three four five");
        assert!(!f.text.contains('\n'));
        assert!(!f.text.contains('\r'));
    }

    #[test]
    fn caret_visible_blinks_after_pause() {
        assert!(caret_visible(0));
        assert!(caret_visible(599));
        assert!(caret_visible(600));
        assert!(caret_visible(1129));
        assert!(!caret_visible(1130));
        assert!(!caret_visible(1659));
        assert!(caret_visible(1660));
        assert!(caret_visible(2189));
        assert!(!caret_visible(2190));
    }
}
