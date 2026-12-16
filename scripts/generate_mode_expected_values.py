#!/usr/bin/env python3
"""Build mode-specific WoWS expected-value tables from Wargaming's public API.

The WoWS Numbers endpoint remains the Random source. This generator is for
modes for which that endpoint does not publish a distinct table: Ranked and
Clan. It pools raw totals across the supplied public account sample before
computing per-battle averages; it never averages account averages.

Example:
  python scripts/generate_mode_expected_values.py \
    --application-id "$WOWS_APPLICATION_ID" \
    --region na \
    --accounts-file account_ids.txt \
    --output-dir generated-expected-values

One numeric account ID per line; blank lines and lines beginning with '#'
are ignored. Use a broad, independently selected sample for credible
server-wide expectations. A personal replay roster or one clan is not a
representative sample.
"""

from __future__ import annotations

import argparse
import hashlib
import json
import os
import sys
import time
from collections import defaultdict
from datetime import datetime, timezone
from pathlib import Path
from urllib.error import HTTPError, URLError
from urllib.parse import urlencode
from urllib.request import Request, urlopen


API_HOSTS = {
    "na": "https://api.worldofwarships.com",
    "eu": "https://api.worldofwarships.eu",
    "asia": "https://api.worldofwarships.asia",
}
MODES = {
    "ranked": ("rank_solo", "rank_div2", "rank_div3"),
    "clan": ("clan",),
}
STAT_FIELDS = ("battles", "damage_dealt", "frags", "losses", "draws")
EXTRA_FIELDS = ",".join(
    f"{mode}.{field}" for mode in ("clan", "rank_solo", "rank_div2", "rank_div3")
    for field in STAT_FIELDS
)
FIELDS = "ship_id," + EXTRA_FIELDS


def read_account_ids(path: Path) -> list[int]:
    ids: set[int] = set()
    for line_number, raw in enumerate(path.read_text(encoding="utf-8").splitlines(), 1):
        value = raw.strip()
        if not value or value.startswith("#"):
            continue
        try:
            account_id = int(value)
        except ValueError as exc:
            raise ValueError(f"{path}:{line_number}: expected a numeric account ID") from exc
        if account_id <= 0:
            raise ValueError(f"{path}:{line_number}: account ID must be positive")
        ids.add(account_id)
    if not ids:
        raise ValueError("the account list contains no usable IDs")
    return sorted(ids)


def fetch_account(base_url: str, application_id: str, account_id: int,
                  timeout: float, retries: int) -> list[dict]:
    params = urlencode({
        "application_id": application_id,
        "account_id": account_id,
        "extra": "clan,rank_solo,rank_div2,rank_div3",
        "fields": FIELDS,
    })
    url = f"{base_url}/wows/ships/stats/?{params}"
    request = Request(url, headers={"User-Agent": "wows-toolkit-mode-expectations/1.0"})
    for attempt in range(retries + 1):
        try:
            with urlopen(request, timeout=timeout) as response:
                payload = json.loads(response.read().decode("utf-8"))
            if payload.get("status") != "ok":
                raise RuntimeError(f"Wargaming API rejected account {account_id}: {payload.get('error', payload)}")
            data = payload.get("data") or {}
            rows = data.get(str(account_id)) or []
            return rows if isinstance(rows, list) else []
        except HTTPError as exc:
            if exc.code not in (429, 500, 502, 503, 504) or attempt >= retries:
                raise RuntimeError(f"Wargaming API HTTP {exc.code} for account {account_id}") from exc
            time.sleep(min(2 ** attempt, 30))
        except (URLError, TimeoutError) as exc:
            if attempt >= retries:
                raise RuntimeError(f"Wargaming API request failed for account {account_id}: {exc}") from exc
            time.sleep(min(2 ** attempt, 30))
    return []


def aggregate(accounts: list[int], base_url: str, application_id: str,
              timeout: float, retries: int, delay: float,
              min_battles_per_ship: int, selected_modes: list[str]) -> tuple[dict, dict]:
    # mode -> ship -> [battles, damage, frags, wins, losses, draws]
    totals = {mode: defaultdict(lambda: [0, 0, 0, 0, 0, 0]) for mode in selected_modes}
    successful = 0
    for index, account_id in enumerate(accounts, 1):
        rows = fetch_account(base_url, application_id, account_id, timeout, retries)
        if rows:
            successful += 1
        for ship in rows:
            ship_id = str(ship.get("ship_id", ""))
            if not ship_id:
                continue
            for target_mode, source_modes in MODES.items():
                if target_mode not in totals:
                    continue
                target = totals[target_mode][ship_id]
                for source_mode in source_modes:
                    stats = ship.get(source_mode) or {}
                    battles = int(stats.get("battles") or 0)
                    if battles <= 0:
                        continue
                    damage = int(stats.get("damage_dealt") or 0)
                    frags = int(stats.get("frags") or 0)
                    losses = int(stats.get("losses") or 0)
                    draws = int(stats.get("draws") or 0)
                    # Wargaming's clan block exposes losses/draws but may omit
                    # wins. Derive wins consistently for all mode blocks.
                    wins = max(0, battles - losses - draws)
                    target[0] += battles
                    target[1] += damage
                    target[2] += frags
                    target[3] += wins
                    target[4] += losses
                    target[5] += draws
        print(f"[{index}/{len(accounts)}] account {account_id}: {len(rows)} ship rows", file=sys.stderr)
        if index < len(accounts) and delay > 0:
            time.sleep(delay)

    generated_at = int(time.time())
    tables = {}
    metadata = {
        "generated_at": datetime.now(timezone.utc).isoformat(),
        "source": "Wargaming World of Warships ships/stats API",
        "sample_accounts_requested": len(accounts),
        "sample_accounts_with_data": successful,
        "modes": {},
    }
    for mode, ships in totals.items():
        data = {}
        total_battles = 0
        below_threshold = 0
        for ship_id, values in ships.items():
            battles, damage, frags, wins, _losses, _draws = values
            total_battles += battles
            if battles < min_battles_per_ship:
                below_threshold += 1
                continue
            if battles:
                data[ship_id] = {
                    "average_damage_dealt": damage / battles,
                    "average_frags": frags / battles,
                    "win_rate": wins / battles * 100.0,
                }
        tables[mode] = {"time": generated_at, "data": data}
        metadata["modes"][mode] = {
            "ships_with_values": len(data),
            "ships_below_threshold": below_threshold,
            "sample_battles": total_battles,
        }
    return tables, metadata


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--application-id", default=os.environ.get("WOWS_APPLICATION_ID"),
                        help="Wargaming application ID (or WOWS_APPLICATION_ID)")
    parser.add_argument("--region", choices=API_HOSTS, default="na",
                        help="Wargaming server region (default: na)")
    parser.add_argument("--accounts-file", type=Path, required=True)
    parser.add_argument("--output-dir", type=Path, required=True)
    parser.add_argument("--modes", nargs="+", choices=tuple(MODES), default=list(MODES),
                        help="modes to generate (default: ranked clan); use clan for a CB-only prototype")
    parser.add_argument("--min-battles-per-ship", type=int, default=100,
                        help="omit ship/mode entries with fewer pooled battles (default: 100)")
    parser.add_argument("--delay", type=float, default=0.25,
                        help="seconds between account requests (default: 0.25)")
    parser.add_argument("--timeout", type=float, default=20.0)
    parser.add_argument("--retries", type=int, default=3)
    args = parser.parse_args()

    if not args.application_id:
        parser.error("provide --application-id or set WOWS_APPLICATION_ID")
    if args.min_battles_per_ship < 1 or args.delay < 0 or args.timeout <= 0 or args.retries < 0:
        parser.error("threshold, delay, timeout, and retries must be non-negative (threshold/timeout positive)")

    accounts = read_account_ids(args.accounts_file)
    tables, metadata = aggregate(
        accounts, API_HOSTS[args.region], args.application_id,
        args.timeout, args.retries, args.delay, args.min_battles_per_ship, args.modes,
    )
    args.output_dir.mkdir(parents=True, exist_ok=True)
    metadata["region"] = args.region
    metadata["accounts_file_sha256"] = hashlib.sha256(args.accounts_file.read_bytes()).hexdigest()
    metadata["min_battles_per_ship"] = args.min_battles_per_ship
    metadata["requested_modes"] = args.modes

    empty_modes = [mode for mode, table in tables.items() if not table["data"]]
    if empty_modes:
        parser.error("no ship expectations could be generated for: " + ", ".join(empty_modes) +
                     "; provide a broader sample with battles in every requested mode")

    for mode, table in tables.items():
        filename_mode = "clan_battles" if mode == "clan" else mode
        target = args.output_dir / f"expected_values_{args.region}_{filename_mode}.json"
        temporary = target.with_suffix(target.suffix + ".tmp")
        temporary.write_text(json.dumps(table, separators=(",", ":"), sort_keys=True) + "\n", encoding="utf-8")
        temporary.replace(target)
    meta_path = args.output_dir / f"expected_values_{args.region}_metadata.json"
    temporary = meta_path.with_suffix(meta_path.suffix + ".tmp")
    temporary.write_text(json.dumps(metadata, indent=2, sort_keys=True) + "\n", encoding="utf-8")
    temporary.replace(meta_path)
    print(f"Wrote mode tables to {args.output_dir}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
