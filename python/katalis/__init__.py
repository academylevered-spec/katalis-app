"""Paket Python Katalis (Catalyst Data Intelligence).

Modul:
- katalis.values       : primitif koersi/validasi nilai murni (angka, ID, durasi).
- katalis.categories   : taksonomi 28 kategori TikTok Shop ID + resolver + auto-kategori.
- katalis.schema_infer : flattener JSON/NDJSON/Markdown/CSV + pemetaan kolom fleksibel.
- katalis.enrich       : helper jaringan live aman SSRF (TikTok oEmbed & Shop Tokopedia).
- katalis.validator    : normalizer/validasi baris per section katalog.
- katalis.sync         : engine sinkron (ekstraksi input → normalisasi → hasil JSON).
- katalis.cli          : entry point CLI (kontrak scripts/sync_validator.py).

Konvensi: fungsi murni terpisah dari data konstanta, type hints lengkap,
docstring Indonesia ringkas, dan blok `__main__` hanya ada di katalis.cli.
"""

from __future__ import annotations

from katalis.values import (
    COMPACT_UNIT_MULTIPLIERS,
    FOREIGN_CURRENCY_RE,
    NumberParseError,
    extract_product_id,
    extract_tiktok_video_id,
    format_duration,
    now_date,
    now_iso,
    parse_duration_seconds,
    parse_number_strict,
    pick,
    slug_id,
    to_int,
    to_number,
    to_str,
)
from katalis.categories import (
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
from katalis.enrich import (
    ALL_ALLOWED_HOSTS,
    ALLOWED_SHOP_HOSTS,
    ALLOWED_TIKTOK_HOSTS,
    fetch_live_shop_product,
    fetch_live_tiktok_video,
    is_safe_external_url,
)
from katalis.schema_infer import (
    HEADER_ALIASES,
    CANONICAL_TARGETS,
    detect_section,
    infer_and_flatten,
    map_and_infer_rows,
    normalize_header_key,
    parse_json_lossless,
)
from katalis.validator import (
    compute_content_anomalies,
    normalize_content_items,
    normalize_keyword_items,
    normalize_product_items,
    normalize_product_view_items,
)
from katalis.sync import (
    MAX_ROWS,
    extract_items_with_schema,
    parse_text_rows,
    split_quick_fields,
    validate_section,
)

__version__ = "1.0.0"

__all__ = [
    "__version__",
    # values
    "COMPACT_UNIT_MULTIPLIERS",
    "FOREIGN_CURRENCY_RE",
    "NumberParseError",
    "extract_product_id",
    "extract_tiktok_video_id",
    "format_duration",
    "now_date",
    "now_iso",
    "parse_duration_seconds",
    "parse_number_strict",
    "pick",
    "slug_id",
    "to_int",
    "to_number",
    "to_str",
    # categories
    "AUTO_CATEGORY_RULES",
    "LEGACY_CATEGORY_MAP",
    "LEGACY_SUBCATEGORY_MAP",
    "MAX_CATEGORY_NAME_LENGTH",
    "REVIEW_CATEGORY_LABEL",
    "TAXONOMY",
    "TIKTOK_SHOP_ID_SEED_TREE",
    "auto_categorize_v2",
    "build_category_tree",
    "damerau_levenshtein",
    "map_legacy_category",
    "resolve_category_in_tree",
    "sanitize_category_label",
    "slugify_category",
    # enrich
    "ALL_ALLOWED_HOSTS",
    "ALLOWED_SHOP_HOSTS",
    "ALLOWED_TIKTOK_HOSTS",
    "fetch_live_shop_product",
    "fetch_live_tiktok_video",
    "is_safe_external_url",
    # schema_infer
    "HEADER_ALIASES",
    "CANONICAL_TARGETS",
    "detect_section",
    "infer_and_flatten",
    "map_and_infer_rows",
    "normalize_header_key",
    "parse_json_lossless",
    # validator
    "compute_content_anomalies",
    "normalize_content_items",
    "normalize_keyword_items",
    "normalize_product_items",
    "normalize_product_view_items",
    # sync
    "MAX_ROWS",
    "extract_items_with_schema",
    "parse_text_rows",
    "split_quick_fields",
    "validate_section",
]
