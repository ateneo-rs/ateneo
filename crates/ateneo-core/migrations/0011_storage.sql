-- SPDX-FileCopyrightText: 2026 James Paul Vizuete Davila
-- SPDX-License-Identifier: AGPL-3.0-or-later

CREATE TABLE storage_objects (
    id uuid PRIMARY KEY,
    head integer NOT NULL CHECK (head > 0),
    created_at timestamptz NOT NULL DEFAULT now(),
    checked_at timestamptz,
    problem text CHECK (
        char_length(problem) <= 100
        AND problem ~ '^[a-z]+(_[a-z]+)*$'
    ),
    problem_at timestamptz,
    CONSTRAINT storage_objects_problem_dated CHECK ((problem IS NULL) = (problem_at IS NULL))
);

CREATE INDEX storage_objects_checked_idx ON storage_objects (checked_at NULLS FIRST, id);
CREATE INDEX storage_objects_problem_idx ON storage_objects (problem) WHERE problem IS NOT NULL;

CREATE TABLE files (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    object_id uuid NOT NULL REFERENCES storage_objects (id),
    content_path text NOT NULL CHECK (
        content_path ~ '^v[1-9][0-9]{0,8}/content/[0-9a-f]{32}[.]pdf$'
    ),
    sha512 text NOT NULL CHECK (sha512 ~ '^[0-9a-f]{128}$'),
    size_bytes bigint NOT NULL CHECK (size_bytes > 0),
    media_type text NOT NULL CHECK (media_type IN ('application/pdf')),
    original_name text NOT NULL CHECK (
        original_name <> ''
        AND char_length(original_name) <= 255
        AND original_name !~ '[\x01-\x1f\x7f-\x9f\u061c\u200e\u200f\u202a-\u202e\u2066-\u2069]'
    ),
    pages integer NOT NULL CHECK (pages > 0),
    active_content boolean NOT NULL,
    added_in integer NOT NULL CHECK (added_in > 0),
    removed_in integer,
    text_status text NOT NULL DEFAULT 'pending' CHECK (
        text_status IN ('pending', 'done', 'empty', 'failed')
    ),
    text_error text CHECK (
        char_length(text_error) <= 100
        AND text_error ~ '^[a-z]+(_[a-z]+)*$'
    ),
    failed_pages integer NOT NULL DEFAULT 0 CHECK (failed_pages >= 0),
    created_at timestamptz NOT NULL DEFAULT now(),
    created_by uuid REFERENCES users (id) ON DELETE SET NULL,
    UNIQUE (object_id, content_path),
    CONSTRAINT files_path_matches_version CHECK (
        starts_with(content_path, 'v' || added_in::text || '/')
    ),
    CONSTRAINT files_removed_after_added CHECK (removed_in > added_in),
    CONSTRAINT files_error_only_when_failed CHECK (
        (text_status = 'failed') = (text_error IS NOT NULL)
    ),
    CONSTRAINT files_failed_pages_fit CHECK (failed_pages <= pages),
    CONSTRAINT files_pending_without_failed_pages CHECK (
        text_status <> 'pending' OR failed_pages = 0
    ),
    CONSTRAINT files_some_page_read CHECK (text_status = 'failed' OR failed_pages < pages)
);

CREATE UNIQUE INDEX files_current_content_key ON files (object_id, sha512) WHERE removed_in IS NULL;
CREATE INDEX files_created_by_idx ON files (created_by);
