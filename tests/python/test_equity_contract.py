#!/usr/bin/env python3
"""M12 red tests — R-CON-01 equity read-model / env-dimension contract.

Offline stdlib unittest suite; no network, no PostgreSQL, no duckdb, no
production files. Run from the repository root:

    python3 -m unittest discover -s tests/python -p 'test_*.py' -v

Contract exercised by these tests (see TODO-M12.md T9, T10 and
docs/equity-daily-env-schema.md + docs/sql/0003_equity_daily_env*.sql):
  * Module under test: ``python/equity_contract.py`` (pure stdlib, offline,
    read-only); seed registry: ``python/equity_env_registry.json``.
  * Constants: ``SCHEMA_VERSION``; ``ENV_CLASSES == {"live", "sim"}``;
    ``DATA_STATUSES == {"complete", "partial", "missing", "conflict"}``;
    ``QUARANTINE_REASONS == {"env_conflict", "env_missing", "unregistered",
    "legacy_unknown"}``; ``ROW_COLUMNS`` (12, order below);
    ``MANIFEST_FIELDS == {"rows", "sha256", "schema_version", "captured_at",
    "source_host", "source_system", "source_batch_id", "env"}``.
  * ``ContractError(ValueError)`` is raised for every contract violation.
  * ``account_ref(source_system, market, account)`` =
    sha256("source_system|market|account".encode("utf-8")).hexdigest()[:12].
  * ``content_sha256(rows)`` = sha256 of canonical JSON: rows sorted by PK
    ``(trade_date, market, account, env_class, env_sub)``, dict keys sorted,
    separators (",", ":"), ensure_ascii=False, UTF-8 encoded.
  * Rows: 12 columns in order ``trade_date, market, account, cash,
    market_value, equity, currency, source, written_at, market_value_status,
    env_class, env_sub``; ``env_class``/``env_sub`` required and non-empty;
    PK ``(trade_date, market, account, env_class, env_sub)`` unique; cn/tw
    ``cash + market_value ≈ equity`` (abs diff <= 0.01) with finite numbers;
    crypto ``market_value is None`` + ``market_value_status == "unavailable"``.
    Legacy rows (env_class == "" or env_sub == "") are ``is_legacy_unknown``
    and never accepted by ``validate_row`` / env views.
  * Batch = ``{"envelope": {...}, "rows": [...]}``. Envelope required fields:
    ``schema_version, env_class, env_sub, env_source, market, account_ref,
    source_system, source_host, source_batch_id, trade_date,
    captured_at_utc, data_as_of, content_sha256, data_status``
    (``strategy_id`` optional). Dates are ISO ``YYYY-MM-DD``.
    ``build_batch(rows, *, env_class, env_sub, env_source, market, account,
    source_system, source_host, source_batch_id, trade_date, captured_at_utc,
    data_as_of, strategy_id=None, data_status=None, schema_version=None)``
    derives ``account_ref`` and ``content_sha256`` (and ``data_status``:
    "missing" if no rows else "complete").
  * ``batch_key(batch)`` returns the 7-tuple
    ``(env_class, env_sub, market, account_ref, trade_date, source_system,
    source_batch_id)``; ``cache_key(batch)`` returns a str containing
    env_class, env_sub, source_batch_id and content_sha256.
  * ``apply_upsert(store, rows)`` validates and upserts into ``store`` keyed
    by the 5-tuple PK, updating only the matching env row (never overwriting
    another env); returns number of rows applied.
  * ``env_rows(rows, *, env_class, env_sub)`` / ``legacy_rows(rows)`` partition
    environment views vs legacy_unknown rows.
  * ``compute_coverage(rows, *, trading_dates, expected_accounts, env_class,
    env_sub, conflict=False)`` returns ``{"min_date", "max_date",
    "missing_dates", "partial_dates", "data_status"}`` for that env view
    (other envs and legacy rows ignored; partial = date with 0 < accounts <
    expected; missing = date with no rows; conflict=True -> "conflict";
    no rows -> "missing").
  * ``load_env_registry(path=None)`` -> registry dict per infra M95
    (``schema_version, entries, conflicts``); entries match by
    ``(source_system, market, account_ref)``. ``resolve_env(registry, *,
    source_system, market, account, trade_date)`` returns ``{"ok": True,
    "env_class", "env_sub", "env_source", "matched_by": "registry"}`` or
    ``{"ok": False, "reason": <QUARANTINE_REASONS>}``: unknown account ->
    "unregistered", outside effective range / no evidence / null
    effective_from -> "env_missing", conflict entry or overlapping env
    entries -> "env_conflict". '' / None effective_to = open ended;
    effective_from/effective_to may be date or timestamp (compared by first
    10 chars against trade_date).
  * ``classify_row(row, registry, *, source_system, detected_at)`` ->
    ``{"status": "accepted", "reason": None, ...}`` or
    ``{"status": "quarantine", "reason": <reason>, "entry": <quarantine entry>}``
    (legacy row -> "legacy_unknown", no env backfill from account name/current
    switch; env mismatch vs registry -> "env_conflict").
  * ``make_quarantine_entry(row, *, reason, detected_at, source_system)`` and
    ``redact_for_sample(row, *, source_system)`` are redacted: no raw
    ``account``, no token/secret keys, no cash/market_value/equity balances.
  * ``manifest_from_rows(rows, *, captured_at, source_host, source_system,
    source_batch_id, env, schema_version=None)`` -> manifest with the 8
    MANIFEST_FIELDS; ``validate_manifest(manifest, rows=None)`` checks them
    (and rows count/sha256 when rows given); ``success_marker(manifest)`` ->
    the 8-field ``_SUCCESS`` payload.
  * ``filter_batches(batches, *, env_class, env_sub, market=None,
    account_ref=None, trade_date_from=None, trade_date_to=None)``: env_class
    and env_sub are mandatory (ContractError if None/invalid); inclusive date
    range; sorted by (trade_date, market, account_ref, source_batch_id).
"""

from __future__ import annotations

import hashlib
import json
import re
import sys
import unittest
from pathlib import Path

REPO_ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(REPO_ROOT / "python"))

import equity_contract as equity  # noqa: E402

REGISTRY_PATH = REPO_ROOT / "python" / "equity_env_registry.json"
SQL_DIR = REPO_ROOT / "docs" / "sql"
ACTIVE_DDL = SQL_DIR / "0003_equity_daily_env.sql"
ROLLBACK_DDL = SQL_DIR / "0003_equity_daily_env_rollback.sql"
INIT_MIGRATION = REPO_ROOT / "migrations" / "0001_init.sql"
# sha256 of migrations/0001_init.sql as committed; M12 must not touch it.
INIT_MIGRATION_SHA256 = (
    "204f239d378a8e2d5d737e62fa30880b7a83c92848f3b521ec791391ee8324bf"
)

EXPECTED_ROW_COLUMNS = (
    "trade_date",
    "market",
    "account",
    "cash",
    "market_value",
    "equity",
    "currency",
    "source",
    "written_at",
    "market_value_status",
    "env_class",
    "env_sub",
)
EXPECTED_ENVELOPE_REQUIRED = (
    "schema_version",
    "env_class",
    "env_sub",
    "env_source",
    "market",
    "account_ref",
    "source_system",
    "source_host",
    "source_batch_id",
    "trade_date",
    "captured_at_utc",
    "data_as_of",
    "content_sha256",
    "data_status",
)
EXPECTED_DATA_STATUSES = {"complete", "partial", "missing", "conflict"}
EXPECTED_QUARANTINE_REASONS = {
    "env_conflict",
    "env_missing",
    "unregistered",
    "legacy_unknown",
}
EXPECTED_MANIFEST_FIELDS = (
    "rows",
    "sha256",
    "schema_version",
    "captured_at",
    "source_host",
    "source_system",
    "source_batch_id",
    "env",
)
SOURCE_SYSTEM = "console:sampler"


def make_row(**over):
    base = {
        "trade_date": "2026-12-30",
        "market": "cn",
        "account": "ex_t",
        "cash": 100.0,
        "market_value": 200.0,
        "equity": 300.0,
        "currency": "CNY",
        "source": "sampler:market_data:abc123",
        "written_at": "2026-12-30T09:35:00Z",
        "market_value_status": "ok",
        "env_class": "sim",
        "env_sub": "mock",
    }
    base.update(over)
    return base


def make_legacy_row(**over):
    base = make_row(env_class="", env_sub="")
    base.update(over)
    return base


def make_crypto_row(**over):
    base = make_row(
        market="crypto",
        account="reversal",
        cash=100.0,
        market_value=None,
        equity=100.0,
        currency="USD",
        market_value_status="unavailable",
        env_class="sim",
        env_sub="paper",
    )
    base.update(over)
    return base


def canonical_sha(rows):
    ordered = sorted(
        rows,
        key=lambda r: (
            r["trade_date"],
            r["market"],
            r["account"],
            r["env_class"],
            r["env_sub"],
        ),
    )
    blob = json.dumps(
        ordered, sort_keys=True, separators=(",", ":"), ensure_ascii=False
    ).encode("utf-8")
    return hashlib.sha256(blob).hexdigest()


def make_batch(rows=None, **over):
    kwargs = {
        "env_class": "sim",
        "env_sub": "paper",
        "env_source": "registry",
        "market": "cn",
        "account": "ex_t",
        "source_system": SOURCE_SYSTEM,
        "source_host": "leaf",
        "source_batch_id": "equity-20261230-0939Z",
        "trade_date": "2026-12-30",
        "captured_at_utc": "2026-12-30T09:40:00Z",
        "data_as_of": "2026-12-30T09:39:00Z",
    }
    kwargs.update(over)
    if rows is None:
        rows = [
            make_row(
                env_class=kwargs["env_class"],
                env_sub=kwargs["env_sub"],
                market=kwargs["market"],
                account=kwargs["account"],
                trade_date=kwargs["trade_date"],
            )
        ]
    return equity.build_batch(rows, **kwargs)


def registry_entry(
    source_system,
    market,
    account,
    env_class,
    env_sub,
    effective_from,
    effective_to,
    evidence_ref="ops receipt ev-1",
):
    return {
        "source_system": source_system,
        "market": market,
        "account_ref": equity.account_ref(source_system, market, account),
        "account_label_masked": account,
        "env_class": env_class,
        "env_sub": env_sub,
        "env_source": "config mock=true + receipt mock=true",
        "effective_from": effective_from,
        "effective_to": effective_to,
        "evidence_batches": [
            {
                "batch_id": "b-20261230",
                "evidence_kind": "receipt",
                "evidence_ref": evidence_ref,
            }
        ],
        "registered_at": "2026-12-30T10:30:00Z",
        "status": "active",
    }


def make_registry(entries=None, conflicts=None):
    return {
        "schema_version": 1,
        "generated_at": "2026-12-30T10:30:00Z",
        "entries": entries or [],
        "conflicts": conflicts or [],
    }


class ConstantsTest(unittest.TestCase):
    def test_enums_and_columns(self):
        self.assertEqual(set(equity.ENV_CLASSES), {"live", "sim"})
        self.assertEqual(set(equity.DATA_STATUSES), EXPECTED_DATA_STATUSES)
        self.assertEqual(
            set(equity.QUARANTINE_REASONS), EXPECTED_QUARANTINE_REASONS
        )
        self.assertEqual(tuple(equity.ROW_COLUMNS), EXPECTED_ROW_COLUMNS)
        self.assertEqual(len(equity.ROW_COLUMNS), 12)
        self.assertEqual(set(equity.MANIFEST_FIELDS), set(EXPECTED_MANIFEST_FIELDS))
        self.assertTrue(isinstance(equity.SCHEMA_VERSION, int))
        self.assertTrue(issubclass(equity.ContractError, ValueError))


class AccountRefTest(unittest.TestCase):
    def test_account_ref_formula_and_shape(self):
        expected = hashlib.sha256(
            f"{SOURCE_SYSTEM}|cn|ex_t".encode("utf-8")
        ).hexdigest()[:12]
        ref = equity.account_ref(SOURCE_SYSTEM, "cn", "ex_t")
        self.assertEqual(ref, expected)
        self.assertRegex(ref, r"^[0-9a-f]{12}$")
        self.assertNotIn("ex_t", ref)
        self.assertNotEqual(
            ref, equity.account_ref(SOURCE_SYSTEM, "cn", "factor_maker")
        )
        self.assertNotEqual(
            ref, equity.account_ref("other:source", "cn", "ex_t")
        )


class RowValidationTest(unittest.TestCase):
    def test_valid_rows_cn_tw_crypto(self):
        equity.validate_row(make_row())
        equity.validate_row(make_row(market="tw", account="MOCK-factor_maker"))
        equity.validate_row(make_crypto_row())
        equity.validate_rows(
            [
                make_row(),
                make_row(env_class="live", env_sub="real"),
                make_crypto_row(),
            ]
        )

    def test_env_class_env_sub_required(self):
        for over in (
            {"env_class": ""},
            {"env_sub": ""},
            {"env_class": "paper"},
            {"env_class": None},
            {"env_sub": None},
        ):
            with self.subTest(over=over):
                with self.assertRaises(equity.ContractError):
                    equity.validate_row(make_row(**over))

    def test_legacy_empty_env_row_rejected_by_row_validation(self):
        with self.assertRaises(equity.ContractError):
            equity.validate_row(make_legacy_row())

    def test_missing_column_rejected(self):
        for col in ("trade_date", "market", "account", "cash", "equity", "env_sub"):
            with self.subTest(col=col):
                r = make_row()
                del r[col]
                with self.assertRaises(equity.ContractError):
                    equity.validate_row(r)

    def test_empty_market_or_account_rejected(self):
        for over in ({"market": ""}, {"account": ""}, {"currency": ""}):
            with self.subTest(over=over):
                with self.assertRaises(equity.ContractError):
                    equity.validate_row(make_row(**over))

    def test_cn_tw_balance_tolerance(self):
        equity.validate_row(make_row(cash=100.0, market_value=200.0, equity=300.005))
        with self.assertRaises(equity.ContractError):
            equity.validate_row(make_row(cash=100.0, market_value=200.0, equity=300.02))
        with self.assertRaises(equity.ContractError):
            equity.validate_row(make_row(market="tw", cash=100.0, market_value=200.0, equity=300.02))

    def test_non_finite_numbers_rejected(self):
        for bad in (float("nan"), float("inf"), float("-inf")):
            with self.subTest(bad=bad):
                with self.assertRaises(equity.ContractError):
                    equity.validate_row(make_row(equity=bad))
                with self.assertRaises(equity.ContractError):
                    equity.validate_row(make_crypto_row(cash=bad, equity=bad))

    def test_cn_tw_market_value_must_be_finite_number(self):
        with self.assertRaises(equity.ContractError):
            equity.validate_row(
                make_row(market_value=None, market_value_status="unavailable")
            )

    def test_crypto_market_value_none_and_unavailable(self):
        equity.validate_row(make_crypto_row())
        with self.assertRaises(equity.ContractError):
            equity.validate_row(
                make_crypto_row(market_value=0.0, market_value_status="unavailable")
            )
        with self.assertRaises(equity.ContractError):
            equity.validate_row(
                make_crypto_row(market_value=None, market_value_status="ok")
            )

    def test_duplicate_pk_rejected(self):
        rows = [
            make_row(),
            make_row(),  # duplicate (trade_date, market, account, env_class, env_sub)
        ]
        with self.assertRaises(equity.ContractError):
            equity.validate_rows(rows)

    def test_same_account_different_env_is_not_duplicate(self):
        rows = [
            make_row(env_class="sim", env_sub="paper", account="perp_combo", market="crypto",
                     cash=100.0, market_value=None, equity=100.0,
                     market_value_status="unavailable"),
            make_row(env_class="live", env_sub="real", account="perp_combo", market="crypto",
                     cash=150.0, market_value=None, equity=150.0,
                     market_value_status="unavailable"),
        ]
        equity.validate_rows(rows)

    def test_legacy_unknown_predicate(self):
        self.assertTrue(equity.is_legacy_unknown(make_legacy_row()))
        self.assertTrue(equity.is_legacy_unknown(make_row(env_class="", env_sub="mock")))
        self.assertTrue(equity.is_legacy_unknown(make_row(env_class="sim", env_sub="")))
        self.assertFalse(equity.is_legacy_unknown(make_row()))
        self.assertFalse(equity.is_legacy_unknown(make_crypto_row()))


class EnvelopeAndBatchTest(unittest.TestCase):
    def test_build_batch_envelope(self):
        batch = make_batch()
        env = batch["envelope"]
        for field in EXPECTED_ENVELOPE_REQUIRED:
            self.assertIn(field, env)
        self.assertEqual(env["schema_version"], equity.SCHEMA_VERSION)
        self.assertEqual(env["env_class"], "sim")
        self.assertEqual(env["env_sub"], "paper")
        self.assertEqual(env["market"], "cn")
        self.assertEqual(
            env["account_ref"], equity.account_ref(SOURCE_SYSTEM, "cn", "ex_t")
        )
        self.assertEqual(env["content_sha256"], equity.content_sha256(batch["rows"]))
        self.assertEqual(len(env["content_sha256"]), 64)
        self.assertEqual(env["data_status"], "complete")
        self.assertNotIn("account", env)

    def test_build_batch_empty_rows_is_missing(self):
        kwargs = {
            "env_class": "live",
            "env_sub": "real",
            "env_source": "registry",
            "market": "cn",
            "account": "ex_t",
            "source_system": SOURCE_SYSTEM,
            "source_host": "leaf",
            "source_batch_id": "equity-20261230-live-empty",
            "trade_date": "2026-12-30",
            "captured_at_utc": "2026-12-30T09:40:00Z",
            "data_as_of": "2026-12-30T09:39:00Z",
        }
        batch = equity.build_batch([], **kwargs)
        self.assertEqual(batch["rows"], [])
        self.assertEqual(batch["envelope"]["data_status"], "missing")
        self.assertEqual(
            batch["envelope"]["content_sha256"], equity.content_sha256([])
        )

    def test_validate_envelope_required_fields(self):
        env = make_batch()["envelope"]
        equity.validate_envelope(env)
        for field in EXPECTED_ENVELOPE_REQUIRED:
            with self.subTest(missing=field):
                bad = dict(env)
                del bad[field]
                with self.assertRaises(equity.ContractError):
                    equity.validate_envelope(bad)

    def test_validate_envelope_enums_and_formats(self):
        env = make_batch()["envelope"]
        for over in (
            {"env_class": "paper"},
            {"env_class": ""},
            {"env_sub": ""},
            {"env_sub": None},
            {"data_status": "ok"},
            {"account_ref": "not-a-hash"},
            {"account_ref": "ABCDEF012345"},
            {"trade_date": "20261230"},
            {"trade_date": "2026-13-40"},
            {"content_sha256": "abc"},
            {"schema_version": 999},
            {"env_source": ""},
            {"market": ""},
            {"source_system": ""},
        ):
            with self.subTest(over=over):
                bad = dict(env)
                bad.update(over)
                with self.assertRaises(equity.ContractError):
                    equity.validate_envelope(bad)

    def test_validate_batch_and_tamper_detection(self):
        batch = make_batch()
        equity.validate_batch(batch)

        tampered_sha = {
            "envelope": dict(batch["envelope"], content_sha256="0" * 64),
            "rows": batch["rows"],
        }
        with self.assertRaises(equity.ContractError):
            equity.validate_batch(tampered_sha)

        tampered_row = {
            "envelope": batch["envelope"],
            "rows": [dict(batch["rows"][0], equity=301.0)],
        }
        with self.assertRaises(equity.ContractError):
            equity.validate_batch(tampered_row)

        # Row env must agree with the envelope env.
        mismatched_env = {
            "envelope": batch["envelope"],
            "rows": [dict(batch["rows"][0], env_class="live", env_sub="real")],
        }
        with self.assertRaises(equity.ContractError):
            equity.validate_batch(mismatched_env)

    def test_content_sha256_deterministic_and_order_independent(self):
        rows_a = [
            make_row(trade_date="2026-12-29"),
            make_row(trade_date="2026-12-30"),
            make_row(market="cn", account="factor_maker", env_sub="paper"),
        ]
        rows_b = list(reversed(rows_a))
        sha = equity.content_sha256(rows_a)
        self.assertEqual(sha, canonical_sha(rows_a))
        self.assertEqual(sha, equity.content_sha256(rows_b))
        changed = [rows_a[0], rows_a[1], make_row(
            market="cn", account="factor_maker", env_sub="paper", equity=300.01, cash=100.01
        )]
        self.assertNotEqual(sha, equity.content_sha256(changed))
        self.assertEqual(equity.content_sha256([]), canonical_sha([]))

    def test_batch_key_and_cache_key_include_env_and_batch(self):
        b_sim = make_batch(source_batch_id="batch-A")
        b_sim_same = make_batch(source_batch_id="batch-A")
        b_live = make_batch(
            rows=[make_row(env_class="live", env_sub="real")],
            env_class="live",
            env_sub="real",
            source_batch_id="batch-A",
        )
        b_other_batch = make_batch(source_batch_id="batch-B")
        b_other_sha = make_batch(
            rows=[make_row(cash=100.0, market_value=200.0, equity=300.0, source="sampler:market_data:def456")],
            source_batch_id="batch-A",
        )

        self.assertEqual(
            tuple(equity.batch_key(b_sim)),
            (
                "sim",
                "paper",
                "cn",
                equity.account_ref(SOURCE_SYSTEM, "cn", "ex_t"),
                "2026-12-30",
                SOURCE_SYSTEM,
                "batch-A",
            ),
        )
        self.assertEqual(equity.batch_key(b_sim), equity.batch_key(b_sim_same))
        self.assertNotEqual(equity.batch_key(b_sim), equity.batch_key(b_live))
        self.assertNotEqual(equity.batch_key(b_sim), equity.batch_key(b_other_batch))

        c_sim = equity.cache_key(b_sim)
        self.assertIsInstance(c_sim, str)
        self.assertEqual(c_sim, equity.cache_key(b_sim_same))
        for token in (
            "sim",
            "paper",
            "batch-A",
            b_sim["envelope"]["content_sha256"],
        ):
            self.assertIn(token, c_sim)
        self.assertNotEqual(c_sim, equity.cache_key(b_live))
        self.assertNotEqual(c_sim, equity.cache_key(b_other_batch))
        self.assertNotEqual(c_sim, equity.cache_key(b_other_sha))


class CrossEnvIsolationTest(unittest.TestCase):
    def test_upsert_same_account_across_env_coexists(self):
        sim_row = make_row(
            market="crypto", account="perp_combo", env_class="sim", env_sub="paper",
            cash=100.0, market_value=None, equity=100.0,
            market_value_status="unavailable",
        )
        live_row = make_row(
            market="crypto", account="perp_combo", env_class="live", env_sub="real",
            cash=150.0, market_value=None, equity=150.0,
            market_value_status="unavailable",
        )
        store = {}
        self.assertEqual(equity.apply_upsert(store, [sim_row, live_row]), 2)
        self.assertEqual(len(store), 2)
        pk_sim = ("2026-12-30", "crypto", "perp_combo", "sim", "paper")
        pk_live = ("2026-12-30", "crypto", "perp_combo", "live", "real")
        self.assertIn(pk_sim, store)
        self.assertIn(pk_live, store)
        self.assertEqual(store[pk_sim]["equity"], 100.0)
        self.assertEqual(store[pk_live]["equity"], 150.0)

        # Re-upserting sim must update only the sim row.
        sim_row2 = dict(sim_row, cash=120.0, equity=120.0)
        self.assertEqual(equity.apply_upsert(store, [sim_row2]), 1)
        self.assertEqual(store[pk_sim]["equity"], 120.0)
        self.assertEqual(store[pk_live]["equity"], 150.0)

    def test_upsert_rejects_legacy_row(self):
        store = {}
        with self.assertRaises(equity.ContractError):
            equity.apply_upsert(store, [make_legacy_row()])
        self.assertEqual(store, {})

    def test_same_account_cross_env_not_associated(self):
        sim_batch = make_batch(
            rows=[make_row(market="crypto", account="perp_combo", env_class="sim",
                           env_sub="paper", cash=100.0, market_value=None,
                           equity=100.0, market_value_status="unavailable")],
            market="crypto", account="perp_combo", env_class="sim", env_sub="paper",
            source_batch_id="batch-X",
        )
        live_batch = make_batch(
            rows=[make_row(market="crypto", account="perp_combo", env_class="live",
                           env_sub="real", cash=150.0, market_value=None, equity=150.0,
                           market_value_status="unavailable")],
            market="crypto", account="perp_combo", env_class="live", env_sub="real",
            source_batch_id="batch-X",
        )
        self.assertEqual(
            sim_batch["envelope"]["account_ref"],
            live_batch["envelope"]["account_ref"],
        )
        self.assertNotEqual(equity.batch_key(sim_batch), equity.batch_key(live_batch))
        self.assertNotEqual(equity.cache_key(sim_batch), equity.cache_key(live_batch))
        self.assertEqual(
            [b["envelope"]["env_class"] for b in equity.filter_batches(
                [sim_batch, live_batch], env_class="sim", env_sub="paper")],
            ["sim"],
        )
        self.assertEqual(
            [b["envelope"]["env_class"] for b in equity.filter_batches(
                [sim_batch, live_batch], env_class="live", env_sub="real")],
            ["live"],
        )


class EnvViewsAndQuarantineTest(unittest.TestCase):
    def test_legacy_rows_excluded_from_env_views(self):
        legacy = make_legacy_row(account="ex_t")
        legacy_mock_name = make_legacy_row(
            trade_date="2026-12-29", market="tw", account="MOCK-factor_maker",
            currency="TWD",
        )
        sim = make_row(env_class="sim", env_sub="mock")
        live = make_row(env_class="live", env_sub="real", equity=300.0)
        rows = [legacy, legacy_mock_name, sim, live]

        sim_view = equity.env_rows(rows, env_class="sim", env_sub="mock")
        live_view = equity.env_rows(rows, env_class="live", env_sub="real")
        self.assertEqual([r["env_class"] for r in sim_view], ["sim"])
        self.assertEqual([r["env_class"] for r in live_view], ["live"])
        self.assertNotIn(legacy, sim_view)
        self.assertNotIn(legacy_mock_name, sim_view)
        self.assertNotIn(legacy_mock_name, live_view)
        self.assertEqual(
            equity.legacy_rows(rows), [legacy, legacy_mock_name]
        )
        # No name-based backfill: MOCK-* legacy row stays legacy_unknown.
        self.assertTrue(equity.is_legacy_unknown(legacy_mock_name))

    def test_resolve_env_effective_range_live_then_sim(self):
        registry = make_registry(
            entries=[
                registry_entry(
                    SOURCE_SYSTEM, "cn", "acct_x", "live", "real",
                    "2026-01-01", "2026-06-30",
                    evidence_ref="live receipts 2026H1",
                ),
                registry_entry(
                    SOURCE_SYSTEM, "cn", "acct_x", "sim", "paper",
                    "2026-07-01", None,
                    evidence_ref="paper journal runs from 2026-07-01",
                ),
            ]
        )
        live_res = equity.resolve_env(
            registry, source_system=SOURCE_SYSTEM, market="cn",
            account="acct_x", trade_date="2026-03-15",
        )
        self.assertTrue(live_res["ok"])
        self.assertEqual(live_res["env_class"], "live")
        self.assertEqual(live_res["env_sub"], "real")
        self.assertEqual(live_res["matched_by"], "registry")
        self.assertTrue(live_res["env_source"])

        sim_res = equity.resolve_env(
            registry, source_system=SOURCE_SYSTEM, market="cn",
            account="acct_x", trade_date="2026-08-01",
        )
        self.assertTrue(sim_res["ok"])
        self.assertEqual(sim_res["env_class"], "sim")
        self.assertEqual(sim_res["env_sub"], "paper")

        before = equity.resolve_env(
            registry, source_system=SOURCE_SYSTEM, market="cn",
            account="acct_x", trade_date="2025-12-31",
        )
        self.assertFalse(before["ok"])
        self.assertEqual(before["reason"], "env_missing")

    def test_resolve_env_quarantine_cases(self):
        registry = make_registry(
            entries=[
                registry_entry(
                    SOURCE_SYSTEM, "cn", "ex_t", "sim", "mock",
                    "2026-01-01", None,
                ),
                {
                    **registry_entry(
                        SOURCE_SYSTEM, "cn", "no_ev", "sim", "mock",
                        "2026-01-01", None,
                    ),
                    "evidence_batches": [],
                },
            ],
            conflicts=[
                {
                    "source_system": SOURCE_SYSTEM,
                    "market": "crypto",
                    "account_ref": equity.account_ref(SOURCE_SYSTEM, "crypto", "perp_combo"),
                    "env_class": None,
                    "env_sub": None,
                    "reasons": ["historical_evidence_missing", "source_ambiguous"],
                    "evidence_ref": "ops read-only SELECT DISTINCT",
                    "status": "conflict",
                }
            ],
        )
        # Unknown account.
        unknown = equity.resolve_env(
            registry, source_system=SOURCE_SYSTEM, market="cn",
            account="ghost", trade_date="2026-12-30",
        )
        self.assertFalse(unknown["ok"])
        self.assertEqual(unknown["reason"], "unregistered")

        # Conflict entry.
        conflict = equity.resolve_env(
            registry, source_system=SOURCE_SYSTEM, market="crypto",
            account="perp_combo", trade_date="2026-12-30",
        )
        self.assertFalse(conflict["ok"])
        self.assertEqual(conflict["reason"], "env_conflict")

        # No evidence -> quarantine, never defaulted to an env.
        no_ev = equity.resolve_env(
            registry, source_system=SOURCE_SYSTEM, market="cn",
            account="no_ev", trade_date="2026-12-30",
        )
        self.assertFalse(no_ev["ok"])
        self.assertEqual(no_ev["reason"], "env_missing")

    def test_resolve_env_overlap_and_null_effective_from(self):
        overlapping = make_registry(
            entries=[
                registry_entry(
                    SOURCE_SYSTEM, "cn", "dup", "live", "real",
                    "2026-01-01", "2026-12-31",
                ),
                registry_entry(
                    SOURCE_SYSTEM, "cn", "dup", "sim", "paper",
                    "2026-06-01", None,
                ),
            ]
        )
        res = equity.resolve_env(
            overlapping, source_system=SOURCE_SYSTEM, market="cn",
            account="dup", trade_date="2026-07-01",
        )
        self.assertFalse(res["ok"])
        self.assertEqual(res["reason"], "env_conflict")

        null_from = make_registry(
            entries=[
                registry_entry(
                    SOURCE_SYSTEM, "cn", "unknown_start", "sim", "mock",
                    None, "2026-06-30",
                )
            ]
        )
        res2 = equity.resolve_env(
            null_from, source_system=SOURCE_SYSTEM, market="cn",
            account="unknown_start", trade_date="2026-03-01",
        )
        self.assertFalse(res2["ok"])
        self.assertEqual(res2["reason"], "env_missing")

        no_evidence = make_registry(
            entries=[
                {
                    **registry_entry(
                        SOURCE_SYSTEM, "cn", "no_evidence", "sim", "mock",
                        "2026-01-01", None,
                    ),
                    "evidence_batches": [],
                }
            ]
        )
        res3 = equity.resolve_env(
            no_evidence, source_system=SOURCE_SYSTEM, market="cn",
            account="no_evidence", trade_date="2026-03-01",
        )
        self.assertFalse(res3["ok"])
        self.assertEqual(res3["reason"], "env_missing")

    def test_classify_row_no_backfill_and_mismatch_quarantine(self):
        registry = make_registry(
            entries=[
                registry_entry(
                    SOURCE_SYSTEM, "tw", "MOCK-factor_maker", "sim", "mock",
                    "2026-01-01", None,
                ),
                registry_entry(
                    SOURCE_SYSTEM, "cn", "ex_t", "sim", "mock",
                    "2026-01-01", None,
                ),
            ],
            conflicts=[
                {
                    "source_system": SOURCE_SYSTEM,
                    "market": "crypto",
                    "account_ref": equity.account_ref(SOURCE_SYSTEM, "crypto", "perp_combo"),
                    "reasons": ["historical_evidence_missing"],
                    "evidence_ref": "ops read-only",
                    "status": "conflict",
                }
            ],
        )
        detected = "2026-12-30T11:00:00Z"

        legacy = make_legacy_row(
            trade_date="2026-12-29", market="tw", account="MOCK-factor_maker",
            currency="TWD",
        )
        res_legacy = equity.classify_row(
            legacy, registry, source_system=SOURCE_SYSTEM, detected_at=detected
        )
        self.assertEqual(res_legacy["status"], "quarantine")
        self.assertEqual(res_legacy["reason"], "legacy_unknown")
        self.assertEqual(res_legacy["entry"]["reason"], "legacy_unknown")
        # No env was filled in from the MOCK-* account name.
        self.assertEqual(legacy["env_class"], "")
        self.assertEqual(legacy["env_sub"], "")

        sim_ok = make_row(market="cn", account="ex_t", env_class="sim", env_sub="mock")
        res_ok = equity.classify_row(
            sim_ok, registry, source_system=SOURCE_SYSTEM, detected_at=detected
        )
        self.assertEqual(res_ok["status"], "accepted")
        self.assertIsNone(res_ok["reason"])

        mismatch = make_row(market="cn", account="ex_t", env_class="live", env_sub="real")
        res_mismatch = equity.classify_row(
            mismatch, registry, source_system=SOURCE_SYSTEM, detected_at=detected
        )
        self.assertEqual(res_mismatch["status"], "quarantine")
        self.assertEqual(res_mismatch["reason"], "env_conflict")

        conflict_row = make_row(
            market="crypto", account="perp_combo", env_class="sim", env_sub="paper",
            cash=100.0, market_value=None, equity=100.0,
            market_value_status="unavailable",
        )
        res_conflict = equity.classify_row(
            conflict_row, registry, source_system=SOURCE_SYSTEM, detected_at=detected
        )
        self.assertEqual(res_conflict["status"], "quarantine")
        self.assertEqual(res_conflict["reason"], "env_conflict")

        unregistered = make_row(market="cn", account="ghost")
        res_unreg = equity.classify_row(
            unregistered, registry, source_system=SOURCE_SYSTEM, detected_at=detected
        )
        self.assertEqual(res_unreg["status"], "quarantine")
        self.assertEqual(res_unreg["reason"], "unregistered")

    def test_quarantine_entry_redaction(self):
        row = make_row(
            account="ex_t", cash=12345.67, market_value=23456.78, equity=35802.45,
            source="console:sampler", env_class="", env_sub="",
        )
        row["token"] = "secret-token-value"
        row["access_token"] = "another-secret"
        entry = equity.make_quarantine_entry(
            row,
            reason="legacy_unknown",
            detected_at="2026-12-30T11:00:00Z",
            source_system=SOURCE_SYSTEM,
        )
        self.assertEqual(entry["reason"], "legacy_unknown")
        self.assertEqual(entry["source_system"], SOURCE_SYSTEM)
        self.assertEqual(entry["source"], "console:sampler")
        self.assertEqual(entry["detected_at"], "2026-12-30T11:00:00Z")
        self.assertEqual(entry["trade_date"], "2026-12-30")
        self.assertEqual(entry["market"], "cn")
        self.assertEqual(
            entry["account_ref"], equity.account_ref(SOURCE_SYSTEM, "cn", "ex_t")
        )
        self.assertRegex(entry["account_ref"], r"^[0-9a-f]{12}$")
        for forbidden in ("account", "token", "access_token", "cash", "market_value", "equity"):
            self.assertNotIn(forbidden, entry)
        dumped = json.dumps(entry, sort_keys=True)
        self.assertNotIn("ex_t", dumped)
        self.assertNotIn("secret-token-value", dumped)
        self.assertNotIn("another-secret", dumped)
        self.assertNotIn("12345.67", dumped)
        self.assertNotIn("23456.78", dumped)
        self.assertNotIn("35802.45", dumped)
        with self.assertRaises(equity.ContractError):
            equity.make_quarantine_entry(
                row, reason="not_a_reason", detected_at="2026-12-30T11:00:00Z",
                source_system=SOURCE_SYSTEM,
            )

    def test_redact_for_sample(self):
        row = make_row(
            account="ex_t", cash=12345.67, market_value=23456.78, equity=35802.45,
        )
        row["token"] = "secret-token-value"
        sample = equity.redact_for_sample(row, source_system=SOURCE_SYSTEM)
        self.assertEqual(
            sample["account_ref"], equity.account_ref(SOURCE_SYSTEM, "cn", "ex_t")
        )
        self.assertEqual(sample["trade_date"], "2026-12-30")
        self.assertEqual(sample["market"], "cn")
        self.assertEqual(sample["env_class"], "sim")
        self.assertEqual(sample["env_sub"], "mock")
        for forbidden in ("account", "token", "cash", "market_value", "equity"):
            self.assertNotIn(forbidden, sample)
        dumped = json.dumps(sample, sort_keys=True)
        self.assertNotIn("ex_t", dumped)
        self.assertNotIn("secret-token-value", dumped)
        for balance in ("12345.67", "23456.78", "35802.45"):
            self.assertNotIn(balance, dumped)


class CoverageTest(unittest.TestCase):
    def test_partial_and_missing_dates(self):
        trading_dates = [
            "2026-12-07", "2026-12-08", "2026-12-09", "2026-12-10", "2026-12-11",
        ]
        expected = ["ex_t", "factor_maker"]
        rows = []
        for d in ("2026-12-07", "2026-12-10", "2026-12-11"):
            for acct in expected:
                rows.append(make_row(trade_date=d, account=acct, env_class="sim", env_sub="paper"))
        # 12-08 has only one of two accounts -> partial.
        rows.append(make_row(trade_date="2026-12-08", account="ex_t", env_class="sim", env_sub="paper"))
        # 12-09 has only legacy / other-env rows -> still missing for sim/paper.
        rows.append(make_legacy_row(trade_date="2026-12-09", account="ex_t"))
        rows.append(make_row(trade_date="2026-12-09", account="ex_t", env_class="live", env_sub="real"))

        cov = equity.compute_coverage(
            rows,
            trading_dates=trading_dates,
            expected_accounts=expected,
            env_class="sim",
            env_sub="paper",
        )
        self.assertEqual(cov["min_date"], "2026-12-07")
        self.assertEqual(cov["max_date"], "2026-12-11")
        self.assertEqual(cov["missing_dates"], ["2026-12-09"])
        self.assertEqual(cov["partial_dates"], ["2026-12-08"])
        self.assertEqual(cov["data_status"], "partial")

    def test_complete_coverage(self):
        trading_dates = ["2026-12-30"]
        rows = [
            make_row(trade_date="2026-12-30", account="ex_t", env_class="sim", env_sub="paper"),
            make_row(trade_date="2026-12-30", account="factor_maker", env_class="sim", env_sub="paper"),
        ]
        cov = equity.compute_coverage(
            rows,
            trading_dates=trading_dates,
            expected_accounts=["ex_t", "factor_maker"],
            env_class="sim",
            env_sub="paper",
        )
        self.assertEqual(cov["min_date"], "2026-12-30")
        self.assertEqual(cov["max_date"], "2026-12-30")
        self.assertEqual(cov["missing_dates"], [])
        self.assertEqual(cov["partial_dates"], [])
        self.assertEqual(cov["data_status"], "complete")

    def test_empty_env_is_missing(self):
        cov = equity.compute_coverage(
            [],
            trading_dates=["2026-12-30"],
            expected_accounts=["ex_t"],
            env_class="live",
            env_sub="real",
        )
        self.assertIsNone(cov["min_date"])
        self.assertIsNone(cov["max_date"])
        self.assertEqual(cov["missing_dates"], ["2026-12-30"])
        self.assertEqual(cov["partial_dates"], [])
        self.assertEqual(cov["data_status"], "missing")

    def test_conflict_status(self):
        rows = [make_row(env_class="sim", env_sub="paper")]
        cov = equity.compute_coverage(
            rows,
            trading_dates=["2026-12-30"],
            expected_accounts=["ex_t"],
            env_class="sim",
            env_sub="paper",
            conflict=True,
        )
        self.assertEqual(cov["data_status"], "conflict")


class SnapshotManifestTest(unittest.TestCase):
    def test_manifest_roundtrip_and_validation(self):
        rows = [
            make_row(),
            make_row(trade_date="2026-12-29"),
        ]
        env = {"env_class": "sim", "env_sub": "paper"}
        manifest = equity.manifest_from_rows(
            rows,
            captured_at="2026-12-30T10:00:00Z",
            source_host="leaf",
            source_system=SOURCE_SYSTEM,
            source_batch_id="equity-20261230-1000Z",
            env=env,
        )
        self.assertEqual(set(manifest.keys()), set(EXPECTED_MANIFEST_FIELDS))
        self.assertEqual(manifest["rows"], 2)
        self.assertEqual(manifest["sha256"], equity.content_sha256(rows))
        self.assertEqual(manifest["schema_version"], equity.SCHEMA_VERSION)
        self.assertEqual(manifest["captured_at"], "2026-12-30T10:00:00Z")
        self.assertEqual(manifest["source_host"], "leaf")
        self.assertEqual(manifest["source_system"], SOURCE_SYSTEM)
        self.assertEqual(manifest["source_batch_id"], "equity-20261230-1000Z")
        self.assertEqual(manifest["env"], env)
        equity.validate_manifest(manifest, rows=rows)

        for field in EXPECTED_MANIFEST_FIELDS:
            with self.subTest(missing=field):
                bad = dict(manifest)
                del bad[field]
                with self.assertRaises(equity.ContractError):
                    equity.validate_manifest(bad)

        bad_rows = dict(manifest, rows=3)
        with self.assertRaises(equity.ContractError):
            equity.validate_manifest(bad_rows, rows=rows)
        with self.assertRaises(equity.ContractError):
            equity.validate_manifest(manifest, rows=rows[:1])

        bad_sha = dict(manifest, sha256="0" * 64)
        with self.assertRaises(equity.ContractError):
            equity.validate_manifest(bad_sha, rows=rows)

        bad_env = dict(manifest, env={"env_class": "paper", "env_sub": "paper"})
        with self.assertRaises(equity.ContractError):
            equity.validate_manifest(bad_env)

        marker = equity.success_marker(manifest)
        self.assertEqual(
            marker, {k: manifest[k] for k in EXPECTED_MANIFEST_FIELDS}
        )
        equity.validate_manifest(marker)


class EnvRegistrySeedTest(unittest.TestCase):
    def setUp(self):
        self.assertTrue(REGISTRY_PATH.exists(), f"missing seed {REGISTRY_PATH}")
        self.registry = equity.load_env_registry()
        self.loaded_default = equity.load_env_registry(REGISTRY_PATH)

    def test_seed_shape_and_required_entry_fields(self):
        reg = self.registry
        self.assertEqual(reg["schema_version"], 1)
        self.assertIsInstance(reg["entries"], list)
        self.assertIsInstance(reg["conflicts"], list)
        self.assertTrue(reg["entries"], "seed must contain active entries")
        self.assertEqual(self.loaded_default, reg)
        for entry in reg["entries"]:
            for field in (
                "source_system",
                "market",
                "account_ref",
                "effective_from",
                "effective_to",
                "status",
            ):
                self.assertIn(field, entry)
            self.assertIn(entry["status"], {"active", "deprecated", "conflict"})
            if entry["status"] == "active":
                self.assertIn(entry["env_class"], equity.ENV_CLASSES)
                self.assertTrue(entry["env_sub"])
                self.assertTrue(entry["evidence_batches"])
                for ev in entry["evidence_batches"]:
                    self.assertTrue(ev.get("evidence_ref"))
        raw = REGISTRY_PATH.read_text(encoding="utf-8")
        for forbidden in ("secret-token", "api_key", "password", "access_token"):
            self.assertNotIn(forbidden, raw)

    def test_active_account_mappings_and_resolution(self):
        expected = [
            ("cn", "ex_t", "sim", "mock"),
            ("cn", "factor_maker", "sim", "paper"),
            ("tw", "MOCK-factor_maker", "sim", "mock"),
            ("crypto", "reversal", "sim", "paper"),
        ]
        for market, account, env_class, env_sub in expected:
            with self.subTest(market=market, account=account):
                ref = equity.account_ref(SOURCE_SYSTEM, market, account)
                matches = [
                    e for e in self.registry["entries"]
                    if e.get("source_system") == SOURCE_SYSTEM
                    and e.get("market") == market
                    and e.get("account_ref") == ref
                    and e.get("status") == "active"
                ]
                self.assertEqual(len(matches), 1)
                self.assertEqual(matches[0]["env_class"], env_class)
                self.assertEqual(matches[0]["env_sub"], env_sub)
                self.assertTrue(matches[0]["evidence_batches"])
                self.assertIn("effective_from", matches[0])
                self.assertIn("effective_to", matches[0])

                res = equity.resolve_env(
                    self.registry,
                    source_system=SOURCE_SYSTEM,
                    market=market,
                    account=account,
                    trade_date="2026-12-30",
                )
                self.assertTrue(res["ok"], res)
                self.assertEqual(res["env_class"], env_class)
                self.assertEqual(res["env_sub"], env_sub)

    def test_perp_combo_conflict_quarantine(self):
        ref = equity.account_ref(SOURCE_SYSTEM, "crypto", "perp_combo")
        conflicts = list(self.registry["conflicts"])
        for entry in self.registry["entries"]:
            if entry.get("status") == "conflict":
                conflicts.append(entry)
        matching = [
            c for c in conflicts
            if c.get("source_system") == SOURCE_SYSTEM
            and c.get("market") == "crypto"
            and c.get("account_ref") == ref
        ]
        self.assertTrue(matching, "perp_combo must be listed as conflict in seed")
        res = equity.resolve_env(
            self.registry,
            source_system=SOURCE_SYSTEM,
            market="crypto",
            account="perp_combo",
            trade_date="2026-12-30",
        )
        self.assertFalse(res["ok"])
        self.assertEqual(res["reason"], "env_conflict")

    def test_dormant_accounts_unclassified(self):
        dormant = [
            ("cn", "default"),
            ("crypto", "main"),
            ("tw", "MOCK-tw-nh-rev"),
        ]
        for market, account in dormant:
            with self.subTest(market=market, account=account):
                ref = equity.account_ref(SOURCE_SYSTEM, market, account)
                active = [
                    e for e in self.registry["entries"]
                    if e.get("source_system") == SOURCE_SYSTEM
                    and e.get("market") == market
                    and e.get("account_ref") == ref
                    and e.get("status") == "active"
                ]
                self.assertEqual(active, [])
                res = equity.resolve_env(
                    self.registry,
                    source_system=SOURCE_SYSTEM,
                    market=market,
                    account=account,
                    trade_date="2026-12-30",
                )
                self.assertFalse(res["ok"])
                self.assertIn(res["reason"], equity.QUARANTINE_REASONS)


class BatchFilterReplayTest(unittest.TestCase):
    def setUp(self):
        self.b1 = make_batch(
            rows=[make_row(trade_date="2026-12-29", env_class="sim", env_sub="paper")],
            trade_date="2026-12-29",
            source_batch_id="batch-1229",
        )
        self.b2 = make_batch(
            rows=[make_row(trade_date="2026-12-30", env_class="sim", env_sub="paper")],
            trade_date="2026-12-30",
            source_batch_id="batch-1230",
        )
        self.b3 = make_batch(
            rows=[make_row(trade_date="2026-12-30", account="factor_maker",
                           env_class="sim", env_sub="mock")],
            env_sub="mock",
            account="factor_maker",
            source_batch_id="batch-1230-fm",
        )
        self.b4 = make_batch(
            rows=[make_row(trade_date="2026-12-30", env_class="live", env_sub="real")],
            env_class="live",
            env_sub="real",
            source_batch_id="batch-1230-live",
        )
        self.batches = [self.b4, self.b1, self.b3, self.b2]

    def test_filter_by_env_and_range(self):
        ex_t_ref = equity.account_ref(SOURCE_SYSTEM, "cn", "ex_t")
        sim_paper = equity.filter_batches(
            self.batches, env_class="sim", env_sub="paper", market="cn",
            account_ref=ex_t_ref,
        )
        self.assertEqual(
            [b["envelope"]["source_batch_id"] for b in sim_paper],
            ["batch-1229", "batch-1230"],
        )
        ranged = equity.filter_batches(
            self.batches, env_class="sim", env_sub="paper",
            trade_date_from="2026-12-30", trade_date_to="2026-12-30",
        )
        self.assertEqual(
            [b["envelope"]["source_batch_id"] for b in ranged],
            ["batch-1230"],
        )
        live = equity.filter_batches(self.batches, env_class="live", env_sub="real")
        self.assertEqual(
            [b["envelope"]["source_batch_id"] for b in live],
            ["batch-1230-live"],
        )
        mock = equity.filter_batches(self.batches, env_class="sim", env_sub="mock")
        self.assertEqual(
            [b["envelope"]["source_batch_id"] for b in mock],
            ["batch-1230-fm"],
        )
        empty = equity.filter_batches(
            self.batches, env_class="sim", env_sub="paper", market="tw"
        )
        self.assertEqual(empty, [])

    def test_filter_requires_env(self):
        for kwargs in (
            {"env_class": None, "env_sub": "paper"},
            {"env_class": "sim", "env_sub": None},
            {"env_class": "sim", "env_sub": ""},
            {"env_class": "paper", "env_sub": "paper"},
            {"env_class": "sim", "env_sub": None},
        ):
            with self.subTest(kwargs=kwargs):
                with self.assertRaises(equity.ContractError):
                    equity.filter_batches(self.batches, **kwargs)


class DdlDraftTest(unittest.TestCase):
    def setUp(self):
        self.assertTrue(ACTIVE_DDL.exists(), f"missing {ACTIVE_DDL}")
        self.assertTrue(ROLLBACK_DDL.exists(), f"missing {ROLLBACK_DDL}")
        self.active = ACTIVE_DDL.read_text(encoding="utf-8")
        self.rollback = ROLLBACK_DDL.read_text(encoding="utf-8")

    def test_active_ddl_adds_env_columns_and_new_pk(self):
        self.assertIn("env_class", self.active)
        self.assertIn("env_sub", self.active)
        self.assertIn("equity_daily_env_pkey", self.active)
        self.assertRegex(
            self.active,
            r"PRIMARY\s+KEY\s*\(\s*trade_date\s*,\s*market\s*,\s*account\s*,\s*env_class\s*,\s*env_sub\s*\)",
        )
        self.assertRegex(
            self.active,
            r"DROP\s+CONSTRAINT\s+equity_daily_pkey",
        )
        self.assertIn("ADD COLUMN IF NOT EXISTS env_class", self.active)
        self.assertIn("ADD COLUMN IF NOT EXISTS env_sub", self.active)
        upper = self.active.upper()
        for forbidden in (
            "DROP COLUMN",
            "ALTER COLUMN",
            "RENAME COLUMN",
            "DELETE FROM",
            "TRUNCATE",
        ):
            self.assertNotIn(forbidden, upper)
        self.assertIn("DEFAULT ''", self.active)

    def test_rollback_has_duplicate_guard_and_restores_old_pk(self):
        self.assertIn("equity_daily_pkey", self.rollback)
        self.assertIn("RAISE EXCEPTION", self.rollback.upper())
        self.assertRegex(
            self.rollback,
            r"GROUP\s+BY\s+trade_date\s*,\s*market\s*,\s*account",
        )
        self.assertRegex(self.rollback, r"HAVING\s+count\(\*\)\s*>\s*1")
        self.assertIn("ROLLBACK", self.rollback.upper())
        self.assertIn("DROP CONSTRAINT IF EXISTS equity_daily_env_pkey", self.rollback)
        self.assertIn("PRIMARY KEY (trade_date, market, account)", self.rollback)
        upper = self.rollback.upper()
        for forbidden in ("DELETE FROM", "TRUNCATE", "DROP TABLE"):
            self.assertNotIn(forbidden, upper)

    def test_init_migration_untouched(self):
        digest = hashlib.sha256(INIT_MIGRATION.read_bytes()).hexdigest()
        self.assertEqual(digest, INIT_MIGRATION_SHA256)


if __name__ == "__main__":
    unittest.main()
