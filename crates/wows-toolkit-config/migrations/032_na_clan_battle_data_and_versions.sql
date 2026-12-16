-- These auxiliary datasets are separate from the replay index. Only known NA
-- Clan Battle records are retained for benchmark and player-history tracking.
UPDATE clan_battle_sample_battle SET region = 'na' WHERE lower(trim(region)) IN ('na', 'com');
UPDATE local_clan_battle_player_history SET region = 'na' WHERE lower(trim(region)) IN ('na', 'com');

DELETE FROM clan_battle_sample_ship
WHERE battle_key IN (
    SELECT battle_key FROM clan_battle_sample_battle
    WHERE region IS NULL OR lower(trim(region)) <> 'na'
);
DELETE FROM clan_battle_sample_battle
WHERE region IS NULL OR lower(trim(region)) <> 'na';

DELETE FROM local_clan_battle_player_history
WHERE region IS NULL OR lower(trim(region)) <> 'na';

-- Clear legacy NA-derived ratings from Clan Battle replays whose recording
-- perspective is foreign or has no positively identified region. Mark those
-- replay records stale so the normal index pass refreshes them with the new
-- region-aware calculation path.
UPDATE replay_record
SET self_pr = NULL, index_revision = 2
WHERE arena_id IN (
    SELECT arena_id FROM indexed_match
    WHERE game_type = 'ClanBattle' OR (game_type = '' AND match_group = 'clan')
)
AND NOT EXISTS (
    SELECT 1
    FROM indexed_vehicle self_vehicle
    WHERE self_vehicle.arena_id = replay_record.arena_id
      AND self_vehicle.account_id = replay_record.self_account_id
      AND self_vehicle.ship_id = replay_record.self_ship_id
      AND lower(trim(self_vehicle.realm)) IN ('na', 'com')
);

-- Roster PR/MC is shared by the arena. Keep it only when at least one indexed
-- replay perspective positively identifies the arena as North American.
UPDATE indexed_vehicle
SET pr = NULL, mc = NULL, mc_version = NULL, mc_torpedoes_observed = 0
WHERE arena_id IN (
    SELECT m.arena_id
    FROM indexed_match m
    WHERE (m.game_type = 'ClanBattle' OR (m.game_type = '' AND m.match_group = 'clan'))
      AND NOT EXISTS (
          SELECT 1
          FROM replay_record rr
          JOIN indexed_vehicle self_vehicle
            ON self_vehicle.arena_id = rr.arena_id
           AND self_vehicle.account_id = rr.self_account_id
           AND self_vehicle.ship_id = rr.self_ship_id
          WHERE rr.arena_id = m.arena_id
            AND lower(trim(self_vehicle.realm)) IN ('na', 'com')
      )
);

-- Legacy code stored Version's Debug representation, e.g.
-- Version { major: 15, minor: 4, patch: 0, build: Some(11965230) }.
-- Canonical benchmark metadata uses major.minor.patch and intentionally
-- ignores the client build number.
UPDATE clan_battle_sample_battle
SET game_version = substr(
    replace(replace(replace(game_version, 'Version { major: ', ''), ', minor: ', '.'), ', patch: ', '.'),
    1,
    instr(replace(replace(replace(game_version, 'Version { major: ', ''), ', minor: ', '.'), ', patch: ', '.'), ', build:') - 1
)
WHERE game_version GLOB 'Version { major: *, minor: *, patch: *, build: * }';

UPDATE local_clan_battle_player_history
SET game_version = substr(
    replace(replace(replace(game_version, 'Version { major: ', ''), ', minor: ', '.'), ', patch: ', '.'),
    1,
    instr(replace(replace(replace(game_version, 'Version { major: ', ''), ', minor: ', '.'), ', patch: ', '.'), ', build:') - 1
)
WHERE game_version GLOB 'Version { major: *, minor: *, patch: *, build: * }';
