"""Engine sinkron katalog Katalis: parsing input → normalisasi → hasil JSON.

Tanggung jawab modul ini:
- `parse_text_rows`: parser teks quick-paste (URL TikTok, pipe/CSV, baris k:v) untuk
  format non-JSON yang tidak dikenali schema_infer.
- `extract_items_with_schema`: gabungan ekstraksi JSON/NDJSON/tabel via
  `katalis.schema_infer` dengan fallback parser teks.
- `validate_section`: orkestrasi validasi satu section — batas baris, deteksi
  section (untuk section "auto"), dispatch ke normalizer, dan penyusunan hasil
  berbentuk dict siap-JSON dengan field `engine: "python"`.
"""

from __future__ import annotations

import re
from typing import Any, Callable, Dict, List, Optional, Tuple

from katalis import schema_infer, validator
from katalis.values import extract_product_id

MAX_ROWS = 1000


def split_quick_fields(line: str) -> List[str]:
    """Pecah satu baris quick-paste menjadi kolom (prioritas: | → tab → koma)."""
    if "|" in line:
        return [part.strip() for part in line.split("|")]
    if "\t" in line:
        return [part.strip() for part in line.split("\t")]
    if "," in line and not line.strip().startswith("{"):
        return [part.strip() for part in line.split(",")]
    return [line.strip()]


def parse_text_rows(section: str, raw_text: str) -> List[Dict[str, Any]]:
    """Parse teks baris-per-item (bukan JSON/tabel) menjadi baris mentah per section.

    Mendukung daftar URL TikTok, pasangan k:v ("sales: 850"), teks produk/harga
    ringkas, dan daftar keyword dipisah koma pada satu baris.
    """
    lines = [ln.strip() for ln in raw_text.splitlines() if ln.strip() and not ln.strip().startswith("#")]
    if not lines:
        return []

    # Daftar keyword dipisah koma pada satu baris
    if section == "keywords" and len(lines) == 1 and "," in lines[0] and "|" not in lines[0]:
        tokens = [t.strip() for t in lines[0].split(",") if t.strip()]
        return [{"keyword": tok} for tok in tokens]

    items: List[Dict[str, Any]] = []
    for line in lines:
        parts = split_quick_fields(line)
        if section == "content":
            row: Dict[str, Any] = {}
            for p in parts:
                kv = re.match(r"^([a-zA-Z_]+)\s*[:=]\s*(.+)$", p)
                if kv and not p.startswith("http"):
                    k, v = kv.group(1).lower(), kv.group(2).strip()
                    if k in ("sales", "terjual", "sold"):
                        row["sales"] = v
                    elif k in ("views", "tayangan"):
                        row["views"] = v
                    elif k in ("likes", "suka"):
                        row["likes"] = v
                    elif k in ("comments", "komentar", "komen"):
                        row["comments"] = v
                    elif k in ("shares", "bagikan"):
                        row["shares"] = v
                    elif k in ("gmv", "omzet", "omset"):
                        row["estimatedGmv"] = v
                    elif k in ("product", "product_id", "productid", "pid"):
                        row["productId"] = extract_product_id(v) or v
                    elif k in ("caption", "title", "judul"):
                        row["caption"] = v
                    elif k in ("creator", "handle", "kreator"):
                        row["creatorHandle"] = v
                    elif k in ("category", "kategori"):
                        row["category"] = v
                    elif k in ("url", "tiktok_url", "link"):
                        row["tiktokUrl"] = v
                elif "tiktok.com" in p.lower():
                    row["tiktokUrl"] = p
                elif "tokopedia.com" in p.lower() or "shop" in p.lower() or re.fullmatch(r"\d{12,24}", p):
                    pid = extract_product_id(p)
                    if pid and "productId" not in row:
                        row["productId"] = pid
                    elif not row.get("tiktokUrl") and re.fullmatch(r"\d{15,24}", p):
                        row["tiktokUrl"] = f"https://www.tiktok.com/@creator/video/{p}"
                elif p.startswith("@"):
                    row["creatorHandle"] = p
                elif "caption" not in row and not re.fullmatch(r"[\d.,kmbKMBjtRB]+", p):
                    row["caption"] = p
                elif "sales" not in row and re.fullmatch(r"[\d.,kmbKMBjtRB]+", p):
                    row["sales"] = p
            if row:
                items.append(row)

        elif section == "products":
            row = {}
            for p in parts:
                kv = re.match(r"^([a-zA-Z_]+)\s*[:=]\s*(.+)$", p)
                if kv and not p.startswith("http"):
                    k, v = kv.group(1).lower(), kv.group(2).strip()
                    if k in ("id", "product_id", "productid"):
                        row["id"] = extract_product_id(v) or v
                    elif k in ("name", "nama", "title"):
                        row["name"] = v
                    elif k in ("price", "harga"):
                        row["price"] = v
                    elif k in ("commission", "komisi"):
                        row["commission"] = v
                    elif k in ("sales", "unitssold", "terjual"):
                        row["unitsSold"] = v
                    elif k in ("shop", "toko", "shopname"):
                        row["shopName"] = v
                    elif k in ("category", "kategori"):
                        row["category"] = v
                elif "tokopedia.com" in p.lower() or "tiktok.com" in p.lower():
                    row["tiktokShopUrl"] = p
                    pid = extract_product_id(p)
                    if pid:
                        row["id"] = pid
                elif re.fullmatch(r"\d{10,24}", p) and "id" not in row:
                    row["id"] = p
                elif "name" not in row and not re.fullmatch(r"[Rp\d.,%+\s]+", p):
                    row["name"] = p
                elif "price" not in row and re.search(r"\d", p):
                    row["price"] = p
                elif "commission" not in row and "%" in p:
                    row["commission"] = p
                elif "unitsSold" not in row and re.search(r"\d", p):
                    row["unitsSold"] = p
            if row:
                items.append(row)

        elif section == "keywords":
            row = {}
            for idx_p, p in enumerate(parts):
                kv = re.match(r"^([a-zA-Z_]+)\s*[:=]\s*(.+)$", p)
                if kv:
                    k, v = kv.group(1).lower(), kv.group(2).strip()
                    if k in ("keyword", "kw", "kata_kunci"):
                        row["keyword"] = v
                    elif k in ("product_id", "productid", "pid"):
                        row["productId"] = v
                    elif k in ("volume", "est_volume", "estimatedvolume"):
                        row["estimatedVolume"] = v
                    elif k in ("growth", "pertumbuhan"):
                        row["growth"] = v
                    elif k in ("competition", "kompetisi"):
                        row["competition"] = v
                elif idx_p == 0:
                    row["keyword"] = p
                elif re.fullmatch(r"\d{10,24}", p):
                    row["productId"] = p
                elif re.search(r"\d", p) and "estimatedVolume" not in row:
                    row["estimatedVolume"] = p
            if row.get("keyword"):
                items.append(row)

        elif section == "product-view":
            pid = extract_product_id(parts[0])
            if pid:
                row = {"product_id": pid}
                if len(parts) > 1:
                    row["harga_idr"] = parts[1]
                if len(parts) > 2:
                    row["komisi_persen"] = parts[2]
                if len(parts) > 3:
                    row["total_sales"] = parts[3]
                items.append(row)

    return items


def _empty_schema_meta() -> Dict[str, Any]:
    """Metadata skema default untuk input yang gagal dikenali."""
    return {
        "columnMappings": [],
        "detectedSection": "REVIEW",
        "inputFormat": "unknown",
    }


def extract_items_with_schema(
    section: str,
    raw_input: str,
) -> Tuple[List[Dict[str, Any]], List[str], Dict[str, Any]]:
    """Ekstrak baris mentah dari input apa pun: JSON/NDJSON/tabel via schema_infer, lalu fallback teks.

    Mengembalikan (rows, parse_errors, schema_meta) — schema_meta berisi
    columnMappings/detectedSection/inputFormat untuk laporan.
    """
    trimmed = raw_input.strip()
    if not trimmed:
        return [], ["Input kosong. Masukkan JSON, daftar URL TikTok, atau teks baris per item."], _empty_schema_meta()

    inferred = schema_infer.infer_and_flatten(trimmed, section=section)
    if inferred.get("ok") and inferred.get("rows"):
        return inferred["rows"], inferred.get("errors", []), {
            "columnMappings": inferred.get("columnMappings", []),
            "detectedSection": inferred.get("detectedSection", "REVIEW"),
            "inputFormat": inferred.get("inputFormat", "unknown"),
        }

    # Fallback daftar keyword / quick-paste teks biasa
    eff_section = section if section != "auto" else "content"
    text_rows = parse_text_rows(eff_section, trimmed)
    if not text_rows and section == "auto":
        text_rows = parse_text_rows("keywords", trimmed)
        if text_rows:
            eff_section = "keywords"
    if text_rows:
        mapped, report = schema_infer.map_and_infer_rows(text_rows)
        detected = schema_infer.detect_section(mapped, report)
        if detected == "REVIEW" and eff_section in ("content", "products", "keywords", "product-view"):
            detected = eff_section
        return mapped, [], {
            "columnMappings": report,
            "detectedSection": detected,
            "inputFormat": "text",
        }

    return [], [
        "Format input tidak dikenali. Gunakan JSON object/array, JSON-Lines, CSV/TSV, tabel Markdown, atau teks terstruktur."
    ], _empty_schema_meta()


def validate_section(
    section: str,
    raw_input: str,
    enrich: bool = False,
    batch_category: Optional[str] = None,
    batch_subcategory: Optional[str] = None,
) -> Dict[str, Any]:
    """Validasi satu section katalog dan kembalikan hasil siap-JSON (kontrak CLI Python).

    Section "auto" memakai hasil deteksi schema_infer. Jumlah baris dibatasi
    `MAX_ROWS`; baris yang gagal validasi dikumpulkan sebagai pesan error tanpa
    menggugurkan baris valid lainnya.
    """
    raw_items, parse_errors, schema_meta = extract_items_with_schema(section, raw_input)

    column_mappings = schema_meta.get("columnMappings", [])
    detected_section_meta = schema_meta.get("detectedSection", "REVIEW")
    input_format = schema_meta.get("inputFormat", "unknown")

    if not raw_items:
        return {
            "ok": False,
            "errors": parse_errors or [f"Data {section} kosong atau tidak dapat diproses."],
            "items": [],
            "columnMappings": column_mappings,
            "detectedSection": detected_section_meta,
            "inputFormat": input_format,
            "warnings": [],
            "engine": "python",
        }

    if len(raw_items) > MAX_ROWS:
        return {
            "ok": False,
            "errors": [f"Jumlah baris ({len(raw_items)}) melebihi batas maksimal {MAX_ROWS} baris per impor."],
            "items": [],
            "columnMappings": column_mappings,
            "detectedSection": detected_section_meta,
            "inputFormat": input_format,
            "warnings": [],
            "engine": "python",
        }

    effective_section = section
    if section == "auto":
        detected = schema_meta.get("detectedSection", "REVIEW")
        effective_section = detected if detected != "REVIEW" else "content"

    handlers: Dict[str, Callable[..., Tuple[List[Dict[str, Any]], List[str], Dict[str, Any]]]] = {
        "content": validator.normalize_content_items,
        "products": validator.normalize_product_items,
        "keywords": validator.normalize_keyword_items,
        "product-view": validator.normalize_product_view_items,
    }
    handler = handlers.get(effective_section)
    if not handler:
        return {
            "ok": False,
            "errors": [f"Section tidak dikenal: {effective_section}"],
            "items": [],
            "columnMappings": column_mappings,
            "detectedSection": detected_section_meta,
            "inputFormat": input_format,
            "warnings": [],
            "engine": "python",
        }

    items, item_errors, stats = handler(
        raw_items,
        enrich=enrich,
        batch_category=batch_category,
        batch_subcategory=batch_subcategory,
    )
    all_errors = parse_errors + item_errors
    warnings = stats.get("warnings", [])
    if all_errors and not items:
        return {
            "ok": False,
            "errors": all_errors,
            "items": [],
            "columnMappings": column_mappings,
            "detectedSection": schema_meta.get("detectedSection", effective_section),
            "inputFormat": input_format,
            "warnings": warnings,
            "engine": "python",
        }
    return {
        "ok": True,
        "errors": all_errors,
        "items": items,
        "stats": stats,
        "columnMappings": column_mappings,
        "detectedSection": schema_meta.get("detectedSection", effective_section),
        "inputFormat": input_format,
        "warnings": warnings,
        "engine": "python",
    }
