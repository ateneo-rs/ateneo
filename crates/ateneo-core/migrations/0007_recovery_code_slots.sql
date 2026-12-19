-- SPDX-FileCopyrightText: 2026 James Paul Vizuete Davila
-- SPDX-License-Identifier: AGPL-3.0-or-later

ALTER TABLE user_recovery_codes
    ADD COLUMN slot smallint NOT NULL CHECK (slot BETWEEN 0 AND 9);

ALTER TABLE user_recovery_codes
    ADD CONSTRAINT user_recovery_codes_slot_key UNIQUE (user_id, slot);

DROP INDEX user_recovery_codes_user_idx;
