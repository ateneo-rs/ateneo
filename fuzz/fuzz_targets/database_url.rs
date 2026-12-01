// SPDX-FileCopyrightText: 2026 James Paul Vizuete Davila
// SPDX-License-Identifier: AGPL-3.0-or-later

#![no_main]

libfuzzer_sys::fuzz_target!(|data: &[u8]| ateneo_fuzz::checks::database_url(data));
