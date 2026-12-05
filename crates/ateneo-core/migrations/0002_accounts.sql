-- SPDX-FileCopyrightText: 2026 James Paul Vizuete Davila
-- SPDX-License-Identifier: AGPL-3.0-or-later

CREATE TABLE users (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    kind text NOT NULL CHECK (kind IN ('staff', 'reader')),
    display_name text NOT NULL CHECK (
        display_name <> ''
        AND char_length(display_name) <= 200
        AND display_name !~ '[[:cntrl:]]'
    ),
    status text NOT NULL DEFAULT 'active' CHECK (status IN ('active', 'disabled')),
    password_hash text CHECK (password_hash <> ''),
    password_changed_at timestamptz,
    mfa_required_since timestamptz,
    created_at timestamptz NOT NULL DEFAULT now(),
    updated_at timestamptz NOT NULL DEFAULT now(),
    disabled_at timestamptz,
    CHECK ((status = 'disabled') = (disabled_at IS NOT NULL))
);

CREATE TABLE user_emails (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    user_id uuid NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    email text NOT NULL CHECK (
        char_length(email) <= 254
        AND email ~ '^[^@[:space:][:cntrl:]]+@[^@[:space:][:cntrl:]]+$'
    ),
    is_primary boolean NOT NULL DEFAULT false,
    verified_at timestamptz,
    created_at timestamptz NOT NULL DEFAULT now()
);

CREATE UNIQUE INDEX user_emails_email_key ON user_emails (lower(email));
CREATE UNIQUE INDEX user_emails_primary_key ON user_emails (user_id) WHERE is_primary;
CREATE INDEX user_emails_user_idx ON user_emails (user_id);

CREATE TABLE user_identities (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    user_id uuid NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    provider text NOT NULL CHECK (provider IN ('google', 'microsoft')),
    subject text NOT NULL CHECK (subject <> '' AND char_length(subject) <= 255),
    created_at timestamptz NOT NULL DEFAULT now(),
    UNIQUE (provider, subject)
);

CREATE INDEX user_identities_user_idx ON user_identities (user_id);
