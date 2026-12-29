-- SPDX-FileCopyrightText: 2026 James Paul Vizuete Davila
-- SPDX-License-Identifier: AGPL-3.0-or-later

CREATE TABLE modules (
    module_id text PRIMARY KEY CHECK (module_id ~ '^[a-z]{1,20}$'),
    enabled boolean NOT NULL,
    changed_at timestamptz NOT NULL,
    changed_by uuid REFERENCES users (id) ON DELETE SET NULL
);
