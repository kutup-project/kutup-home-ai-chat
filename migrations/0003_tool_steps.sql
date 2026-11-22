-- Tool calls made while generating a reply (JSON array of steps: name, input, ok, summary, sources).
ALTER TABLE messages ADD COLUMN tools TEXT;
