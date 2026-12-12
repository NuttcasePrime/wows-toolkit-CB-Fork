# Battle-mode expected-value data

## Source policy

- **Random:** retain the published WoWS Numbers expected-values endpoint and its existing table. This preserves the app's current Random PR formula and reference data.
- **Ranked:** use Wargaming ship statistics from Ranked battles only (\`rank_solo\`, \`rank_div2\`, and \`rank_div3\`).
- **Clan:** use Wargaming ship statistics from Clan battles only (\`clan\`).
- Never substitute Random expectations for a missing Ranked or Clan ship entry. A mode/ship without a usable expectation is unrated until its matching table is available.

The current WoWS Numbers endpoint used by the app is
\`https://api.wows-numbers.com/personal/rating/expected/json/\`. Its published documentation describes the PR formula and expected-value table, but does not document a mode selector. The table is therefore treated as Random-only.

## Generating the Ranked and Clan tables

The helper \`scripts/generate_mode_expected_values.py\` queries Wargaming's public
\`wows/ships/stats/\` endpoint. It pools the raw battle, damage, frag, loss and
draw totals for each ship across the supplied account sample, then calculates
per-battle damage, frags and win rate. It does **not** average account-level
averages, which would give low-battle accounts disproportionate influence.

Wargaming exposes separate \`clan\`, \`rank_solo\`, \`rank_div2\` and
\`rank_div3\` blocks. The three Ranked blocks are pooled into one Ranked
expectation because replay metadata currently classifies Ranked as one
battle type and does not reliably distinguish the division queue. Clan is
kept separate.

Example:

\`\`\`sh
export WOWS_APPLICATION_ID="your-public-wargaming-application-id"
python scripts/generate_mode_expected_values.py \\\\
  --region na \\\\
  --accounts-file account_ids_na.txt \\\\
  --output-dir generated-expected-values
\`\`\`

The account file contains one numeric account ID per line. Blank lines and
lines beginning with \`#\` are ignored. The script writes:

- \`expected_values_ranked.json\`
- \`expected_values_clan.json\`
- \`expected_values_metadata.json\`

The two data files use the same \`time\` / \`data\` JSON shape already consumed
by the PR calculation. Metadata records the API region, sample size, input
file hash, generated time, and per-mode coverage. The default minimum is 100
pooled battles per ship/mode; use \`--min-battles-per-ship\` to change it.

## Sampling quality and region

A large, broad sample is essential. A player's own replay index, a single
clan, or a small group of highly active accounts is not a sound server-wide
baseline. Use accounts sampled across the player population and ensure the
sample actually contains battles in both Ranked and Clan. Hidden profiles and
accounts without mode battles are naturally omitted by the API.

Generate and retain datasets separately for each server region. Do not merge
NA, EU and ASIA samples without a deliberate decision to make a cross-region
baseline. The application-side region selection and loading of these generated
tables must be wired before these files can affect ratings; this helper alone
does not alter the app's runtime rating behavior.
