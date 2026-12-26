"""Primitif koersi & validasi nilai (fungsi murni) yang dipakai lintas paket katalis.

Semua fungsi di sini tidak punya efek samping. Pesan error dibuat dalam Bahasa
Indonesia dan konsisten memakai exception `NumberParseError` untuk kegagalan
parsing angka, agar normalizer dapat mengumpulkan error per baris.
"""

from __future__ import annotations

import math
import re
from datetime import datetime, timedelta, timezone
from typing import Any, Dict, Optional

# Regex mata uang asing — validator hanya menerima IDR / Rp.
FOREIGN_CURRENCY_RE = re.compile(
    r"(?:\$|USD|MYR|\bRM\b|SGD|EUR|€|£|GBP|¥|JPY|CNY|฿|THB|PHP|VND)",
    flags=re.IGNORECASE,
)

# Pengali satuan angka ringkas Indonesia ("1,2jt" → 1.200.000).
COMPACT_UNIT_MULTIPLIERS: Dict[str, float] = {
    "k": 1_000.0,
    "rb": 1_000.0,
    "ribu": 1_000.0,
    "m": 1_000_000.0,
    "jt": 1_000_000.0,
    "juta": 1_000_000.0,
    "b": 1_000_000_000.0,
    "miliar": 1_000_000_000.0,
    "milyar": 1_000_000_000.0,
}

_COMPACT_NUMBER_RE = re.compile(
    r"([+-]?\d+(?:[.,]\d+)?)\s*(jt|juta|m|rb|ribu|k|b|miliar|milyar)",
    flags=re.IGNORECASE,
)


def now_date() -> str:
    """Tanggal kalender WIB (UTC+7) kini dalam format YYYY-MM-DD.

    Paritas dengan wibIsoDate() di TS dan wib_now_date() di Rust: antara
    pukul 00:00-06:59 WIB, UTC masih hari sebelumnya sehingga data baru
    jangan diberi tanggal kemarin.
    """
    return datetime.now(timezone(timedelta(hours=7))).strftime("%Y-%m-%d")


def now_iso() -> str:
    """Timestamp UTC kini dalam format ISO-8601."""
    return datetime.now(timezone.utc).isoformat()


def to_str(val: Any, default: str = "") -> str:
    """Konversi aman ke string ter-trim; None/kosong mengembalikan `default`."""
    if val is None:
        return default
    return str(val).strip()


def pick(item: Dict[str, Any], *keys: str, default: Any = None) -> Any:
    """Ambil nilai ter-isi pertama dari `keys` pada dict; nilai kosong/None dilewati."""
    for key in keys:
        if key in item and item[key] is not None and item[key] != "":
            return item[key]
    return default


class NumberParseError(ValueError):
    """Kegagalan parsing/validasi angka dengan pesan berbahasa Indonesia."""


def parse_number_strict(
    val: Any,
    *,
    allow_negative: bool = False,
    field_label: str = "nilai",
) -> Optional[float]:
    """Parse angka secara ketat: terima int/float/teks "Rp", satuan ringkas, dan pemisah ribuan.

    Mengembalikan None untuk nilai kosong/sentinel ("-","n/a",dsb.), dan melempar
    `NumberParseError` untuk boolean, NaN/inf, mata uang asing, nilai negatif
    (bila tidak diizinkan), atau format yang tidak dikenali.
    """
    if val is None or val == "":
        return None
    if isinstance(val, bool):
        raise NumberParseError(f"{field_label}: nilai boolean bukan angka valid.")
    if isinstance(val, (int, float)):
        if math.isnan(val) or math.isinf(val):
            raise NumberParseError(f"{field_label}: angka tidak valid.")
        if not allow_negative and val < 0:
            raise NumberParseError(f"{field_label}: nilai tidak boleh negatif ({val}).")
        return float(val)

    s = str(val).strip()
    if not s or s.lower() in ("-", "—", "n/a", "na", "null", "none"):
        return None

    if FOREIGN_CURRENCY_RE.search(s):
        raise NumberParseError(
            f'{field_label}: mata uang asing tidak didukung ("{s}"); gunakan IDR / Rp.'
        )

    cleaned = re.sub(r"^Rp\.?\s*", "", s, flags=re.IGNORECASE)
    cleaned = re.sub(r"\s*IDR$", "", cleaned, flags=re.IGNORECASE).strip()
    if cleaned.endswith("%"):
        cleaned = cleaned[:-1].strip()

    compact_match = _COMPACT_NUMBER_RE.fullmatch(cleaned)
    if compact_match:
        # "1.500 jt" berarti 1.500 juta: kelompok titik 3 digit = pemisah
        # ribuan, bukan desimal (paritas dengan TS/Rust).
        compact_base = compact_match.group(1)
        if re.fullmatch(r"[+-]?\d{1,3}(\.\d{3})+", compact_base):
            compact_base = compact_base.replace(".", "")
        base_num = float(compact_base.replace(",", "."))
        mult = COMPACT_UNIT_MULTIPLIERS[compact_match.group(2).lower()]
        out_val = base_num * mult
        if not allow_negative and out_val < 0:
            raise NumberParseError(f'{field_label}: nilai tidak boleh negatif ("{s}").')
        return out_val

    num_str = re.sub(r"\s+", "", cleaned)
    if re.fullmatch(r"[+-]?\d{1,3}(\.\d{3})+(,\d+)?", num_str):
        num_str = num_str.replace(".", "").replace(",", ".")
    elif re.fullmatch(r"[+-]?\d{1,3}(,\d{3})+(\.\d+)?", num_str):
        num_str = num_str.replace(",", "")
    elif re.fullmatch(r"[+-]?\d+,\d+", num_str):
        num_str = num_str.replace(",", ".")
    elif re.fullmatch(r"[+-]?\d{1,3}(\.\d{3})+", num_str):
        num_str = num_str.replace(".", "")

    if not re.fullmatch(r"[+-]?\d+(?:\.\d+)?", num_str):
        raise NumberParseError(f'{field_label}: format angka tidak valid ("{s}").')

    parsed = float(num_str)
    if math.isnan(parsed) or math.isinf(parsed):
        raise NumberParseError(f'{field_label}: angka tidak valid ("{s}").')
    if not allow_negative and parsed < 0:
        raise NumberParseError(f'{field_label}: nilai tidak boleh negatif ("{s}").')
    return parsed


def to_number(val: Any, default: Optional[float] = 0.0) -> Optional[float]:
    """Parse angka toleran; kegagalan parsing mengembalikan `default` alih-alih melempar."""
    try:
        parsed = parse_number_strict(val, allow_negative=True)
        return default if parsed is None else parsed
    except NumberParseError:
        return default


def to_int(val: Any, default: Optional[int] = 0) -> Optional[int]:
    """Parse angka lalu dibulatkan ke int; kegagalan parsing mengembalikan `default`."""
    try:
        parsed = parse_number_strict(val, allow_negative=True)
        if parsed is None:
            return default
        return int(round(parsed))
    except NumberParseError:
        return default


def parse_duration_seconds(duration_str: str, fallback: int = 30) -> int:
    """Parse durasi "mm:ss" menjadi detik (minimal 1); format lain memakai `fallback`."""
    m = re.fullmatch(r"(\d{1,2}):(\d{2})", duration_str.strip())
    if m:
        return max(1, int(m.group(1)) * 60 + int(m.group(2)))
    return fallback


def format_duration(seconds: int) -> str:
    """Format detik menjadi "mm:ss" (minimal 1 detik)."""
    sec = max(1, int(seconds))
    mins = sec // 60
    rem = sec % 60
    return f"{mins:02d}:{rem:02d}"


def extract_product_id(raw: Any) -> str:
    """Ekstrak product_id numerik (8-24 digit) dari teks/URL/path TikTok Shop atau Tokopedia."""
    s = to_str(raw)
    if not s:
        return ""
    if re.fullmatch(r"\d{8,24}", s):
        return s
    m = re.search(
        r"(?:product_id|item_id|pdp_id)=([0-9]{8,24})|/(?:pdp|view)/product/([0-9]{8,24})|/pdp/([0-9]{8,24})",
        s,
        flags=re.IGNORECASE,
    )
    if m:
        return m.group(1) or m.group(2) or m.group(3) or ""
    fallback = re.search(r"\b(\d{12,24})\b", s)
    return fallback.group(1) if fallback else ""


def extract_tiktok_video_id(raw: Any) -> str:
    """Ekstrak video_id TikTok (8-24 digit) dari URL /video/|/photo/, query item_id, atau angka bulat."""
    s = to_str(raw)
    if not s:
        return ""
    m = re.search(r"/(?:video|photo)/(\d{8,24})", s, flags=re.IGNORECASE)
    if m:
        return m.group(1)
    m_q = re.search(r"(?:item_id|video_id|aweme_id)=(\d{8,24})", s, flags=re.IGNORECASE)
    if m_q:
        return m_q.group(1)
    if re.fullmatch(r"\d{15,24}", s):
        return s
    return ""


def slug_id(prefix: str, index: int, seed: str = "") -> str:
    """Buat ID sintetis deterministik dari seed (fallback `item_<n>`) untuk baris tanpa ID unik."""
    clean = re.sub(r"[^a-zA-Z0-9]+", "_", seed).strip("_").lower()[:24]
    suffix = clean if clean else f"item_{index + 1}"
    return f"{prefix}_{suffix}_{index + 1}"
