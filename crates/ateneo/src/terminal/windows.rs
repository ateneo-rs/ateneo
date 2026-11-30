// SPDX-FileCopyrightText: 2026 James Paul Vizuete Davila
// SPDX-License-Identifier: AGPL-3.0-or-later

use windows_sys::Win32::Foundation::HANDLE;
use windows_sys::Win32::System::Console::{
    ENABLE_VIRTUAL_TERMINAL_PROCESSING, GetConsoleMode, GetStdHandle, STD_ERROR_HANDLE,
    STD_OUTPUT_HANDLE, SetConsoleMode,
};

pub fn enable_virtual_terminal() -> Vec<(HANDLE, u32)> {
    let mut changed = Vec::new();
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
                changed.push((handle, mode));
            }
        }
    }
    changed
}

pub fn restore(changed: &[(HANDLE, u32)]) {
    for (handle, mode) in changed {
        unsafe {
            SetConsoleMode(*handle, *mode);
        }
    }
}
