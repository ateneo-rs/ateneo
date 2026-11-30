// SPDX-FileCopyrightText: 2026 James Paul Vizuete Davila
// SPDX-License-Identifier: AGPL-3.0-or-later

use std::collections::HashMap;
use std::mem::{size_of, zeroed};

use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, INVALID_HANDLE_VALUE};
use windows_sys::Win32::Graphics::Gdi::TMPF_TRUETYPE;
use windows_sys::Win32::System::Console::{
    CONSOLE_FONT_INFOEX, ENABLE_VIRTUAL_TERMINAL_PROCESSING, GetConsoleMode,
    GetCurrentConsoleFontEx, GetStdHandle, STD_ERROR_HANDLE, STD_OUTPUT_HANDLE, SetConsoleMode,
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
            if GetConsoleMode(handle, &mut mode) == 0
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

pub fn console_font_is_truetype() -> bool {
    unsafe {
        let handle = GetStdHandle(STD_ERROR_HANDLE);
        let mut info: CONSOLE_FONT_INFOEX = zeroed();
        info.cbSize = size_of::<CONSOLE_FONT_INFOEX>() as u32;
        if GetCurrentConsoleFontEx(handle, 0, &mut info) == 0 {
            return true;
        }
        info.FontFamily & u32::from(TMPF_TRUETYPE) != 0
    }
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
    unsafe {
        let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snapshot == INVALID_HANDLE_VALUE {
            return processes;
        }
        let mut entry: PROCESSENTRY32W = zeroed();
        entry.dwSize = size_of::<PROCESSENTRY32W>() as u32;
        let mut found = Process32FirstW(snapshot, &mut entry) != 0;
        while found {
            let end = entry
                .szExeFile
                .iter()
                .position(|unit| *unit == 0)
                .unwrap_or(entry.szExeFile.len());
            processes.insert(
                entry.th32ProcessID,
                (
                    entry.th32ParentProcessID,
                    String::from_utf16_lossy(&entry.szExeFile[..end]),
                ),
            );
            found = Process32NextW(snapshot, &mut entry) != 0;
        }
        CloseHandle(snapshot);
    }
    processes
}
