-- SPDX-FileCopyrightText: 2026 James Paul Vizuete Davila
-- SPDX-License-Identifier: AGPL-3.0-or-later

CREATE TABLE module_migrations (
    module_id text NOT NULL CHECK (module_id ~ '^[a-z]{1,20}$'),
    version bigint NOT NULL CHECK (version > 0),
    name text NOT NULL CHECK (
        char_length(name) <= 100
        AND name ~ '^[a-z]+(_[a-z]+)*$'
    ),
    checksum bytea NOT NULL CHECK (octet_length(checksum) = 32),
    applied_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (module_id, version)
);
