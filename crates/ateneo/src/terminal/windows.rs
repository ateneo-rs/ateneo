// SPDX-FileCopyrightText: 2026 James Paul Vizuete Davila
// SPDX-License-Identifier: AGPL-3.0-or-later

#![expect(unsafe_code, reason = "calls the Windows console and process APIs")]

use std::collections::HashMap;
use std::fs::File;
use std::io::{self, PipeWriter, Read, Write};
use std::mem::{ManuallyDrop, size_of, zeroed};
use std::os::windows::io::{AsRawHandle, FromRawHandle};
use std::ptr::{null, null_mut};
use std::thread::{self, JoinHandle};

use windows_sys::Win32::Foundation::{CloseHandle, FALSE, HANDLE, INVALID_HANDLE_VALUE};
use windows_sys::Win32::Globalization::{GetACP, WideCharToMultiByte};
use windows_sys::Win32::Graphics::Gdi::TMPF_TRUETYPE;
use windows_sys::Win32::System::Console::{
    CONSOLE_FONT_INFOEX, ENABLE_VIRTUAL_TERMINAL_PROCESSING, GetConsoleMode,
    GetCurrentConsoleFontEx, GetStdHandle, STD_ERROR_HANDLE, STD_HANDLE, STD_OUTPUT_HANDLE,
    SetConsoleCtrlHandler, SetConsoleMode, SetStdHandle,
};
use windows_sys::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
};

pub struct VirtualTerminal {
    pub restore: Vec<(HANDLE, u32)>,
    pub failed: bool,
}

pub fn enable_virtual_terminal() -> VirtualTerminal {
    let mut result = VirtualTerminal {
        restore: Vec::new(),
        failed: false,
    };
    for id in [STD_OUTPUT_HANDLE, STD_ERROR_HANDLE] {
        unsafe {
            let handle = GetStdHandle(id);
            let mut mode = 0;
            if GetConsoleMode(handle, &raw mut mode) == 0
                || mode & ENABLE_VIRTUAL_TERMINAL_PROCESSING != 0
            {
                continue;
            }
            if SetConsoleMode(handle, mode | ENABLE_VIRTUAL_TERMINAL_PROCESSING) != 0 {
                result.restore.push((handle, mode));
            } else {
                result.failed = true;
            }
        }
    }
    result
}

pub fn restore(changed: &[(HANDLE, u32)]) {
    for (handle, mode) in changed {
        unsafe {
            SetConsoleMode(*handle, *mode);
        }
    }
}

pub fn restore_ctrl_c() {
    let _ = unsafe { SetConsoleCtrlHandler(None, FALSE) };
}

pub fn console_font_is_truetype() -> bool {
    let Ok(size) = u32::try_from(size_of::<CONSOLE_FONT_INFOEX>()) else {
        return true;
    };
    unsafe {
        let handle = GetStdHandle(STD_ERROR_HANDLE);
        let mut info: CONSOLE_FONT_INFOEX = zeroed();
        info.cbSize = size;
        if GetCurrentConsoleFontEx(handle, 0, &raw mut info) == 0 {
            return true;
        }
        info.FontFamily & u32::from(TMPF_TRUETYPE) != 0
    }
}

pub struct Relay {
    streams: Vec<RelayedStream>,
}

struct RelayedStream {
    id: STD_HANDLE,
    original: HANDLE,
    writer: Option<PipeWriter>,
    thread: Option<JoinHandle<()>>,
}

pub fn relay_to_ansi() -> Relay {
    let code_page = unsafe { GetACP() };
    Relay {
        streams: [STD_OUTPUT_HANDLE, STD_ERROR_HANDLE]
            .into_iter()
            .filter_map(|id| relay(id, code_page))
            .collect(),
    }
}

fn relay(id: STD_HANDLE, code_page: u32) -> Option<RelayedStream> {
    let original = unsafe { GetStdHandle(id) };
    if original.is_null() || original == INVALID_HANDLE_VALUE {
        return None;
    }
    let (mut reader, writer) = io::pipe().ok()?;
    if unsafe { SetStdHandle(id, writer.as_raw_handle()) } == 0 {
        return None;
    }
    let mut output = ManuallyDrop::new(unsafe { File::from_raw_handle(original) });
    let thread = thread::spawn(move || {
        let mut converter = Converter::new(code_page);
        let mut buffer = [0; 4096];
        loop {
            match reader.read(&mut buffer) {
                Ok(0) | Err(_) => break,
                Ok(read) => {
                    let Some(chunk) = buffer.get(..read) else {
                        break;
                    };
                    let _ = output.write_all(&converter.convert(chunk));
                }
            }
        }
        let _ = output.write_all(&converter.finish());
        let _ = output.flush();
    });
    Some(RelayedStream {
        id,
        original,
        writer: Some(writer),
        thread: Some(thread),
    })
}

impl Drop for Relay {
    fn drop(&mut self) {
        let _ = io::stdout().flush();
        let _ = io::stderr().flush();
        for stream in &mut self.streams {
            unsafe {
                SetStdHandle(stream.id, stream.original);
            }
            drop(stream.writer.take());
            if let Some(thread) = stream.thread.take() {
                let _ = thread.join();
            }
        }
    }
}

struct Converter {
    code_page: u32,
    pending: Vec<u8>,
}

impl Converter {
    fn new(code_page: u32) -> Self {
        Self {
            code_page,
            pending: Vec::new(),
        }
    }

    fn convert(&mut self, chunk: &[u8]) -> Vec<u8> {
        self.pending.extend_from_slice(chunk);
        let ready = match std::str::from_utf8(&self.pending) {
            Err(err) if err.error_len().is_none() => err.valid_up_to(),
            _ => self.pending.len(),
        };
        let bytes: Vec<u8> = self.pending.drain(..ready).collect();
        match std::str::from_utf8(&bytes) {
            Ok(text) => encode(self.code_page, text).unwrap_or(bytes),
            Err(_) => bytes,
        }
    }

    fn finish(&mut self) -> Vec<u8> {
        std::mem::take(&mut self.pending)
    }
}

fn encode(code_page: u32, text: &str) -> Option<Vec<u8>> {
    if text.is_empty() {
        return Some(Vec::new());
    }
    let wide: Vec<u16> = text.encode_utf16().collect();
    let wide_len = i32::try_from(wide.len()).ok()?;
    let size = unsafe {
        WideCharToMultiByte(
            code_page,
            0,
            wide.as_ptr(),
            wide_len,
            null_mut(),
            0,
            null(),
            null_mut(),
        )
    };
    let capacity = usize::try_from(size).ok().filter(|size| *size > 0)?;
    let mut bytes = vec![0; capacity];
    let written = unsafe {
        WideCharToMultiByte(
            code_page,
            0,
            wide.as_ptr(),
            wide_len,
            bytes.as_mut_ptr(),
            size,
            null(),
            null_mut(),
        )
    };
    (written == size).then_some(bytes)
}

pub fn ancestors(levels: usize) -> Vec<String> {
    let processes = processes();
    let mut names = Vec::new();
    let mut pid = std::process::id();
    for _ in 0..levels {
        let Some((parent, _)) = processes.get(&pid) else {
            break;
        };
        let Some((_, name)) = processes.get(parent) else {
            break;
        };
        names.push(name.clone());
        if *parent == pid || *parent == 0 {
            break;
        }
        pid = *parent;
    }
    names
}

fn processes() -> HashMap<u32, (u32, String)> {
    let mut processes = HashMap::new();
    let Ok(size) = u32::try_from(size_of::<PROCESSENTRY32W>()) else {
        return processes;
    };
    unsafe {
        let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snapshot == INVALID_HANDLE_VALUE {
            return processes;
        }
        let mut entry: PROCESSENTRY32W = zeroed();
        entry.dwSize = size;
        let mut found = Process32FirstW(snapshot, &raw mut entry) != 0;
        while found {
            let name = entry
                .szExeFile
                .split(|unit| *unit == 0)
                .next()
                .unwrap_or_default();
            processes.insert(
                entry.th32ProcessID,
                (entry.th32ParentProcessID, String::from_utf16_lossy(name)),
            );
            found = Process32NextW(snapshot, &raw mut entry) != 0;
        }
        CloseHandle(snapshot);
    }
    processes
}

#[cfg(test)]
mod tests {
    use super::*;

    const WINDOWS_1252: u32 = 1252;
    const OEM_850: u32 = 850;
    const UNKNOWN_CODE_PAGE: u32 = 12345;

    #[test]
    fn converts_spanish_text_to_the_ansi_code_page() {
        let mut converter = Converter::new(WINDOWS_1252);

        let bytes = converter.convert("así, español, ejecútalo".as_bytes());

        assert_eq!(bytes, b"as\xED, espa\xF1ol, ejec\xFAtalo");
        assert!(converter.finish().is_empty());
    }

    #[test]
    fn uses_the_code_page_it_is_given() {
        let mut converter = Converter::new(OEM_850);

        assert_eq!(converter.convert("íñú".as_bytes()), b"\xA1\xA4\xA3");
    }

    #[test]
    fn keeps_a_letter_split_between_two_reads() {
        let mut converter = Converter::new(WINDOWS_1252);
        let letter = "ñ".as_bytes();

        assert_eq!(converter.convert(&[b'a', letter[0]]), b"a");
        assert_eq!(converter.convert(&letter[1..]), b"\xF1");
        assert!(converter.finish().is_empty());
    }

    #[test]
    fn writes_the_original_text_when_the_conversion_fails() {
        let mut converter = Converter::new(UNKNOWN_CODE_PAGE);

        assert_eq!(converter.convert("así".as_bytes()), "así".as_bytes());
    }

    #[test]
    fn passes_invalid_bytes_and_a_cut_ending_through() {
        let mut converter = Converter::new(WINDOWS_1252);

        assert_eq!(converter.convert(b"\xFFa"), b"\xFFa");
        assert_eq!(converter.convert(&"ñ".as_bytes()[..1]), b"");
        assert_eq!(converter.finish(), &"ñ".as_bytes()[..1]);
    }

    #[test]
    fn symbols_missing_from_the_code_page_become_question_marks() {
        let mut converter = Converter::new(WINDOWS_1252);

        assert_eq!(converter.convert("◇ ok".as_bytes()), b"? ok");
    }
}
