CREATE TABLE clan_battle_sample_battle (
    battle_key TEXT PRIMARY KEY NOT NULL,
    region TEXT,
    played_at TEXT NOT NULL,
    map TEXT NOT NULL,
    game_mode TEXT NOT NULL,
    game_version TEXT NOT NULL,
    season TEXT,
    source TEXT NOT NULL DEFAULT 'local_replay'
);

CREATE TABLE clan_battle_sample_ship (
    battle_key TEXT NOT NULL REFERENCES clan_battle_sample_battle(battle_key) ON DELETE CASCADE,
    slot INTEGER NOT NULL,
    ship_id INTEGER NOT NULL,
    damage INTEGER NOT NULL,
    frags INTEGER NOT NULL,
    outcome TEXT NOT NULL CHECK (outcome IN ('win', 'loss', 'draw')),
    PRIMARY KEY (battle_key, slot)
);

CREATE INDEX clan_battle_sample_ship_by_ship
    ON clan_battle_sample_ship(ship_id, outcome);
