-- The local per-player Clan Battle history was added after existing replay
-- records had already reached index revision 3. Mark only Clan Battle records
-- one revision stale so the next normal FillGaps pass reparses available files
-- and backfills the new local-only history table once. Random and Ranked
-- records remain untouched.
UPDATE replay_record
SET index_revision = 2
WHERE arena_id IN (
    SELECT arena_id
    FROM indexed_match
    WHERE game_type = 'ClanBattle'
       OR (game_type = '' AND match_group = 'clan')
);
