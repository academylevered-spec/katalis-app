#!/usr/bin/env python3
"""Shim kompatibilitas schema inference Katalis.

Implementasi asli (parsing JSON/NDJSON lossless, perataan payload tergrup,
tabel Markdown/CSV/TSV, dan pemetaan kolom fleksibel) ada di
`python/katalis/schema_infer.py`. File ini hanya bootstrap sys.path ke folder
`python/` dan mengekspos ulang API publik agar import lama
(`import schema_infer`) tetap bekerja. Tidak ada logika di sini.
"""

from __future__ import annotations

import sys
from pathlib import Path

_PY_ROOT = str(Path(__file__).resolve().parent.parent / "python")
if _PY_ROOT not in sys.path:
    sys.path.insert(0, _PY_ROOT)

from katalis.schema_infer import (  # noqa: E402,F401
    CANONICAL_TARGETS,
    HEADER_ALIASES,
    PARENT_INHERIT_SKIP,
    PRODUCT_VIEW_INDICATORS,
    WRAPPER_KEYS,
    detect_section,
    infer_and_flatten,
    map_and_infer_rows,
    normalize_header_key,
    parse_json_lossless,
)
