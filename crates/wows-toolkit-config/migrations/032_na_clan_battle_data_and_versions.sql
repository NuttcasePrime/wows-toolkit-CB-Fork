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
