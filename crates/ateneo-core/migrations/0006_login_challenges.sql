-- SPDX-FileCopyrightText: 2026 James Paul Vizuete Davila
-- SPDX-License-Identifier: AGPL-3.0-or-later

CREATE TABLE login_challenges (
    token_hash bytea PRIMARY KEY CHECK (octet_length(token_hash) = 32),
    user_id uuid NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    network cidr,
    created_at timestamptz NOT NULL,
    expires_at timestamptz NOT NULL,
    failures smallint NOT NULL DEFAULT 0 CHECK (failures BETWEEN 0 AND 4),
    CHECK (expires_at > created_at)
);

CREATE INDEX login_challenges_user_idx ON login_challenges (user_id);
CREATE INDEX login_challenges_expires_idx ON login_challenges (expires_at);
