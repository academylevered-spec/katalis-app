"""Entry point CLI validator katalog Katalis (kontrak lib/python-sync.ts & server Rust).

Kontrak CLI (TIDAK boleh berubah):
    python3 scripts/sync_validator.py <section> [--enrich] [--category X] [--subcategory Y]
    stdin : payload mentah (JSON, NDJSON, tabel, atau teks quick-paste)
    stdout: satu baris JSON {"ok": bool, "items": [...], "errors": [...], ...}
    exit  : 0 normal (termasuk validasi gagal → ok:false), 1 bila argumen section hilang.

Flag --enrich hanya aktif bila env KATALIS_LIVE_ENRICH=true. Modul ini satu-satunya
tempat blok `if __name__ == "__main__"` di paket katalis.
"""

from __future__ import annotations

import json
import os
import sys
from typing import List, Optional

from katalis.sync import validate_section


def cli_flag_value(args: List[str], flag: str) -> Optional[str]:
    """Ambil nilai opsi CLI `--flag nilai` atau `--flag=nilai`; None bila tidak ada."""
    for idx, tok in enumerate(args):
        if tok == flag and idx + 1 < len(args):
            return args[idx + 1]
        if tok.startswith(flag + "="):
            return tok.split("=", 1)[1]
    return None


def main() -> int:
    """Jalankan validator dari argv/stdin dan cetak hasil JSON ke stdout."""
    if len(sys.argv) < 2:
        print(json.dumps({"ok": False, "errors": ["Missing section argument"], "items": []}))
        return 1
    section = sys.argv[1].strip()
    extra_args = sys.argv[2:]
    enrich_requested = "--enrich" in extra_args
    enrich = enrich_requested and os.environ.get("KATALIS_LIVE_ENRICH") == "true"
    batch_cat = cli_flag_value(extra_args, "--category")
    batch_sub = cli_flag_value(extra_args, "--subcategory")
    raw_input = sys.stdin.read()
    result = validate_section(
        section,
        raw_input,
        enrich=enrich,
        batch_category=batch_cat,
        batch_subcategory=batch_sub,
    )
    print(json.dumps(result, ensure_ascii=False))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
