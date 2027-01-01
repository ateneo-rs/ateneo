// SPDX-FileCopyrightText: 2026 James Paul Vizuete Davila
// SPDX-License-Identifier: AGPL-3.0-or-later

use super::MAX_SIDECAR_BYTES;
use super::checksum::Checksum;
use super::error::OcflError;

const INVENTORY_NAME: &str = "inventory.json";

pub(super) fn text(inventory: &[u8]) -> String {
    format!("{} {INVENTORY_NAME}\n", Checksum::of(inventory))
}

pub(super) fn check(sidecar: &[u8], inventory: &[u8]) -> Result<(), OcflError> {
    let expected = parse(sidecar).ok_or(OcflError::InvalidSidecar)?;
    if expected == Checksum::of(inventory) {
        Ok(())
    } else {
        Err(OcflError::ChecksumMismatch)
    }
}

fn parse(sidecar: &[u8]) -> Option<Checksum> {
    if sidecar.len() > MAX_SIDECAR_BYTES {
        return None;
    }
    let text = std::str::from_utf8(sidecar).ok()?;
    let line = text.strip_suffix('\n').unwrap_or(text);
    let (checksum, name) = line.split_once([' ', '\t'])?;
    if name.trim_start_matches([' ', '\t']) != INVENTORY_NAME {
        return None;
    }
    Checksum::parse(checksum).ok()
}
