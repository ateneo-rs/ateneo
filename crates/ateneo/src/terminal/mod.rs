// SPDX-FileCopyrightText: 2026 James Paul Vizuete Davila
// SPDX-License-Identifier: AGPL-3.0-or-later

mod theme;
#[cfg(windows)]
mod windows;

use std::io::{self, IsTerminal};

pub fn is_interactive() -> bool {
    io::stdin().is_terminal() && io::stderr().is_terminal()
}

pub struct Setup {
    #[cfg(windows)]
    restore: Vec<(windows_sys::Win32::Foundation::HANDLE, u32)>,
}

pub fn setup() -> Setup {
    cliclack::set_theme(theme::AteneoTheme);
    Setup {
        #[cfg(windows)]
        restore: windows::enable_virtual_terminal(),
    }
}

#[cfg(windows)]
impl Drop for Setup {
    fn drop(&mut self) {
        windows::restore(&self.restore);
    }
}
