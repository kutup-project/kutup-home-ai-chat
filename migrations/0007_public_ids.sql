-- Conversations are addressed by a random public id (/c/<16 hex chars>), so links
-- don't reveal how many chats the server holds. The integer id stays internal.
ALTER TABLE conversations ADD COLUMN public_id TEXT;
UPDATE conversations SET public_id = lower(hex(randomblob(8)));
CREATE UNIQUE INDEX conversations_public_id ON conversations (public_id);
