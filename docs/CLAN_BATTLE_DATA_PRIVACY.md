# Clan Battles data storage and privacy

This document describes the Clan Battles data added by the KAT-independent WoWS Toolkit fork. It is intentionally specific about the new local history and expected-value collector; it is not a complete inventory of every pre-existing table or feature in WoWS Toolkit.

## Local-only player history

When a Clan Battles replay is indexed, the application extracts a compact record for each human player on both teams. Records are stored in the local SQLite database and are used to show per-player, per-ship historical context in the Confidence tooltip.

The local history record contains:

- Battle key: a stable identifier used to deduplicate different recordings of the same battle.
- Account ID: a local-only stable player key, used to associate that player's records across replays.
- Ship ID.
- Region.
- Battle timestamp.
- Game version and battle mode.
- Damage, when the replay contains it.
- Match Contribution (MC), when it can be calculated.
- MC calculation version and the expected-values snapshot timestamp used for that calculation.
- Record source.

The local history table does **not** store player display names, clan tags, chat messages, or copies of replay files. It does not need those fields to calculate the historical summaries. Account IDs remain in the local database so the application can recognize the same player in later replays.

The tooltip can summarize recorded match count, average damage, average MC, and recent five-match trends. Historical MC comparisons are only included when the stored calculation version and expected-values snapshot match the current calculation context; otherwise MC history is marked unavailable rather than mixing unlike values.

## Separate expected-value samples

The application also maintains a separate, non-account-linked contribution sample dataset used to generate Clan Battles expected values. It contains:

- Battle-level region, timestamp, map, game mode, game version, and season metadata.
- Per-ship damage, frags, and battle outcome.

This sample dataset does not contain player account IDs, display names, or clan tags. It is the input to the local Clan Battles expected-values table and its metadata, including per-ship sample counts.

The local player-history table and the expected-value sample tables are deliberately separate. The former supports private historical context; the latter supports rating benchmarks.

## Sharing and uploads

These Clan Battles records are stored locally by the application. This feature does not automatically upload local player history, account IDs, or replay files.

Expected values are generated locally from the separate aggregate-oriented sample tables. Any future public or shared expected-values dataset should be built from aggregate artifacts, not from the local player-history table. Any future clan-wide database, import/export workflow, or voluntary contribution tool will require a separate, explicit design and clear disclosure of what is shared. None of those future sharing workflows is enabled by this implementation.

## Why the account ID is retained locally

A stable account identifier is the smallest reliable key for joining a player's match records across different replays and recording perspectives. Names and clan tags can change and are unnecessary for the historical calculations, so they are not duplicated into this table.

## Storage location

The data lives in the application's local SQLite database under the user's WoWS Toolkit application-data directory. On Windows, the default location is:

`%APPDATA%\WoWs Toolkit\data\wows_toolkit.db`

Deleting this local database removes the locally stored history and sample records. Reindexing available replays can rebuild the records from those replay files.
