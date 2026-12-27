// SPDX-FileCopyrightText: 2026 James Paul Vizuete Davila
// SPDX-License-Identifier: AGPL-3.0-or-later

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Permission {
    SystemStatusView,
    UsersManage,
    RolesManage,
    SecurityManage,
    SettingsManage,
    BackupsManage,
    AuditView,
    ItemsDeposit,
    ItemsEditMetadata,
    ItemsReview,
    ItemsPublish,
    StatsView,
    AppearanceManage,
    ModulesManage,
}

impl Permission {
    pub const ALL: [Self; 14] = [
        Self::SystemStatusView,
        Self::UsersManage,
        Self::RolesManage,
        Self::SecurityManage,
        Self::SettingsManage,
        Self::BackupsManage,
        Self::AuditView,
        Self::ItemsDeposit,
        Self::ItemsEditMetadata,
        Self::ItemsReview,
        Self::ItemsPublish,
        Self::StatsView,
        Self::AppearanceManage,
        Self::ModulesManage,
    ];

    pub const SENSITIVE: [Self; 6] = [
        Self::UsersManage,
        Self::RolesManage,
        Self::SecurityManage,
        Self::SettingsManage,
        Self::BackupsManage,
        Self::ModulesManage,
    ];

    pub fn is_sensitive(self) -> bool {
        Self::SENSITIVE.contains(&self)
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::SystemStatusView => "system.status.view",
            Self::UsersManage => "users.manage",
            Self::RolesManage => "roles.manage",
            Self::SecurityManage => "security.manage",
            Self::SettingsManage => "settings.manage",
            Self::BackupsManage => "backups.manage",
            Self::AuditView => "audit.view",
            Self::ItemsDeposit => "items.deposit",
            Self::ItemsEditMetadata => "items.edit_metadata",
            Self::ItemsReview => "items.review",
            Self::ItemsPublish => "items.publish",
            Self::StatsView => "stats.view",
            Self::AppearanceManage => "appearance.manage",
            Self::ModulesManage => "modules.manage",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|permission| permission.as_str() == text)
    }
}
