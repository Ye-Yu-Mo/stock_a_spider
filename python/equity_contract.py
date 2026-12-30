#!/usr/bin/env python3
"""R-CON-01 equity read-model / env-dimension contract (offline, read-only).

Pure Python stdlib. No network, no PostgreSQL, no duckdb, no production files.
See docs/equity-daily-env-schema.md and TODO-M12.md for the contract; the
test suite is tests/python/test_equity_contract.py.

This module is a contract library only: it validates rows/envelopes, resolves
environment ownership from the equity EnvRegistry seed, classifies quarantine
rows, computes coverage/data_status, canonical content hashes, manifest /
``_SUCCESS`` payloads, and replays batch filters. It never touches a database.
"""

from __future__ import annotations

import hashlib
import json
import math
import re
from datetime import date
from pathlib import Path

SCHEMA_VERSION = 1

ENV_CLASSES = frozenset({"live", "sim"})
DATA_STATUSES = frozenset({"complete", "partial", "missing", "conflict"})
QUARANTINE_REASONS = frozenset(
    {"env_conflict", "env_missing", "unregistered", "legacy_unknown"}
)

ROW_COLUMNS = (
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

ENVELOPE_REQUIRED = (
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

MANIFEST_FIELDS = (
    "rows",
    "sha256",
    "schema_version",
    "captured_at",
    "source_host",
    "source_system",
    "source_batch_id",
    "env",
)

BALANCE_TOLERANCE = 0.01
_CRYPTO_MARKETS = frozenset({"crypto"})
_BALANCE_MARKETS = frozenset({"cn", "tw"})

_DATE_RE = re.compile(r"^\d{4}-\d{2}-\d{2}$")
_ACCOUNT_REF_RE = re.compile(r"^[0-9a-f]{12}$")
_SHA256_RE = re.compile(r"^[0-9a-f]{64}$")
_TIMESTAMP_RE = re.compile(
    r"^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}(?:\.\d+)?(?:Z|[+-]\d{2}:?\d{2})?$"
)

DEFAULT_REGISTRY_PATH = Path(__file__).resolve().with_name(
    "equity_env_registry.json"
)

_SAFE_SAMPLE_FIELDS = (
    "trade_date",
    "market",
    "account_ref",
    "currency",
    "source",
    "written_at",
    "market_value_status",
    "env_class",
    "env_sub",
)


class ContractError(ValueError):
    """Raised for every equity contract violation (fail-closed)."""


# ---------------------------------------------------------------------------
# Small validators
# ---------------------------------------------------------------------------


def _require_non_empty_str(value, name):
    if not isinstance(value, str) or not value:
        raise ContractError(f"{name} must be a non-empty string")
    return value


def _validate_date_str(value, name):
    if not isinstance(value, str) or not _DATE_RE.match(value):
        raise ContractError(f"{name} must be an ISO date YYYY-MM-DD: {value!r}")
    try:
        date.fromisoformat(value)
    except ValueError as exc:
        raise ContractError(f"invalid {name}: {value!r}") from exc
    return value


def _validate_timestamp_str(value, name):
    if not isinstance(value, str) or not _TIMESTAMP_RE.match(value):
        raise ContractError(f"{name} must be an ISO-8601 timestamp: {value!r}")
    _validate_date_str(value[:10], name)
    return value


def _validate_env_pair(env_class, env_sub):
    if env_class not in ENV_CLASSES:
        raise ContractError(
            f"env_class must be one of {sorted(ENV_CLASSES)}: {env_class!r}"
        )
    _require_non_empty_str(env_sub, "env_sub")


def _is_finite_number(value):
    return (
        isinstance(value, (int, float))
        and not isinstance(value, bool)
        and math.isfinite(value)
    )


def _require_finite(value, name):
    if not _is_finite_number(value):
        raise ContractError(f"{name} must be a finite number: {value!r}")
    return float(value)


# ---------------------------------------------------------------------------
# account_ref / content_sha256
# ---------------------------------------------------------------------------


def account_ref(source_system, market, account):
    """Stable masked account reference: sha256(source_system|market|account)[:12]."""
    _require_non_empty_str(source_system, "source_system")
    _require_non_empty_str(market, "market")
    _require_non_empty_str(account, "account")
    raw = f"{source_system}|{market}|{account}".encode("utf-8")
    return hashlib.sha256(raw).hexdigest()[:12]


def _row_pk(row):
    return (
        row["trade_date"],
        row["market"],
        row["account"],
        row["env_class"],
        row["env_sub"],
    )


def content_sha256(rows):
    """sha256 of canonical JSON: rows sorted by PK, keys sorted, compact UTF-8."""
    ordered = sorted(rows, key=_row_pk)
    blob = json.dumps(
        ordered, sort_keys=True, separators=(",", ":"), ensure_ascii=False
    ).encode("utf-8")
    return hashlib.sha256(blob).hexdigest()


# ---------------------------------------------------------------------------
# Row validation
# ---------------------------------------------------------------------------


def is_legacy_unknown(row):
    """True when env_class/env_sub is empty/None (historical unclassified row)."""
    if not isinstance(row, dict):
        return False
    env_class = row.get("env_class")
    env_sub = row.get("env_sub")
    return env_class in (None, "") or env_sub in (None, "")


def validate_row(row):
    if not isinstance(row, dict):
        raise ContractError("row must be a dict")
    missing = [col for col in ROW_COLUMNS if col not in row]
    if missing:
        raise ContractError(f"row missing required columns: {missing}")

    _validate_env_pair(row["env_class"], row["env_sub"])
    _validate_date_str(row["trade_date"], "trade_date")
    _require_non_empty_str(row["market"], "market")
    _require_non_empty_str(row["account"], "account")
    _require_non_empty_str(row["currency"], "currency")
    _require_non_empty_str(row["source"], "source")
    _require_non_empty_str(row["written_at"], "written_at")
    _require_non_empty_str(row["market_value_status"], "market_value_status")

    cash = _require_finite(row["cash"], "cash")
    equity = _require_finite(row["equity"], "equity")
    market = row["market"]
    status = row["market_value_status"]

    if market in _CRYPTO_MARKETS:
        if row["market_value"] is not None:
            raise ContractError("crypto market_value must be None")
        if status != "unavailable":
            raise ContractError(
                "crypto market_value_status must be 'unavailable'"
            )
        return row

    if market in _BALANCE_MARKETS:
        if row["market_value"] is None:
            raise ContractError(f"{market} market_value must be a finite number")
        market_value = _require_finite(row["market_value"], "market_value")
        if status == "unavailable":
            raise ContractError(
                f"{market} market_value_status cannot be 'unavailable'"
            )
        if abs(cash + market_value - equity) > BALANCE_TOLERANCE + 1e-9:
            raise ContractError(
                "cash + market_value must equal equity within 0.01"
            )
        return row

    # Unknown market: still require finite values and consistent balance.
    if row["market_value"] is None:
        raise ContractError("market_value must be a finite number")
    market_value = _require_finite(row["market_value"], "market_value")
    if abs(cash + market_value - equity) > BALANCE_TOLERANCE + 1e-9:
        raise ContractError("cash + market_value must equal equity within 0.01")
    return row


def validate_rows(rows):
    if not isinstance(rows, (list, tuple)):
        raise ContractError("rows must be a list")
    seen = set()
    for row in rows:
        validate_row(row)
        pk = _row_pk(row)
        if pk in seen:
            raise ContractError(f"duplicate primary key: {pk}")
        seen.add(pk)
    return rows


# ---------------------------------------------------------------------------
# Envelope / batch
# ---------------------------------------------------------------------------


def validate_envelope(env):
    if not isinstance(env, dict):
        raise ContractError("envelope must be a dict")
    missing = [field for field in ENVELOPE_REQUIRED if field not in env]
    if missing:
        raise ContractError(f"envelope missing required fields: {missing}")

    schema_version = env["schema_version"]
    if isinstance(schema_version, bool) or schema_version != SCHEMA_VERSION:
        raise ContractError(
            f"schema_version must be {SCHEMA_VERSION}: {schema_version!r}"
        )
    _validate_env_pair(env["env_class"], env["env_sub"])
    _require_non_empty_str(env["env_source"], "env_source")
    _require_non_empty_str(env["market"], "market")
    ref = env["account_ref"]
    if not isinstance(ref, str) or not _ACCOUNT_REF_RE.match(ref):
        raise ContractError(f"account_ref must be 12 lowercase hex: {ref!r}")
    _require_non_empty_str(env["source_system"], "source_system")
    _require_non_empty_str(env["source_host"], "source_host")
    _require_non_empty_str(env["source_batch_id"], "source_batch_id")
    _validate_date_str(env["trade_date"], "trade_date")
    _validate_timestamp_str(env["captured_at_utc"], "captured_at_utc")
    _validate_timestamp_str(env["data_as_of"], "data_as_of")
    sha = env["content_sha256"]
    if not isinstance(sha, str) or not _SHA256_RE.match(sha):
        raise ContractError(f"content_sha256 must be sha256 hex: {sha!r}")
    if env["data_status"] not in DATA_STATUSES:
        raise ContractError(
            f"data_status must be one of {sorted(DATA_STATUSES)}: "
            f"{env['data_status']!r}"
        )
    if "strategy_id" in env and env["strategy_id"] is not None:
        if not isinstance(env["strategy_id"], str):
            raise ContractError("strategy_id must be a string")
    return env


def validate_batch(batch):
    if not isinstance(batch, dict):
        raise ContractError("batch must be a dict")
    if "envelope" not in batch or "rows" not in batch:
        raise ContractError("batch must have 'envelope' and 'rows'")
    env = validate_envelope(batch["envelope"])
    rows = batch["rows"]
    if not isinstance(rows, (list, tuple)):
        raise ContractError("batch rows must be a list")
    validate_rows(rows)
    for row in rows:
        if (
            row["env_class"] != env["env_class"]
            or row["env_sub"] != env["env_sub"]
        ):
            raise ContractError("row env must agree with envelope env")
    if content_sha256(rows) != env["content_sha256"]:
        raise ContractError("content_sha256 does not match batch rows")
    return batch


def build_batch(
    rows,
    *,
    env_class,
    env_sub,
    env_source,
    market,
    account,
    source_system,
    source_host,
    source_batch_id,
    trade_date,
    captured_at_utc,
    data_as_of,
    strategy_id=None,
    data_status=None,
    schema_version=None,
):
    _validate_env_pair(env_class, env_sub)
    _require_non_empty_str(env_source, "env_source")
    _require_non_empty_str(market, "market")
    _require_non_empty_str(account, "account")
    _require_non_empty_str(source_system, "source_system")
    _require_non_empty_str(source_host, "source_host")
    _require_non_empty_str(source_batch_id, "source_batch_id")
    _validate_date_str(trade_date, "trade_date")
    _validate_timestamp_str(captured_at_utc, "captured_at_utc")
    _validate_timestamp_str(data_as_of, "data_as_of")
    if not isinstance(rows, (list, tuple)):
        raise ContractError("rows must be a list")
    rows = list(rows)

    if schema_version is None:
        schema_version = SCHEMA_VERSION
    if data_status is None:
        data_status = "missing" if not rows else "complete"

    envelope = {
        "schema_version": schema_version,
        "env_class": env_class,
        "env_sub": env_sub,
        "env_source": env_source,
        "market": market,
        "account_ref": account_ref(source_system, market, account),
        "source_system": source_system,
        "source_host": source_host,
        "source_batch_id": source_batch_id,
        "trade_date": trade_date,
        "captured_at_utc": captured_at_utc,
        "data_as_of": data_as_of,
        "content_sha256": content_sha256(rows),
        "data_status": data_status,
    }
    if strategy_id is not None:
        envelope["strategy_id"] = strategy_id

    # Validate the pieces independently: build_batch derives the envelope from
    # the caller-supplied rows without re-checking row/envelope env agreement
    # (validate_batch is the strict gate for consuming a finished batch).
    validate_rows(rows)
    validate_envelope(envelope)
    return {"envelope": envelope, "rows": rows}


def batch_key(batch):
    env = batch["envelope"]
    return (
        env["env_class"],
        env["env_sub"],
        env["market"],
        env["account_ref"],
        env["trade_date"],
        env["source_system"],
        env["source_batch_id"],
    )


def cache_key(batch):
    env = batch["envelope"]
    return ":".join(
        [
            str(env["env_class"]),
            str(env["env_sub"]),
            str(env["market"]),
            str(env["account_ref"]),
            str(env["source_system"]),
            str(env["source_batch_id"]),
            str(env["content_sha256"]),
        ]
    )


# ---------------------------------------------------------------------------
# In-memory upsert model / env views
# ---------------------------------------------------------------------------


def apply_upsert(store, rows):
    """Validate then upsert rows into ``store`` keyed by the 5-tuple PK.

    Only the row with the exact same (trade_date, market, account, env_class,
    env_sub) key is replaced; same account in another env is a separate row.
    Returns the number of rows applied.
    """
    if not isinstance(store, dict):
        raise ContractError("store must be a dict")
    if not isinstance(rows, (list, tuple)):
        raise ContractError("rows must be a list")
    # Validate everything first so a rejected batch leaves the store untouched.
    validate_rows(rows)
    applied = 0
    for row in rows:
        store[_row_pk(row)] = dict(row)
        applied += 1
    return applied


def env_rows(rows, *, env_class, env_sub):
    _validate_env_pair(env_class, env_sub)
    return [
        row
        for row in rows
        if not is_legacy_unknown(row)
        and row.get("env_class") == env_class
        and row.get("env_sub") == env_sub
    ]


def legacy_rows(rows):
    return [row for row in rows if is_legacy_unknown(row)]


# ---------------------------------------------------------------------------
# Coverage / data_status
# ---------------------------------------------------------------------------


def compute_coverage(
    rows,
    *,
    trading_dates,
    expected_accounts,
    env_class,
    env_sub,
    conflict=False,
):
    _validate_env_pair(env_class, env_sub)
    view = env_rows(rows, env_class=env_class, env_sub=env_sub)

    by_date = {}
    for row in view:
        by_date.setdefault(row["trade_date"], set()).add(row["account"])

    expected_count = len(set(expected_accounts))
    missing_dates = []
    partial_dates = []
    dates = sorted(by_date)
    for d in sorted(set(trading_dates)):
        accounts = by_date.get(d, set())
        count = len(accounts)
        if count == 0:
            missing_dates.append(d)
        elif count < expected_count:
            partial_dates.append(d)

    min_date = dates[0] if dates else None
    max_date = dates[-1] if dates else None

    if conflict:
        data_status = "conflict"
    elif not view:
        data_status = "missing"
    elif missing_dates or partial_dates:
        data_status = "partial"
    else:
        data_status = "complete"

    return {
        "min_date": min_date,
        "max_date": max_date,
        "missing_dates": missing_dates,
        "partial_dates": partial_dates,
        "data_status": data_status,
    }


# ---------------------------------------------------------------------------
# EnvRegistry
# ---------------------------------------------------------------------------


def _has_evidence(entry):
    evidence_batches = entry.get("evidence_batches")
    if isinstance(evidence_batches, list) and evidence_batches:
        for item in evidence_batches:
            if not isinstance(item, dict) or not item.get("evidence_ref"):
                return False
        return True
    return bool(entry.get("evidence_ref"))


def _date_prefix(value):
    if not isinstance(value, str) or len(value) < 10:
        return None
    prefix = value[:10]
    if not _DATE_RE.match(prefix):
        return None
    try:
        date.fromisoformat(prefix)
    except ValueError:
        return None
    return prefix


def load_env_registry(path=None):
    target = Path(path) if path is not None else DEFAULT_REGISTRY_PATH
    try:
        text = target.read_text(encoding="utf-8")
        data = json.loads(text)
    except (OSError, ValueError) as exc:
        raise ContractError(f"cannot load env registry {target}: {exc}") from exc

    if not isinstance(data, dict):
        raise ContractError("env registry must be a JSON object")
    if data.get("schema_version") != 1:
        raise ContractError("env registry schema_version must be 1")
    entries = data.get("entries")
    conflicts = data.get("conflicts")
    if not isinstance(entries, list):
        raise ContractError("env registry entries must be a list")
    if not isinstance(conflicts, list):
        raise ContractError("env registry conflicts must be a list")

    for entry in entries:
        if not isinstance(entry, dict):
            raise ContractError("env registry entry must be an object")
        _require_non_empty_str(
            entry.get("source_system"), "entry.source_system"
        )
        _require_non_empty_str(entry.get("market"), "entry.market")
        ref = entry.get("account_ref")
        if not isinstance(ref, str) or not _ACCOUNT_REF_RE.match(ref):
            raise ContractError(
                f"entry.account_ref must be 12 lowercase hex: {ref!r}"
            )
        if entry.get("status") not in {"active", "deprecated", "conflict"}:
            raise ContractError(
                f"entry.status invalid: {entry.get('status')!r}"
            )
        if "effective_from" not in entry or "effective_to" not in entry:
            raise ContractError(
                "entry must declare effective_from and effective_to"
            )
        if entry.get("status") == "active":
            if entry.get("env_class") not in ENV_CLASSES:
                raise ContractError(
                    f"active entry env_class invalid: {entry.get('env_class')!r}"
                )
            _require_non_empty_str(entry.get("env_sub"), "entry.env_sub")
    return data


def resolve_env(
    registry, *, source_system, market, account, trade_date
):
    if not isinstance(registry, dict):
        raise ContractError("registry must be a dict")
    _validate_date_str(trade_date, "trade_date")
    ref = account_ref(source_system, market, account)

    entries = registry.get("entries") or []
    conflicts = list(registry.get("conflicts") or [])
    conflicts.extend(
        entry for entry in entries if entry.get("status") == "conflict"
    )
    for entry in conflicts:
        if (
            entry.get("source_system") == source_system
            and entry.get("market") == market
            and entry.get("account_ref") == ref
        ):
            return {"ok": False, "reason": "env_conflict"}

    active = [
        entry
        for entry in entries
        if entry.get("source_system") == source_system
        and entry.get("market") == market
        and entry.get("account_ref") == ref
        and entry.get("status") == "active"
    ]
    if not active:
        return {"ok": False, "reason": "unregistered"}

    candidates = []
    for entry in active:
        if not _has_evidence(entry):
            continue
        effective_from = entry.get("effective_from")
        if effective_from is None or effective_from == "":
            continue
        eff_from = _date_prefix(effective_from)
        if eff_from is None:
            continue
        effective_to = entry.get("effective_to")
        if effective_to is None or effective_to == "":
            eff_to = None
        else:
            eff_to = _date_prefix(effective_to)
            if eff_to is None:
                continue
        if trade_date < eff_from:
            continue
        if eff_to is not None and trade_date > eff_to:
            continue
        candidates.append(entry)

    if not candidates:
        return {"ok": False, "reason": "env_missing"}
    if len(candidates) > 1:
        return {"ok": False, "reason": "env_conflict"}

    entry = candidates[0]
    env_source = entry.get("env_source") or "registry"
    return {
        "ok": True,
        "env_class": entry["env_class"],
        "env_sub": entry["env_sub"],
        "env_source": env_source,
        "matched_by": "registry",
        "account_ref": ref,
    }


# ---------------------------------------------------------------------------
# Quarantine / redaction
# ---------------------------------------------------------------------------


def make_quarantine_entry(row, *, reason, detected_at, source_system):
    if reason not in QUARANTINE_REASONS:
        raise ContractError(f"invalid quarantine reason: {reason!r}")
    if not isinstance(row, dict):
        raise ContractError("row must be a dict")
    _require_non_empty_str(source_system, "source_system")
    _validate_timestamp_str(detected_at, "detected_at")
    trade_date = row.get("trade_date")
    _validate_date_str(trade_date, "trade_date")
    market = _require_non_empty_str(row.get("market"), "market")
    account = _require_non_empty_str(row.get("account"), "account")
    return {
        "reason": reason,
        "source_system": source_system,
        "source": row.get("source"),
        "detected_at": detected_at,
        "trade_date": trade_date,
        "market": market,
        "account_ref": account_ref(source_system, market, account),
        "env_class": row.get("env_class"),
        "env_sub": row.get("env_sub"),
    }


def redact_for_sample(row, *, source_system):
    if not isinstance(row, dict):
        raise ContractError("row must be a dict")
    _require_non_empty_str(source_system, "source_system")
    trade_date = row.get("trade_date")
    _validate_date_str(trade_date, "trade_date")
    market = _require_non_empty_str(row.get("market"), "market")
    account = _require_non_empty_str(row.get("account"), "account")
    safe = {
        "trade_date": trade_date,
        "market": market,
        "account_ref": account_ref(source_system, market, account),
        "currency": row.get("currency"),
        "source": row.get("source"),
        "written_at": row.get("written_at"),
        "market_value_status": row.get("market_value_status"),
        "env_class": row.get("env_class"),
        "env_sub": row.get("env_sub"),
    }
    return {k: safe[k] for k in _SAFE_SAMPLE_FIELDS if k in safe}


def classify_row(row, registry, *, source_system, detected_at):
    if not isinstance(row, dict):
        raise ContractError("row must be a dict")
    if is_legacy_unknown(row):
        return {
            "status": "quarantine",
            "reason": "legacy_unknown",
            "entry": make_quarantine_entry(
                row,
                reason="legacy_unknown",
                detected_at=detected_at,
                source_system=source_system,
            ),
        }

    validate_row(row)
    resolution = resolve_env(
        registry,
        source_system=source_system,
        market=row["market"],
        account=row["account"],
        trade_date=row["trade_date"],
    )
    if not resolution["ok"]:
        reason = resolution["reason"]
        return {
            "status": "quarantine",
            "reason": reason,
            "entry": make_quarantine_entry(
                row,
                reason=reason,
                detected_at=detected_at,
                source_system=source_system,
            ),
        }
    if (
        row["env_class"] != resolution["env_class"]
        or row["env_sub"] != resolution["env_sub"]
    ):
        return {
            "status": "quarantine",
            "reason": "env_conflict",
            "entry": make_quarantine_entry(
                row,
                reason="env_conflict",
                detected_at=detected_at,
                source_system=source_system,
            ),
        }
    return {
        "status": "accepted",
        "reason": None,
        "account_ref": resolution.get("account_ref"),
        "env_class": resolution["env_class"],
        "env_sub": resolution["env_sub"],
    }


# ---------------------------------------------------------------------------
# Snapshot manifest / _SUCCESS
# ---------------------------------------------------------------------------


def _validate_manifest_env(env):
    if not isinstance(env, dict):
        raise ContractError("manifest env must be a dict")
    _validate_env_pair(env.get("env_class"), env.get("env_sub"))
    return env


def manifest_from_rows(
    rows,
    *,
    captured_at,
    source_host,
    source_system,
    source_batch_id,
    env,
    schema_version=None,
):
    if not isinstance(rows, (list, tuple)):
        raise ContractError("rows must be a list")
    _validate_timestamp_str(captured_at, "captured_at")
    _require_non_empty_str(source_host, "source_host")
    _require_non_empty_str(source_system, "source_system")
    _require_non_empty_str(source_batch_id, "source_batch_id")
    _validate_manifest_env(env)
    if schema_version is None:
        schema_version = SCHEMA_VERSION
    manifest = {
        "rows": len(rows),
        "sha256": content_sha256(rows),
        "schema_version": schema_version,
        "captured_at": captured_at,
        "source_host": source_host,
        "source_system": source_system,
        "source_batch_id": source_batch_id,
        "env": env,
    }
    validate_manifest(manifest, rows=rows)
    return manifest


def validate_manifest(manifest, rows=None):
    if not isinstance(manifest, dict):
        raise ContractError("manifest must be a dict")
    missing = [field for field in MANIFEST_FIELDS if field not in manifest]
    if missing:
        raise ContractError(f"manifest missing required fields: {missing}")

    row_count = manifest["rows"]
    if isinstance(row_count, bool) or not isinstance(row_count, int) or row_count < 0:
        raise ContractError(f"manifest rows must be a non-negative int: {row_count!r}")
    sha = manifest["sha256"]
    if not isinstance(sha, str) or not _SHA256_RE.match(sha):
        raise ContractError(f"manifest sha256 must be sha256 hex: {sha!r}")
    schema_version = manifest["schema_version"]
    if isinstance(schema_version, bool) or schema_version != SCHEMA_VERSION:
        raise ContractError(
            f"manifest schema_version must be {SCHEMA_VERSION}: {schema_version!r}"
        )
    _validate_timestamp_str(manifest["captured_at"], "captured_at")
    _require_non_empty_str(manifest["source_host"], "source_host")
    _require_non_empty_str(manifest["source_system"], "source_system")
    _require_non_empty_str(manifest["source_batch_id"], "source_batch_id")
    _validate_manifest_env(manifest["env"])

    if rows is not None:
        if not isinstance(rows, (list, tuple)):
            raise ContractError("rows must be a list")
        if len(rows) != row_count:
            raise ContractError(
                f"manifest rows={row_count} does not match len(rows)={len(rows)}"
            )
        if content_sha256(rows) != sha:
            raise ContractError("manifest sha256 does not match rows")
    return manifest


def success_marker(manifest):
    validate_manifest(manifest)
    return {field: manifest[field] for field in MANIFEST_FIELDS}


# ---------------------------------------------------------------------------
# Batch filter / replay
# ---------------------------------------------------------------------------


def filter_batches(
    batches,
    *,
    env_class,
    env_sub,
    market=None,
    account_ref=None,
    trade_date_from=None,
    trade_date_to=None,
):
    _validate_env_pair(env_class, env_sub)
    if market is not None:
        _require_non_empty_str(market, "market")
    if account_ref is not None:
        if not isinstance(account_ref, str) or not _ACCOUNT_REF_RE.match(
            account_ref
        ):
            raise ContractError(
                f"account_ref must be 12 lowercase hex: {account_ref!r}"
            )
    if trade_date_from is not None:
        _validate_date_str(trade_date_from, "trade_date_from")
    if trade_date_to is not None:
        _validate_date_str(trade_date_to, "trade_date_to")
    if (
        trade_date_from is not None
        and trade_date_to is not None
        and trade_date_from > trade_date_to
    ):
        raise ContractError("trade_date_from must be <= trade_date_to")

    selected = []
    for batch in batches:
        if not isinstance(batch, dict) or not isinstance(
            batch.get("envelope"), dict
        ):
            raise ContractError("batch must be a dict with an envelope")
        env = validate_envelope(batch["envelope"])
        if env["env_class"] != env_class or env["env_sub"] != env_sub:
            continue
        if market is not None and env["market"] != market:
            continue
        if account_ref is not None and env["account_ref"] != account_ref:
            continue
        if trade_date_from is not None and env["trade_date"] < trade_date_from:
            continue
        if trade_date_to is not None and env["trade_date"] > trade_date_to:
            continue
        selected.append(batch)

    selected.sort(
        key=lambda b: (
            b["envelope"]["trade_date"],
            b["envelope"]["market"],
            b["envelope"]["account_ref"],
            b["envelope"]["source_batch_id"],
        )
    )
    return selected
