#!/usr/bin/env python3
"""Shim kompatibilitas CLI validator katalog Katalis.

Kontrak CLI lama TIDAK berubah sedikit pun (dipakai lib/python-sync.ts dan
server Rust): `python3 scripts/sync_validator.py <section> [--enrich]
[--category X] [--subcategory Y]`, payload di stdin, hasil JSON di stdout.

Implementasi asli ada di paket `python/katalis/`; file ini hanya bootstrap
sys.path ke folder `python/` lalu meneruskan ke katalis.cli dan mengekspos
ulang API publik agar import lama (`import sync_validator`) tetap bekerja.
"""

from __future__ import annotations

import sys
from pathlib import Path

_PY_ROOT = str(Path(__file__).resolve().parent.parent / "python")
if _PY_ROOT not in sys.path:
    sys.path.insert(0, _PY_ROOT)

from katalis.cli import main  # noqa: E402
from katalis.enrich import (  # noqa: E402,F401
    ALL_ALLOWED_HOSTS,
    ALLOWED_SHOP_HOSTS,
    ALLOWED_TIKTOK_HOSTS,
    fetch_live_shop_product,
    fetch_live_tiktok_video,
    is_safe_external_url,
)
from katalis.sync import (  # noqa: E402,F401
    MAX_ROWS,
    extract_items_with_schema,
    parse_text_rows,
    split_quick_fields,
    validate_section,
)
from katalis.validator import (  # noqa: E402,F401
    compute_content_anomalies,
    normalize_content_items,
    normalize_keyword_items,
    normalize_product_items,
    normalize_product_view_items,
)
from katalis.categories import auto_categorize_v2  # noqa: E402,F401
from katalis.values import parse_number_strict  # noqa: E402,F401

if __name__ == "__main__":
    raise SystemExit(main())
