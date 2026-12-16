-- Local-only Clan Battle player history. Unlike clan_battle_sample_ship, this
-- table deliberately retains account IDs so the client can build per-player
-- historical context. It is never exported to the public expected-values data.
CREATE TABLE local_clan_battle_player_history (
    battle_key TEXT NOT NULL,
    account_id INTEGER NOT NULL,
    ship_id INTEGER NOT NULL,
    region TEXT,
    played_at TEXT NOT NULL,
    game_version TEXT NOT NULL,
    game_mode TEXT NOT NULL DEFAULT 'clan_battles',
    damage INTEGER,
    match_contribution REAL,
    match_contribution_version TEXT,
    source TEXT NOT NULL DEFAULT 'local_replay',
    PRIMARY KEY (battle_key, account_id)
);

CREATE INDEX local_clan_battle_history_by_player_ship
    ON local_clan_battle_player_history(account_id, ship_id, played_at DESC);

CREATE INDEX local_clan_battle_history_by_ship
    ON local_clan_battle_player_history(ship_id, played_at DESC);
