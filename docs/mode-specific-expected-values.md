# Battle-mode expected-value data

## Source policy

- **Random:** retain the published WoWS Numbers expected-values endpoint and its existing table.
- **Ranked:** use Wargaming ship statistics from Ranked battles only (`rank_solo`, `rank_div2`, and `rank_div3`).
- **Clan Battles (CB):** use Wargaming ship statistics from Clan Battles only (`clan`).
- Never substitute Random expectations for a missing Ranked or Clan ship entry. A mode/ship without a usable expectation is unrated until its matching table is available.

The current WoWS Numbers endpoint used by the app is
`https://api.wows-numbers.com/personal/rating/expected/json/`. Its published documentation describes the PR formula and expected-value table, but does not document a mode selector. The table is therefore treated as Random-only.

## Local Clan Battles replay collection

The replay index now collects a local Clan Battles sample while it indexes eligible
replays. Collection is automatic and local-only; it does not upload replay files or
contributions anywhere.

Each sample stores the battle's region, timestamp, arena ID, map, game mode and game
version, plus the ship ID, damage, frags and outcome for each human player whose server
results are present. Both teams are included. Player names, account IDs, clan tags and
replay contents are deliberately discarded before persistence.

Different recordings of the same battle share the arena-based key (region, timestamp and
arena ID). The first complete sample wins; later perspectives are ignored, preventing a
match from receiving extra weight when multiple players import their copies. The local
SQLite database stores the sample in dedicated tables. It is not part of the existing
ShipBuilds sharing feature.

After a new sample is stored, the app regenerates
`expected_values_<region>_clan_battles.json` and its metadata in the toolkit data
directory. The initial minimum is one ship-battle so small personal samples can be used
for early testing; the metadata preserves each ship's sample count and marks the source
as local replays. This is a provisional baseline, not a server-wide estimate. A low
sample count affects confidence only; it does not alter PR or MC calculations.

To collect older replays, run a full replay-index refresh after installing this build.
A normal incremental index only reads files it has not indexed before. The local sample
database is independent of the replay index, so duplicate battles remain deduplicated
during a refresh.

## Generating the Ranked and Clan tables

The helper `scripts/generate_mode_expected_values.py` queries Wargaming's public
`wows/ships/stats/` endpoint. It pools raw battle, damage, frag, loss and draw totals
for each ship across the supplied account sample, then calculates per-battle damage,
frags and win rate. It does not average account-level averages.

Wargaming exposes separate `clan`, `rank_solo`, `rank_div2` and
`rank_div3` blocks. The three Ranked blocks are pooled into one Ranked expectation
because replay metadata currently classifies Ranked as one battle type and does not
reliably distinguish the division queue. Clan Battles remain separate.

Example:

```sh
export WOWS_APPLICATION_ID="your-public-wargaming-application-id"
python scripts/generate_mode_expected_values.py --accounts-file account_ids_na.txt --output-dir generated-expected-values/na

# For an initial Clan Battles-only prototype, generate just the CB table:
python scripts/generate_mode_expected_values.py --modes clan --accounts-file account_ids_na.txt --output-dir generated-expected-values/na
```

The account file contains one numeric account ID per line. Blank lines and lines
beginning with `#` are ignored. The script defaults to NA when `--region` is omitted. Region is also embedded in each filename, so datasets cannot silently overwrite one another. The script writes:

- `expected_values_na_ranked.json`
- `expected_values_na_clan_battles.json`
- `expected_values_na_metadata.json`

Use `--modes clan` to generate only the Clan Battles table while the sample is still being assembled; omit `--modes` to generate both Ranked and Clan Battles. The data files use the same `time` / `data` JSON shape consumed by the PR calculation.
Metadata records the API region, sample size, input file hash, generated time and per-mode
coverage. The default minimum is 100 pooled battles per ship/mode; use
`--min-battles-per-ship` to change it.

## Sampling quality and region

A large, broad sample is essential. A personal replay index, a single clan, or a small
group of highly active accounts is not a sound server-wide baseline. For an initial CB
prototype, replay participants from many different teams/clans can seed the account list;
Wargaming's WoWS `clans/info` method can also return a clan's current member IDs when
requested with `extra=members`. That roster is current, not historical, so it must not be
treated as the exact roster at the time of an older replay. A replay-derived, multi-clan
sample is useful for testing and can grow as more replays are imported, but its metadata
must identify it as a provisional sample rather than a server-wide baseline.

The generator currently accepts a prepared account-ID file; it does not yet discover
accounts or clan rosters itself. Hidden profiles and accounts without mode battles are
naturally omitted by the API.

Generate and retain datasets separately for each server region. Do not merge NA, EU and
ASIA samples without a deliberate decision to make a cross-region baseline.
The runtime now loads the NA files from the toolkit storage directory alongside `pr_expected_values.json`:

- `expected_values_na_ranked.json` supplies Ranked PR and MC.
- `expected_values_na_clan_battles.json` supplies Clan Battles PR and MC.

On Windows, that directory is `%APPDATA%\\WoWs Toolkit\\data` (normally under `C:\\Users\\<you>\\AppData\\Roaming`). Copy the two generated JSON files there before launching the app. The runtime keeps all three tables separate and selects by each replay's `gameType` / `matchGroup`; a missing mode table never falls back to Random. The existing WoWS Numbers cache continues to supply Random values.
