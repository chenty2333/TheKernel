"""Read the ordered native Linux x86-64 errno models with the Python stdlib."""

from __future__ import annotations

import re
import tomllib
from pathlib import Path

ERRNO_SPEC = Path(__file__).resolve().with_name("errno.toml")
CONTRACT_ID = re.compile(r"linux-[a-z0-9_]+(?:-[a-z0-9_]+)*")


def load_contracts(path: Path = ERRNO_SPEC) -> list[dict]:
    """Read model records in file order and reject an invalid spec envelope.

    The generator validates the contents of each model, including fixture
    compatibility. This loader never consults a product ledger.
    """
    try:
        with path.open("rb") as stream:
            data = tomllib.load(stream)
    except (OSError, UnicodeError, tomllib.TOMLDecodeError) as error:
        raise ValueError(f"cannot read Linux errno spec {path}: {error}") from error
    contracts = data.get("contract")
    if set(data) != {"contract"} or not isinstance(contracts, list) or not contracts:
        raise ValueError(f"{path}: expected non-empty [[contract]] records only")

    seen: set[str] = set()
    for index, record in enumerate(contracts, 1):
        if (not isinstance(record, dict) or set(record) != {"id", "errno_model"}
                or not isinstance(record["id"], str) or not CONTRACT_ID.fullmatch(record["id"])
                or not isinstance(record["errno_model"], dict)):
            raise ValueError(f"{path}: contract {index} must contain a Linux id and errno_model table only")
        ident = record["id"]
        if ident in seen:
            raise ValueError(f"{path}: duplicate errno model id {ident}")
        seen.add(ident)
    return contracts
