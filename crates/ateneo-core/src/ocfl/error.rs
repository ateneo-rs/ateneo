// SPDX-FileCopyrightText: 2026 James Paul Vizuete Davila
// SPDX-License-Identifier: AGPL-3.0-or-later

use std::fmt;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OcflError {
    TooLarge,
    TooManyVersions,
    TooManyFiles,
    InvalidSidecar,
    ChecksumMismatch,
    InvalidJson,
    InvalidStructure,
    DuplicateKey,
    EmptyList,
    InvalidId,
    WrongId,
    UnsupportedType,
    UnsupportedAlgorithm,
    UnsupportedContentDirectory,
    UnsupportedFixity,
    InvalidVersionName,
    MissingVersion,
    WrongHead,
    InvalidDate,
    InvalidMessage,
    InvalidUser,
    InvalidChecksum,
    InvalidExtension,
    InvalidContentPath,
    InvalidLogicalPath,
    DuplicatePath,
    MissingContent,
    UnusedContent,
    RestoredFile,
    EmptyChange,
    UnknownFile,
}

impl OcflError {
    pub fn code(&self) -> &'static str {
        match self {
            Self::TooLarge => "too_large",
            Self::TooManyVersions => "too_many_versions",
            Self::TooManyFiles => "too_many_files",
            Self::InvalidSidecar => "invalid_sidecar",
            Self::ChecksumMismatch => "checksum_mismatch",
            Self::InvalidJson => "invalid_json",
            Self::InvalidStructure => "invalid_structure",
            Self::DuplicateKey => "duplicate_key",
            Self::EmptyList => "empty_list",
            Self::InvalidId => "invalid_id",
            Self::WrongId => "wrong_id",
            Self::UnsupportedType => "unsupported_type",
            Self::UnsupportedAlgorithm => "unsupported_algorithm",
            Self::UnsupportedContentDirectory => "unsupported_content_directory",
            Self::UnsupportedFixity => "unsupported_fixity",
            Self::InvalidVersionName => "invalid_version_name",
            Self::MissingVersion => "missing_version",
            Self::WrongHead => "wrong_head",
            Self::InvalidDate => "invalid_date",
            Self::InvalidMessage => "invalid_message",
            Self::InvalidUser => "invalid_user",
            Self::InvalidChecksum => "invalid_checksum",
            Self::InvalidExtension => "invalid_extension",
            Self::InvalidContentPath => "invalid_content_path",
            Self::InvalidLogicalPath => "invalid_logical_path",
            Self::DuplicatePath => "duplicate_path",
            Self::MissingContent => "missing_content",
            Self::UnusedContent => "unused_content",
            Self::RestoredFile => "restored_file",
            Self::EmptyChange => "empty_change",
            Self::UnknownFile => "unknown_file",
        }
    }
}

impl fmt::Display for OcflError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.code())
    }
}

impl std::error::Error for OcflError {}
