-- SPDX-FileCopyrightText: 2026 James Paul Vizuete Davila
-- SPDX-License-Identifier: AGPL-3.0-or-later

CREATE TABLE sessions (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    token_hash bytea NOT NULL UNIQUE CHECK (octet_length(token_hash) = 32),
    user_id uuid NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    created_at timestamptz NOT NULL DEFAULT now(),
    authenticated_at timestamptz NOT NULL DEFAULT now(),
    last_seen_at timestamptz NOT NULL DEFAULT now(),
    expires_at timestamptz NOT NULL,
    mfa boolean NOT NULL DEFAULT false,
    ip inet,
    user_agent text CHECK (char_length(user_agent) <= 256),
    revoked_at timestamptz,
    revoke_reason text CHECK (
        revoke_reason IN (
            'logout', 'expired', 'replaced', 'oldest', 'disabled',
            'password', 'two_factor', 'admin', 'reset'
        )
    ),
    CHECK ((revoked_at IS NULL) = (revoke_reason IS NULL))
);

CREATE INDEX sessions_user_idx ON sessions (user_id);

CREATE TABLE login_attempts (
    id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    occurred_at timestamptz NOT NULL DEFAULT now(),
    email_hash bytea NOT NULL CHECK (octet_length(email_hash) = 32),
    user_id uuid REFERENCES users (id) ON DELETE SET NULL,
    ip inet,
    success boolean NOT NULL,
    factor text NOT NULL CHECK (factor IN ('password', 'totp', 'recovery_code')),
    reason text CHECK (reason <> '')
);

CREATE INDEX login_attempts_email_idx ON login_attempts (email_hash, occurred_at DESC);
CREATE INDEX login_attempts_ip_idx ON login_attempts (ip, occurred_at DESC);
CREATE INDEX login_attempts_user_idx ON login_attempts (user_id);
CREATE INDEX login_attempts_occurred_at_idx ON login_attempts (occurred_at);

CREATE FUNCTION audit_log_append_only() RETURNS trigger
LANGUAGE plpgsql AS $$
BEGIN
    RAISE EXCEPTION 'audit_log only accepts new entries';
END;
$$;

CREATE TRIGGER audit_log_no_change
BEFORE UPDATE OR DELETE ON audit_log
FOR EACH ROW EXECUTE FUNCTION audit_log_append_only();

CREATE TRIGGER audit_log_no_truncate
BEFORE TRUNCATE ON audit_log
FOR EACH STATEMENT EXECUTE FUNCTION audit_log_append_only();
