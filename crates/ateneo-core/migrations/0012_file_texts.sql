-- SPDX-FileCopyrightText: 2026 James Paul Vizuete Davila
-- SPDX-License-Identifier: AGPL-3.0-or-later

CREATE TABLE file_texts (
    file_id uuid NOT NULL REFERENCES files (id) ON DELETE CASCADE,
    page integer NOT NULL CHECK (page > 0),
    text text NOT NULL CHECK (
        text <> ''
        AND octet_length(text) <= 1048576
        AND text !~ '[\x01-\x08\x0b-\x1f\x7f-\x9f]'
    ),
    source text NOT NULL CHECK (source IN ('pdf', 'ocr')),
    PRIMARY KEY (file_id, page, source)
);
