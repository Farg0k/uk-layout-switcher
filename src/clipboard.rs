//! Повний бекап і відновлення буфера обміну (усі формати), а також відстеження змін
//! через `GetClipboardSequenceNumber`.
//!
//! Навіщо: щоб прочитати виділений текст, доводиться натиснути Ctrl+Insert, а це перезаписує
//! буфер. Тому перед цим знімаємо знімок УСІХ форматів (текст, HTML/RTF, зображення, список
//! файлів, формати інших програм), а після читання повертаємо їх.
//!
//! Що відновити неможливо: формати, які програма віддає не блоком пам'яті, а через OLE-потік
//! (віртуальні файли: вкладення Outlook, файли з деяких архіваторів), дані «ледачого» рендерингу,
//! власник яких уже закритий, і GDI-дескриптори (`CF_BITMAP` тощо; Windows синтезує їх із
//! `CF_DIB`, який ми зберігаємо).

use std::thread;
use std::time::{Duration, Instant};

use windows::core::w;
use windows::Win32::Foundation::{GlobalFree, HANDLE, HGLOBAL, HINSTANCE, HWND};
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, EnumClipboardFormats, GetClipboardData,
    GetClipboardFormatNameW, GetClipboardSequenceNumber, OpenClipboard, SetClipboardData,
};
use windows::Win32::System::Memory::{
    GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock, GMEM_MOVEABLE,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DestroyWindow, HMENU, HWND_MESSAGE, WINDOW_EX_STYLE, WINDOW_STYLE,
};

const CF_UNICODETEXT: u32 = 13;

/// Скільки разів і як довго пробуємо відкрити буфер, якщо його тримає інша програма.
const OPEN_ATTEMPTS: u32 = 20;
const OPEN_RETRY_MS: u64 = 10;

/// Верхня межа розміру одного формату у знімку (захист від величезних даних).
const MAX_ITEM_BYTES: usize = 256 * 1024 * 1024;

/// Чи можна відновити формат звичайним блоком пам'яті (`HGLOBAL`).
/// Формати на основі GDI-дескрипторів, display-only та приватні діапазони пропускаємо:
/// їхні дані не є простим блоком пам'яті.
pub fn is_restorable_format(format: u32) -> bool {
    !matches!(
        format,
        2        // CF_BITMAP (Windows синтезує з CF_DIB)
        | 3      // CF_METAFILEPICT
        | 9      // CF_PALETTE
        | 14     // CF_ENHMETAFILE
        | 0x0080..=0x008E // CF_OWNERDISPLAY, CF_DSP*
        | 0x0200..=0x03FF // CF_PRIVATE*, CF_GDIOBJ*
    )
}

/// Службові OLE-формати, які не можна відновлювати «сирими» байтами: вони описують
/// внутрішній стан OLE-об'єкта програми-власника, якого після перезапису буфера вже нема.
pub fn is_skipped_format_name(name: &str) -> bool {
    matches!(name, "Ole Private Data" | "DataObject")
}

/// Декодує `CF_UNICODETEXT` (UTF-16LE, завершений нулем) у рядок.
pub fn decode_unicode_text(bytes: &[u8]) -> Option<String> {
    let units: Vec<u16> = bytes
        .chunks_exact(2)
        .map(|b| u16::from_le_bytes([b[0], b[1]]))
        .take_while(|&u| u != 0)
        .collect();
    if units.is_empty() {
        return None;
    }
    Some(String::from_utf16_lossy(&units))
}

/// Знімок усіх (відновлюваних) форматів буфера обміну.
pub struct Snapshot {
    items: Vec<(u32, Vec<u8>)>,
}

impl Snapshot {
    /// Текст зі знімка (`CF_UNICODETEXT`), якщо він там є.
    pub fn text(&self) -> Option<String> {
        self.items
            .iter()
            .find(|(format, _)| *format == CF_UNICODETEXT)
            .and_then(|(_, bytes)| decode_unicode_text(bytes))
    }
}

/// Відкритий буфер обміну. Власником є прихований message-only вікно: з `OpenClipboard(NULL)`
/// після `EmptyClipboard` власник порожній, і за документацією `SetClipboardData` може не
/// спрацювати. Закривається і прибирає вікно в `Drop`.
struct OpenedClipboard {
    hwnd: HWND,
}

impl OpenedClipboard {
    fn open() -> Option<Self> {
        // SAFETY: створюємо службове вікно класу STATIC; дескриптори живуть до Drop.
        let hwnd = unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE(0),
                w!("STATIC"),
                w!(""),
                WINDOW_STYLE(0),
                0,
                0,
                0,
                0,
                HWND_MESSAGE,
                HMENU::default(),
                HINSTANCE::default(),
                None,
            )
        }
        .unwrap_or(HWND(std::ptr::null_mut()));

        for attempt in 0..OPEN_ATTEMPTS {
            // SAFETY: OpenClipboard — штатний Win32 виклик; hwnd валідний або NULL.
            if unsafe { OpenClipboard(hwnd) }.is_ok() {
                return Some(Self { hwnd });
            }
            if attempt + 1 < OPEN_ATTEMPTS {
                thread::sleep(Duration::from_millis(OPEN_RETRY_MS));
            }
        }
        // SAFETY: прибираємо вікно, яке створили вище (для NULL повертає помилку — ігноруємо).
        let _ = unsafe { DestroyWindow(hwnd) };
        None
    }
}

impl Drop for OpenedClipboard {
    fn drop(&mut self) {
        // SAFETY: буфер відкрито в `open`, вікно створено там же.
        unsafe {
            let _ = CloseClipboard();
            let _ = DestroyWindow(self.hwnd);
        }
    }
}

fn format_name(format: u32) -> String {
    let mut buf = [0u16; 128];
    // SAFETY: GetClipboardFormatNameW пише не більше buf.len() символів.
    let n = unsafe { GetClipboardFormatNameW(format, &mut buf) };
    if n <= 0 {
        return String::new();
    }
    String::from_utf16_lossy(&buf[..n as usize])
}

/// Номер версії буфера: змінюється при кожній зміні його вмісту.
pub fn sequence_number() -> u32 {
    // SAFETY: GetClipboardSequenceNumber — штатний Win32 виклик без побічних ефектів.
    unsafe { GetClipboardSequenceNumber() }
}

/// Чекає, поки вміст буфера зміниться відносно `before`, і далі, поки він «заспокоїться»
/// (деякі програми, зокрема Electron, виставляють формати кількома кроками).
/// Повертає `true`, якщо буфер змінювався.
pub fn wait_for_change(before: u32, timeout: Duration) -> bool {
    let start = Instant::now();
    while sequence_number() == before {
        if start.elapsed() >= timeout {
            return false;
        }
        thread::sleep(Duration::from_millis(8));
    }
    // Заспокоєння: номер не змінюється два опитування поспіль.
    for _ in 0..10 {
        let current = sequence_number();
        thread::sleep(Duration::from_millis(15));
        if sequence_number() == current {
            break;
        }
    }
    true
}

/// Знімок усіх форматів поточного буфера. `None` — буфер відкрити не вдалося.
pub fn capture() -> Option<Snapshot> {
    let _clipboard = OpenedClipboard::open()?;
    let mut items: Vec<(u32, Vec<u8>)> = Vec::new();

    // SAFETY: усі виклики нижче відбуваються при відкритому буфері; `GlobalLock`/`GlobalUnlock`
    // парні, дані копіюються до розблокування, довжина береться з `GlobalSize`.
    unsafe {
        let mut format = EnumClipboardFormats(0);
        while format != 0 {
            let skip =
                !is_restorable_format(format) || is_skipped_format_name(&format_name(format));
            if !skip {
                if let Ok(handle) = GetClipboardData(format) {
                    let hglobal = HGLOBAL(handle.0);
                    let size = GlobalSize(hglobal);
                    if size > 0 && size <= MAX_ITEM_BYTES {
                        let ptr = GlobalLock(hglobal) as *const u8;
                        if !ptr.is_null() {
                            items.push((format, std::slice::from_raw_parts(ptr, size).to_vec()));
                            let _ = GlobalUnlock(hglobal);
                        }
                    }
                }
            }
            format = EnumClipboardFormats(format);
        }
    }
    Some(Snapshot { items })
}

/// Повертає в буфер усі формати зі знімка. Порожній знімок означає «буфер був порожній».
/// Повертає `false`, якщо буфер відкрити не вдалося.
pub fn restore(snapshot: &Snapshot) -> bool {
    let Some(_clipboard) = OpenedClipboard::open() else {
        return false;
    };

    // SAFETY: буфер відкрито; блок пам'яті, переданий у SetClipboardData, переходить у власність
    // системи (не звільняємо його), а при помилці звільняємо самі.
    unsafe {
        if EmptyClipboard().is_err() {
            return false;
        }
        for (format, bytes) in &snapshot.items {
            let Ok(hglobal) = GlobalAlloc(GMEM_MOVEABLE, bytes.len()) else {
                continue;
            };
            let ptr = GlobalLock(hglobal) as *mut u8;
            if ptr.is_null() {
                let _ = GlobalFree(hglobal);
                continue;
            }
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), ptr, bytes.len());
            let _ = GlobalUnlock(hglobal);

            if SetClipboardData(*format, HANDLE(hglobal.0)).is_err() {
                let _ = GlobalFree(hglobal);
            }
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gdi_and_private_formats_are_not_restorable() {
        for f in [2u32, 3, 9, 14, 0x80, 0x8E, 0x200, 0x2FF, 0x300, 0x3FF] {
            assert!(!is_restorable_format(f), "{f:#x}");
        }
    }

    #[test]
    fn common_memory_formats_are_restorable() {
        // CF_TEXT, CF_DIB, CF_UNICODETEXT, CF_HDROP, CF_LOCALE, CF_DIBV5, зареєстровані (0xC000+)
        for f in [1u32, 8, 13, 15, 16, 17, 0xC000, 0xC123] {
            assert!(is_restorable_format(f), "{f:#x}");
        }
    }

    #[test]
    fn ole_internal_formats_are_skipped_by_name() {
        assert!(is_skipped_format_name("Ole Private Data"));
        assert!(is_skipped_format_name("DataObject"));
        assert!(!is_skipped_format_name("HTML Format"));
        assert!(!is_skipped_format_name("PNG"));
    }

    #[test]
    fn decodes_unicode_text_until_nul() {
        // "Привіт\0мусор" у UTF-16LE
        let mut bytes = Vec::new();
        for u in "Привіт"
            .encode_utf16()
            .chain([0u16])
            .chain("x".encode_utf16())
        {
            bytes.extend_from_slice(&u.to_le_bytes());
        }
        assert_eq!(decode_unicode_text(&bytes).as_deref(), Some("Привіт"));
        assert_eq!(decode_unicode_text(&[]), None);
        assert_eq!(decode_unicode_text(&[0, 0]), None);
    }
}
