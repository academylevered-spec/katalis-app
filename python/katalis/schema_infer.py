"""Schema-aware input flattener & column mapper untuk Katalis TikTok Affiliate Research.

Tanggung jawab (fungsi murni, tanpa efek samping):
1. Parsing JSON & NDJSON lossless — integer > 15 digit dipertahankan sebagai
   string SEBELUM terjadi kehilangan presisi float.
2. Ekstraksi & perataan bentuk input polimorfik:
   - Array JSON datar
   - Objek pembungkus (items/data/videos/products/keywords/results/rows/records/list)
   - Dict tergrup: {"<product_id atau kategori>": [...]} atau {"<pid>": {"videos": [...]}}
   - Array produk+videos: [{"product_id": ..., "commission_pct": 5, "videos": [...]}]
   - Tabel Markdown (dengan baris pemisah |---|---| dibuang)
   - CSV (koma/titik-koma), TSV, tabel pipe, dan baris quick-paste biasa
3. Pemetaan skema fleksibel + inferensi akhiran & nilai:
   - Menghasilkan laporan `columnMappings` yang rinci
   - Kolom tak terpetakan dipertahankan di `_extra` (tidak pernah dibuang diam-diam)
   - Menginferensi section ('content' | 'products' | 'keywords' | 'product-view' | 'REVIEW')

Paritas perilaku harus sama dengan lib/import-mapping.ts.
"""

from __future__ import annotations

import csv
import io
import json
import re
from typing import Any, Dict, List, Optional, Tuple


WRAPPER_KEYS = (
    "items",
    "data",
    "videos",
    "products",
    "keywords",
    "results",
    "rows",
    "records",
    "list",
)

PARENT_INHERIT_SKIP = {
    "videos",
    "items",
    "data",
    "products",
    "keywords",
    "results",
    "rows",
    "records",
    "list",
    "campaign",
    "gallery",
    "creators",
    "trend",
    "relatedKeywords",
    "related_keywords",
    "suggestedAngles",
    "suggested_angles",
    "historicalData",
    "customProductView",
}

PRODUCT_VIEW_INDICATORS = {
    "harga_idr",
    "komisi_idr",
    "analisis",
    "analysis",
    "tingkat_keyakinan",
    "confidence",
    "relevantContentIds",
    "relevant_content_ids",
    "relevan",
    "campaign",
    "customProductView",
}

# Normalized header key -> canonical field name (matches lib/import-mapping.ts)
HEADER_ALIASES: Dict[str, str] = {
    # ID & URL
    "id": "id",
    "videoid": "id",
    "awemeid": "id",
    "contentid": "id",
    "itemid": "id",
    "tiktokurl": "tiktokUrl",
    "videourl": "tiktokUrl",
    "shareurl": "tiktokUrl",
    "url": "tiktokUrl",
    "link": "tiktokUrl",
    "linkvideo": "tiktokUrl",
    "tiktokshopurl": "tiktokShopUrl",
    "shopurl": "tiktokShopUrl",
    "tokopediaurl": "tiktokShopUrl",
    "producturl": "tiktokShopUrl",
    "linkproduk": "tiktokShopUrl",

    # Captions / titles / names
    "caption": "caption",
    "title": "caption",
    "judul": "caption",
    "desc": "caption",
    "teks": "caption",
    "text": "caption",
    "deskripsivideo": "caption",
    "name": "name",
    "productname": "name",
    "namaproduk": "name",
    "nama": "name",
    "keyword": "keyword",
    "kw": "keyword",
    "katakunci": "keyword",
    "query": "keyword",
    "term": "keyword",

    # Relations
    "productid": "productId",
    "pid": "productId",
    "idproduk": "productId",
    "skuid": "productId",
    "relevantcontentids": "relevantContentIds",
    "relevan": "relevantContentIds",
    "relatedvideos": "relevantContentIds",

    # Creator & Shop
    "creatorhandle": "creatorHandle",
    "creator": "creatorHandle",
    "author": "creatorHandle",
    "username": "creatorHandle",
    "handle": "creatorHandle",
    "kreator": "creatorHandle",
    "nickname": "creatorHandle",
    "shopname": "shopName",
    "toko": "shopName",
    "seller": "shopName",
    "namatoko": "shopName",

    # Categorization
    "category": "category",
    "kategori": "category",
    "cat": "category",
    "subcategory": "subcategory",
    "subkategori": "subcategory",
    "subcat": "subcategory",

    # Engagement & Content meta
    "views": "views",
    "viewcount": "views",
    "playcount": "views",
    "plays": "views",
    "tayangan": "views",
    "impressions": "views",
    "likes": "likes",
    "likecount": "likes",
    "diggcount": "likes",
    "suka": "likes",
    "comments": "comments",
    "commentcount": "comments",
    "komentar": "comments",
    "komen": "comments",
    "shares": "shares",
    "sharecount": "shares",
    "bagikan": "shares",
    "share": "shares",
    "engagementrate": "engagementRate",
    "er": "engagementRate",
    "publishedat": "publishedAt",
    "tanggal": "publishedAt",
    "duration": "duration",
    "durasi": "duration",
    "durationseconds": "durationSeconds",
    "durasidetik": "durationSeconds",
    "type": "type",
    "contenttype": "type",
    "format": "type",
    "label": "label",
    "badge": "badge",
    "promotype": "label",
    "source": "source",
    "sumber": "source",
    "image": "image",
    "thumbnail": "image",
    "thumbnailurl": "image",
    "cover": "image",
    "coverurl": "image",
    "origincover": "image",
    "poster": "image",

    # Sales / GMV / Pricing / Commission
    "sales": "sales",
    "totalsales": "sales",
    "unitssold": "unitsSold",
    "sold": "sales",
    "terjual": "sales",
    "penjualan": "sales",
    "penjualanunit": "sales",
    "orders": "sales",
    "estimatedgmv": "estimatedGmv",
    "gmv": "estimatedGmv",
    "gmvidr": "estimatedGmv",
    "gmvrp": "estimatedGmv",
    "gmvrupiah": "estimatedGmv",
    "totalgmv": "estimatedGmv",
    "revenue": "estimatedGmv",
    "revenueidr": "estimatedGmv",
    "omzet": "estimatedGmv",
    "omzetidr": "estimatedGmv",
    "omset": "estimatedGmv",
    "price": "price",
    "harga": "price",
    "hargaidr": "price",
    "hargarp": "price",
    "realprice": "price",
    "commission": "commission",
    "commissionpct": "commission",
    "commissionpercent": "commission",
    "commissionrate": "commission",
    "komisi": "commission",
    "komisipct": "commission",
    "komisipersen": "commission",
    "komisipersentase": "commission",
    "komisiidr": "komisiIdr",
    "rating": "rating",
    "skor": "rating",
    "salesgrowth": "salesGrowth",
    "pertumbuhan": "salesGrowth",
    "pertumbuhanpersen": "salesGrowth",
    "growth": "growth",
    "conversionrate": "conversionRate",
    "cvr": "conversionRate",
    "affiliatecreators": "affiliateCreators",
    "creatorscount": "affiliateCreators",
    "trendingrank": "trendingRank",
    "rank": "trendingRank",
    "description": "description",
    "deskripsi": "description",
    "descriptiontext": "description",

    # Keyword fields
    "relevance": "relevance",
    "relevansi": "relevance",
    "relevancescore": "relevanceScore",
    "estimatedvolume": "estimatedVolume",
    "volume": "estimatedVolume",
    "pencarian": "estimatedVolume",
    "searchvolume": "estimatedVolume",
    "competition": "competition",
    "kompetisi": "competition",
    "relatedcontentcount": "relatedContentCount",
    "demandindex": "demandIndex",
    "demand": "demandIndex",
    "supplyindex": "supplyIndex",
    "supply": "supplyIndex",
    "keywordgapscore": "keywordGapScore",
    "gap": "keywordGapScore",
    "opportunityscore": "opportunityScore",
    "opportunity": "opportunityScore",
    "isLongTail": "isLongTail",
    "islongtail": "isLongTail",
    "relatedkeywords": "relatedKeywords",
    "suggestedangles": "suggestedAngles",

    # Product-view specific
    "analisis": "analisis",
    "analysis": "analisis",
    "ringkasan": "analisis",
    "tingkatkeyakinan": "tingkat_keyakinan",
    "confidence": "tingkat_keyakinan",
    "tren": "tren",
    "market": "market",
    "pasar": "market",
    "periode": "periode",
    "period": "periode",
    "catatan": "catatan",
    "note": "catatan",
    "visualkey": "visualKey",
}

CANONICAL_TARGETS = set(HEADER_ALIASES.values()) | {
    "id",
    "productId",
    "caption",
    "name",
    "keyword",
    "category",
    "subcategory",
    "sales",
    "unitsSold",
    "estimatedGmv",
    "price",
    "commission",
    "views",
    "likes",
    "comments",
    "shares",
    "engagementRate",
    "creatorHandle",
    "tiktokUrl",
    "tiktokShopUrl",
    "shopName",
    "publishedAt",
    "duration",
    "durationSeconds",
    "label",
    "source",
    "image",
    "rating",
    "salesGrowth",
    "growth",
    "conversionRate",
    "affiliateCreators",
    "trendingRank",
    "description",
    "estimatedVolume",
    "competition",
    "relevance",
    "relevanceScore",
    "demandIndex",
    "supplyIndex",
    "keywordGapScore",
    "opportunityScore",
    "relatedContentCount",
    "relatedKeywords",
    "suggestedAngles",
    "analisis",
    "tingkat_keyakinan",
    "tren",
    "market",
    "periode",
    "catatan",
    "relevantContentIds",
    "komisiIdr",
    "visualKey",
}


def normalize_header_key(header: str) -> str:
    """Normalisasi nama kolom: huruf kecil, buang semua karakter non-alnum."""
    return re.sub(r"[^a-z0-9]", "", header.strip().lower())


def parse_json_lossless(text: str) -> Any:
    """Parse JSON tanpa kehilangan presisi: integer melebihi Number.MAX_SAFE_INTEGER
    (2^53-1) dipertahankan sebagai string — paritas dengan quoteLargeJsonIntegers di TS."""
    max_safe = 2**53 - 1
    return json.loads(
        text,
        parse_int=lambda s: s if abs(int(s)) > max_safe else int(s),
    )


def _is_product_view_object(obj: Dict[str, Any]) -> bool:
    """Deteksi objek product-view berdasarkan kolom penanda khas."""
    return any(k in obj and obj[k] is not None for k in PRODUCT_VIEW_INDICATORS)


def _looks_like_product_id(key: str) -> bool:
    return bool(re.fullmatch(r"\d{8,24}", key.strip()))


def _flatten_json_payload(payload: Any, section: str = "auto", depth: int = 0) -> List[Dict[str, Any]]:
    if depth > 4:
        return []

    if isinstance(payload, list):
        out: List[Dict[str, Any]] = []
        for entry in payload:
            if not isinstance(entry, dict):
                continue
            # Check grouped parent-with-videos: [{"product_id": ..., "commission_pct": 5, "videos": [{...}]}]
            videos_list = entry.get("videos")
            if (
                isinstance(videos_list, list)
                and section != "product-view"
                and not _is_product_view_object(entry)
            ):
                inherited = {
                    k: v
                    for k, v in entry.items()
                    if k not in PARENT_INHERIT_SKIP and not isinstance(v, (dict, list))
                }
                for child in videos_list:
                    if isinstance(child, dict):
                        merged = {**inherited, **child}
                        out.append(merged)
                    elif isinstance(child, (str, int)):
                        out.append({**inherited, "video_id": str(child)})
                continue

            # Check wrapper element inside array
            unwrapped = False
            for wk in WRAPPER_KEYS:
                if wk != "videos" and isinstance(entry.get(wk), list):
                    inherited = {
                        k: v
                        for k, v in entry.items()
                        if k not in PARENT_INHERIT_SKIP and not isinstance(v, (dict, list))
                    }
                    for sub in _flatten_json_payload(entry[wk], section=section, depth=depth + 1):
                        out.append({**inherited, **sub})
                    unwrapped = True
                    break
            if not unwrapped:
                out.append(entry)
        return out

    if isinstance(payload, dict):
        # First check explicit wrapper keys (unless it's a single product-view object with videos)
        if not (section == "product-view" and _is_product_view_object(payload)):
            for wk in WRAPPER_KEYS:
                val = payload.get(wk)
                if isinstance(val, list):
                    if wk == "videos" and _is_product_view_object(payload):
                        return [payload]
                    inherited = {
                        k: v
                        for k, v in payload.items()
                        if k not in PARENT_INHERIT_SKIP and not isinstance(v, (dict, list))
                    }
                    children = _flatten_json_payload(val, section=section, depth=depth + 1)
                    if inherited:
                        return [{**inherited, **c} for c in children]
                    return children

        # Check grouped dictionary:
        # e.g. {"1737796693388133506": [ {...}, {...} ]}
        # or   {"Beauty & Skincare": [ {...} ]}
        # or   {"1737796693388133506": {"commission_pct": 5, "videos": [...]}}
        list_or_nested_entries = [
            (k, v)
            for k, v in payload.items()
            if isinstance(v, (list, dict)) and k not in ("campaign", "customProductView", "historicalData")
        ]
        if list_or_nested_entries and len(list_or_nested_entries) == len(
            [v for v in payload.values() if v is not None]
        ):
            grouped_out: List[Dict[str, Any]] = []
            for group_key, group_val in list_or_nested_entries:
                group_meta: Dict[str, Any] = {}
                if _looks_like_product_id(str(group_key)):
                    group_meta["product_id"] = str(group_key).strip()
                elif str(group_key).strip():
                    group_meta["category"] = str(group_key).strip()

                if isinstance(group_val, list):
                    children = _flatten_json_payload(group_val, section=section, depth=depth + 1)
                    for child in children:
                        grouped_out.append({**group_meta, **child})
                elif isinstance(group_val, dict):
                    children = _flatten_json_payload(group_val, section=section, depth=depth + 1)
                    for child in children:
                        grouped_out.append({**group_meta, **child})
            if grouped_out:
                return grouped_out

        # Otherwise single flat record
        return [payload]

    if isinstance(payload, (str, int)):
        s = str(payload).strip()
        if re.fullmatch(r"\d{8,24}", s):
            return [{"product_id": s}]

    return []


def _is_markdown_separator_row(line: str) -> bool:
    stripped = line.strip()
    if "|" not in stripped:
        return False
    cells = [c.strip() for c in stripped.strip("|").split("|")]
    if not cells:
        return False
    return all(bool(re.fullmatch(r":?-{2,}:?", c or "")) for c in cells)


def _split_markdown_row(line: str) -> List[str]:
    s = line.strip()
    if s.startswith("|"):
        s = s[1:]
    if s.endswith("|"):
        s = s[:-1]
    return [cell.strip() for cell in s.split("|")]


def _parse_markdown_table(raw_text: str) -> Optional[List[Dict[str, Any]]]:
    lines = [ln.strip() for ln in raw_text.splitlines() if ln.strip()]
    if len(lines) < 2:
        return None
    pipe_lines = [ln for ln in lines if "|" in ln]
    if len(pipe_lines) < 2:
        return None

    has_separator = any(_is_markdown_separator_row(ln) for ln in pipe_lines[:3])
    # Also accept pipe-delimited tables with header even without separator if all lines share column count >= 2
    first_cells = _split_markdown_row(pipe_lines[0])
    if len(first_cells) < 2:
        return None

    if not has_separator:
        return None

    headers = first_cells
    rows: List[Dict[str, Any]] = []
    for ln in pipe_lines[1:]:
        if _is_markdown_separator_row(ln):
            continue
        cells = _split_markdown_row(ln)
        row: Dict[str, Any] = {}
        has_val = False
        for idx, hdr in enumerate(headers):
            key = hdr.strip() or f"col_{idx + 1}"
            val = cells[idx].strip() if idx < len(cells) else ""
            if val:
                has_val = True
            row[key] = val
        if has_val:
            rows.append(row)
    return rows


def _looks_like_header_row(cells: List[str]) -> bool:
    if len(cells) < 2:
        return False
    alias_hits = 0
    for c in cells:
        norm = normalize_header_key(c)
        if norm in HEADER_ALIASES or _infer_target_by_suffix(c) is not None:
            alias_hits += 1
    return alias_hits >= 1 and not any(
        re.search(r"https?://", c, flags=re.IGNORECASE) for c in cells
    )


def _parse_delimited_table(raw_text: str) -> Optional[List[Dict[str, Any]]]:
    lines = [ln for ln in raw_text.splitlines() if ln.strip() and not ln.strip().startswith("#")]
    if len(lines) < 2:
        return None

    first = lines[0]
    delimiter: Optional[str] = None
    if "\t" in first:
        delimiter = "\t"
    elif "|" in first and not _is_markdown_separator_row(first):
        delimiter = "|"
    else:
        comma_cnt = first.count(",")
        semi_cnt = first.count(";")
        if semi_cnt > comma_cnt and semi_cnt >= 1:
            delimiter = ";"
        elif comma_cnt >= 1:
            delimiter = ","

    if not delimiter:
        return None

    reader = csv.reader(io.StringIO("\n".join(lines)), delimiter=delimiter)
    parsed_rows = [[c.strip() for c in r] for r in reader if any(c.strip() for c in r)]
    if len(parsed_rows) < 2:
        return None

    headers = parsed_rows[0]
    if not _looks_like_header_row(headers):
        return None

    out: List[Dict[str, Any]] = []
    for data_cells in parsed_rows[1:]:
        row: Dict[str, Any] = {}
        has_val = False
        for idx, hdr in enumerate(headers):
            key = hdr or f"col_{idx + 1}"
            val = data_cells[idx] if idx < len(data_cells) else ""
            if val != "":
                has_val = True
            row[key] = val
        if has_val:
            out.append(row)
    return out


def _infer_target_by_suffix(header: str) -> Optional[str]:
    low = header.strip().lower()
    norm = normalize_header_key(header)
    if not norm:
        return None

    # Symbol & readable IDR / % patterns
    if any(tok in low for tok in ("gmv", "omzet", "omset", "revenue")) and any(
        u in low for u in ("idr", "rp", "rupiah", "_idr", "_rp")
    ):
        return "estimatedGmv"
    if any(tok in low for tok in ("komisi", "commission")) and (
        "%" in low or any(u in low for u in ("pct", "persen", "percent", "rate"))
    ):
        return "commission"
    if any(tok in low for tok in ("komisi", "commission")) and any(
        u in low for u in ("idr", "rp", "rupiah")
    ):
        return "komisiIdr"
    if any(tok in low for tok in ("harga", "price")) and any(
        u in low for u in ("idr", "rp", "rupiah")
    ):
        return "price"
    if any(tok in low for tok in ("terjual", "sold", "sales")) and any(
        u in low for u in ("total", "unit", "count", "qty")
    ):
        return "sales"
    if norm.endswith(("idr", "rp", "rupiah")):
        if "gmv" in norm or "revenue" in norm or "omzet" in norm or "omset" in norm:
            return "estimatedGmv"
        if "komisi" in norm or "commission" in norm:
            return "komisiIdr"
        if "harga" in norm or "price" in norm:
            return "price"
    if norm.endswith(("pct", "persen", "percent")):
        if "komisi" in norm or "commission" in norm:
            return "commission"
        if "growth" in norm or "pertumbuhan" in norm:
            return "salesGrowth"
        if "er" in norm or "engagement" in norm:
            return "engagementRate"
        if "cvr" in norm or "conversion" in norm:
            return "conversionRate"
    if norm.endswith("count"):
        if "view" in norm or "play" in norm:
            return "views"
        if "like" in norm or "digg" in norm:
            return "likes"
        if "comment" in norm:
            return "comments"
        if "share" in norm:
            return "shares"
        if "creator" in norm:
            return "affiliateCreators"
    return None


def _infer_target_by_values(header: str, sample_values: List[Any]) -> Optional[str]:
    non_empty = [str(v).strip() for v in sample_values if v is not None and str(v).strip() != ""]
    if not non_empty:
        return None
    low_hdr = header.strip().lower()

    if all("tiktok.com" in v.lower() and ("/video/" in v.lower() or "vt.tiktok" in v.lower() or "vm.tiktok" in v.lower()) for v in non_empty):
        return "tiktokUrl"
    if all("tokopedia.com" in v.lower() or "shop-id.tiktok.com" in v.lower() or "/pdp/" in v.lower() for v in non_empty):
        return "tiktokShopUrl"
    if all(re.fullmatch(r"\d{15,24}", v) for v in non_empty):
        if any(tok in low_hdr for tok in ("vid", "aweme", "content", "clip")):
            return "id"
        if any(tok in low_hdr for tok in ("prod", "produk", "item", "sku", "shop")):
            return "productId"
    if all(re.fullmatch(r"\d{1,3}(?:[.,]\d{1,2})?\s*%", v) for v in non_empty):
        if "komisi" in low_hdr or "comm" in low_hdr:
            return "commission"
        if "growth" in low_hdr or "tumbuh" in low_hdr:
            return "salesGrowth"
        return "engagementRate"
    return None


def map_and_infer_rows(
    raw_rows: List[Dict[str, Any]],
) -> Tuple[List[Dict[str, Any]], List[Dict[str, Any]]]:
    """Petakan nama kolom arbitrer ke field kanonik; kolom tak terpetakan disimpan di `_extra`.

    Mengembalikan (mapped_rows, column_mappings_report).
    """
    if not raw_rows:
        return [], []

    all_columns: List[str] = []
    seen_cols = set()
    for row in raw_rows:
        for k in row.keys():
            if k not in seen_cols:
                seen_cols.add(k)
                all_columns.append(k)

    # Known nested object keys belonging to structured records (do not classify as unmapped extra)
    structured_passthrough = {
        "campaign",
        "customProductView",
        "historicalData",
        "gallery",
        "creators",
        "trend",
        "relatedKeywords",
        "suggestedAngles",
        "videos",
        "visualKey",
        "extra",
    }

    column_decision: Dict[str, Tuple[Optional[str], str, float]] = {}
    report: List[Dict[str, Any]] = []

    for col in all_columns:
        if col in structured_passthrough:
            column_decision[col] = (col, "explicit", 1.0)
            continue

        target: Optional[str] = None
        method = "unmapped"
        confidence = 0.0

        norm = normalize_header_key(col)
        if col in CANONICAL_TARGETS:
            target = col
            method = "explicit"
            confidence = 1.0
        elif norm in HEADER_ALIASES:
            target = HEADER_ALIASES[norm]
            method = "alias"
            confidence = 0.95
        else:
            suf = _infer_target_by_suffix(col)
            if suf:
                target = suf
                method = "suffix"
                confidence = 0.85
            else:
                samples = [r.get(col) for r in raw_rows[:20]]
                val_target = _infer_target_by_values(col, samples)
                if val_target:
                    target = val_target
                    method = "value"
                    confidence = 0.72

        column_decision[col] = (target, method, confidence)
        report.append(
            {
                "sourceColumn": col,
                "targetField": target,
                "method": method,
                "confidence": confidence,
            }
        )

    mapped_rows: List[Dict[str, Any]] = []
    for row in raw_rows:
        out_row: Dict[str, Any] = {}
        extra: Dict[str, Any] = {}
        if isinstance(row.get("extra"), dict):
            extra.update(row["extra"])

        # Track whether `id` originated from a video-specific header
        has_video_id_src = False

        for col, val in row.items():
            if col == "extra":
                continue
            target, _, _ = column_decision.get(col, (None, "unmapped", 0.0))
            if target:
                if target == "id" and any(t in normalize_header_key(col) for t in ("video", "aweme", "content")):
                    has_video_id_src = True
                # Preserve existing value if already set cleanly (prefer explicit target name)
                if target not in out_row or out_row[target] in (None, ""):
                    out_row[target] = val
            else:
                if val is not None and val != "":
                    extra[col] = val

        if has_video_id_src:
            out_row["_hasVideoIdSource"] = True
        if extra:
            out_row["_extra"] = extra
        mapped_rows.append(out_row)

    return mapped_rows, report


def detect_section(
    mapped_rows: List[Dict[str, Any]],
    column_report: List[Dict[str, Any]],
) -> str:
    """Inferensi section ('content'|'products'|'keywords'|'product-view'|'REVIEW') dari hasil pemetaan kolom."""
    if not mapped_rows:
        return "REVIEW"

    targets = {r.get("targetField") for r in column_report if r.get("targetField")}
    sources_norm = {normalize_header_key(str(r.get("sourceColumn", ""))) for r in column_report}

    # Product View: analysis / campaign / harga_idr + relevant_content_ids / tingkat_keyakinan
    if (
        "analisis" in targets
        or "tingkat_keyakinan" in targets
        or "relevantContentIds" in targets
        or any("campaign" == normalize_header_key(str(r.get("sourceColumn", ""))) for r in column_report)
    ):
        return "product-view"

    # Keywords: keyword column without video/product identifiers taking over
    if "keyword" in targets and "caption" not in targets and "name" not in targets:
        return "keywords"

    has_video_signal = (
        "tiktokUrl" in targets
        or "caption" in targets
        or "views" in targets
        or "creatorHandle" in targets
        or any(s in sources_norm for s in ("videoid", "awemeid", "contentid"))
        or any(bool(r.get("_hasVideoIdSource")) for r in mapped_rows)
    )
    if has_video_signal:
        return "content"

    # Partial video row: id + productId + (sales or estimatedGmv), without product name/price
    if (
        "id" in targets
        and "productId" in targets
        and ("sales" in targets or "estimatedGmv" in targets)
        and "name" not in targets
        and "price" not in targets
    ):
        return "content"

    if "name" in targets and (
        "price" in targets
        or "commission" in targets
        or "unitsSold" in targets
        or "tiktokShopUrl" in targets
        or "shopName" in targets
        or "id" in targets
        or "productId" in targets
    ):
        return "products"

    if "productId" in targets and ("price" in targets or "shopName" in targets):
        return "products"

    return "REVIEW"


def infer_and_flatten(
    raw_input: str,
    section: str = "auto",
) -> Dict[str, Any]:
    """Pipeline lengkap: parse lossless → ratakan struktur tergrup → petakan kolom → deteksi section.

    Mengembalikan dict berisi ok/rows/columnMappings/detectedSection/inputFormat/errors.
    """
    trimmed = raw_input.strip()
    if not trimmed:
        return {
            "ok": False,
            "rows": [],
            "columnMappings": [],
            "detectedSection": "REVIEW",
            "inputFormat": "unknown",
            "errors": ["Input kosong. Masukkan JSON, CSV/TSV, tabel Markdown, atau daftar URL."],
        }

    # 1. JSON / grouped JSON (lossless >15 digit integers -> strings)
    if trimmed.startswith("{") or trimmed.startswith("["):
        try:
            payload = parse_json_lossless(trimmed)
            flat = _flatten_json_payload(payload, section=section)
            if flat:
                mapped, report = map_and_infer_rows(flat)
                detected = detect_section(mapped, report)
                return {
                    "ok": True,
                    "rows": mapped,
                    "columnMappings": report,
                    "detectedSection": detected,
                    "inputFormat": "json",
                    "errors": [],
                }
        except json.JSONDecodeError:
            pass

    # 2. NDJSON / JSON-Lines (lossless)
    lines = [ln.strip().rstrip(",") for ln in trimmed.splitlines() if ln.strip()]
    if lines and all(ln.startswith("{") and ln.endswith("}") for ln in lines):
        nd_rows: List[Dict[str, Any]] = []
        nd_ok = True
        for ln in lines:
            try:
                obj = parse_json_lossless(ln)
                if isinstance(obj, dict):
                    nd_rows.extend(_flatten_json_payload(obj, section=section))
                else:
                    nd_ok = False
                    break
            except json.JSONDecodeError:
                nd_ok = False
                break
        if nd_ok and nd_rows:
            mapped, report = map_and_infer_rows(nd_rows)
            detected = detect_section(mapped, report)
            return {
                "ok": True,
                "rows": mapped,
                "columnMappings": report,
                "detectedSection": detected,
                "inputFormat": "ndjson",
                "errors": [],
            }

    # 3. Markdown Table
    md_rows = _parse_markdown_table(trimmed)
    if md_rows:
        mapped, report = map_and_infer_rows(md_rows)
        detected = detect_section(mapped, report)
        return {
            "ok": True,
            "rows": mapped,
            "columnMappings": report,
            "detectedSection": detected,
            "inputFormat": "markdown",
            "errors": [],
        }

    # 4. CSV / TSV / Semicolon / Pipe table with header row
    delim_rows = _parse_delimited_table(trimmed)
    if delim_rows:
        mapped, report = map_and_infer_rows(delim_rows)
        detected = detect_section(mapped, report)
        return {
            "ok": True,
            "rows": mapped,
            "columnMappings": report,
            "detectedSection": detected,
            "inputFormat": "table",
            "errors": [],
        }

    return {
        "ok": False,
        "rows": [],
        "columnMappings": [],
        "detectedSection": "REVIEW",
        "inputFormat": "text",
        "errors": [],
    }
