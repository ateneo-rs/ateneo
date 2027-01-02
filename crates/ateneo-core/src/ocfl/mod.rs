// SPDX-FileCopyrightText: 2026 James Paul Vizuete Davila
// SPDX-License-Identifier: AGPL-3.0-or-later

mod checksum;
mod disk;
mod draft;
mod error;
mod hex;
mod inventory;
mod layout;
mod object;
mod path;
mod read;
mod root;
mod sidecar;
mod store;
mod store_error;
mod timestamp;
mod watch;
mod write;

pub use checksum::Checksum;
pub use disk::Places;
pub use draft::Draft;
pub use error::OcflError;
pub use inventory::{Change, Inventory, NewFile, Written};
pub use layout::object_path;
pub use path::{ContentName, ContentPath};
pub use store::{Placed, Request, Store, StoreLock};
pub use store_error::StoreError;
pub use timestamp::Timestamp;

pub const MAX_INVENTORY_BYTES: usize = 4 * 1024 * 1024;
pub const MAX_SIDECAR_BYTES: usize = 1024;
pub const MAX_VERSIONS: usize = 1000;
pub const MAX_FILES: usize = 1000;
