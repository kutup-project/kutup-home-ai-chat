-- A local user is linked to a provider account only on purpose: by the user from a signed-in
-- session, or by an admin who allows the provider account with the same username to link at its
-- next sign-in (this flag; cleared once used).
ALTER TABLE users ADD COLUMN oidc_link_ok INTEGER NOT NULL DEFAULT 0;
