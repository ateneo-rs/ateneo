-- SPDX-FileCopyrightText: 2026 James Paul Vizuete Davila
-- SPDX-License-Identifier: AGPL-3.0-or-later

CREATE TABLE roles (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    key text UNIQUE CHECK (key ~ '^[a-z]+(_[a-z]+)*$'),
    name text NOT NULL CHECK (
        name <> ''
        AND char_length(name) <= 100
        AND name !~ '[[:cntrl:]]'
    ),
    is_builtin boolean NOT NULL DEFAULT false,
    created_at timestamptz NOT NULL DEFAULT now(),
    CHECK (is_builtin = (key IS NOT NULL))
);

CREATE UNIQUE INDEX roles_name_key ON roles (lower(name));

CREATE TABLE role_permissions (
    role_id uuid NOT NULL REFERENCES roles (id) ON DELETE CASCADE,
    permission text NOT NULL CHECK (permission ~ '^[a-z]+(\.[a-z_]+)+$'),
    PRIMARY KEY (role_id, permission)
);

CREATE TABLE role_assignments (
    user_id uuid NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    role_id uuid NOT NULL REFERENCES roles (id) ON DELETE RESTRICT,
    assigned_by uuid REFERENCES users (id) ON DELETE SET NULL,
    assigned_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (user_id, role_id)
);

CREATE INDEX role_assignments_role_idx ON role_assignments (role_id);
CREATE INDEX role_assignments_assigned_by_idx ON role_assignments (assigned_by);

INSERT INTO roles (key, name, is_builtin) VALUES
    ('super_admin', 'Super admin', true),
    ('admin', 'Administrador', true),
    ('depositor', 'Depositante', true),
    ('reviewer', 'Revisor', true),
    ('metadata_editor', 'Editor de metadatos', true);

INSERT INTO role_permissions (role_id, permission)
SELECT roles.id, granted.permission
FROM roles
JOIN (
    VALUES
        ('admin', 'system.status.view'),
        ('admin', 'users.manage'),
        ('admin', 'settings.manage'),
        ('admin', 'audit.view'),
        ('admin', 'items.deposit'),
        ('admin', 'items.edit_metadata'),
        ('admin', 'items.review'),
        ('admin', 'items.publish'),
        ('admin', 'stats.view'),
        ('admin', 'appearance.manage'),
        ('admin', 'modules.manage'),
        ('depositor', 'items.deposit'),
        ('reviewer', 'items.review'),
        ('reviewer', 'items.publish'),
        ('metadata_editor', 'items.edit_metadata')
) AS granted (role_key, permission) ON granted.role_key = roles.key;
