-- Nullable columns preserve existing seasons and adopt the year's default
-- schedule until an administrator chooses custom deadlines.
ALTER TABLE seasons ADD COLUMN proposal_close INTEGER;
ALTER TABLE seasons ADD COLUMN answer_open INTEGER;
ALTER TABLE seasons ADD COLUMN answer_close INTEGER;
