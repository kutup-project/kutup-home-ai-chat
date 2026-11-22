-- A local user is linked to a provider account by its subject only: by the user from a
-- signed-in session, or by an admin who names the subject (users page, `link-oidc`). The
-- one-time permission to link by username at the next sign-in is gone.
ALTER TABLE users DROP COLUMN oidc_link_ok;

-- Sessions that began with "Sign in with Kutup" end at a fixed time ([oidc] session_hours),
-- however active they are, so that changes at the provider (groups, a disabled account) reach
-- this app. NULL = no fixed end (passphrase sessions).
ALTER TABLE sessions ADD COLUMN absolute_expires_at INTEGER;
-- The ID token of such a session: signing out hands it to the provider (id_token_hint), which
-- then ends its own session without asking.
ALTER TABLE sessions ADD COLUMN id_token TEXT;

-- Sessions that exist now: those of users without a local passphrase began with Kutup.
-- They stay valid for one more day.
UPDATE sessions SET absolute_expires_at = CAST(strftime('%s', 'now') AS INTEGER) + 86400
WHERE user_id IN (SELECT id FROM users WHERE password_hash = '!');
