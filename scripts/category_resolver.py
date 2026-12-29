#!/usr/bin/env python3
"""Shim kompatibilitas resolver kategori Katalis.

Implementasi asli (taksonomi + alias + fuzzy matching + auto-kategori) ada di
`python/katalis/categories.py`. File ini hanya bootstrap sys.path ke folder
`python/` dan mengekspos ulang API publik agar import lama
(`import category_resolver`) tetap bekerja. Tidak ada logika di sini.
"""

from __future__ import annotations

import sys
from pathlib import Path

_PY_ROOT = str(Path(__file__).resolve().parent.parent / "python")
if _PY_ROOT not in sys.path:
    sys.path.insert(0, _PY_ROOT)

from katalis.categories import (  # noqa: E402,F401
    AUTO_CATEGORY_RULES,
    LEGACY_CATEGORY_MAP,
    LEGACY_SUBCATEGORY_MAP,
    MAX_CATEGORY_NAME_LENGTH,
    REVIEW_CATEGORY_LABEL,
    TAXONOMY,
    TIKTOK_SHOP_ID_SEED_TREE,
    auto_categorize_v2,
    build_category_tree,
    damerau_levenshtein,
    map_legacy_category,
    resolve_category_in_tree,
    sanitize_category_label,
    slugify_category,
)
