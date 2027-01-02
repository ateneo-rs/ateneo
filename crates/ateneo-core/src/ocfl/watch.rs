// SPDX-FileCopyrightText: 2026 James Paul Vizuete Davila
// SPDX-License-Identifier: AGPL-3.0-or-later

use std::path::Path;
use std::thread;
use std::time::Duration;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Step {
    DraftCreated,
    ContentPartial,
    ContentFlushed,
    VersionBuilt,
    VersionFlushed,
    VersionMoved,
    InventoryReplaced,
    SidecarReplaced,
    Verified,
}

pub(super) trait Watch {
    fn reached(&mut self, _step: Step) {}

    fn flushed(&mut self, _path: &Path) {}

    fn moving(&mut self, _from: &Path, _to: &Path) {}

    fn wait(&mut self, time: Duration) {
        thread::sleep(time);
    }
}

pub(super) struct Live;

impl Watch for Live {}
