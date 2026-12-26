"""Normalizer & validasi baris per section katalog Katalis.

Empat normalizer murni (content, products, keywords, product-view) mengubah baris
mentah hasil ekstraksi menjadi entri katalog final dengan aturan validasi ketat:
- ID video/produk berbentuk float/notasi ilmiah ditolak (presisi sudah hilang).
- Komisi 0-100, rating 0-5, indeks keyword dipetakan ke 0-100.
- Kategori di-resolve via `katalis.categories.auto_categorize_v2` (eksplisit →
  batch → rule kata kunci; ambigu → "Perlu Tinjau").
- Saat `enrich=True`, metadata live TikTok/Shop digabung ke entri (opsional).

Semua fungsi mengembalikan (items, errors, stats) dan tidak pernah melempar
exception untuk baris yang gagal — kegagalan dikumpulkan sebagai pesan error.
"""

from __future__ import annotations

import re
import statistics
from concurrent.futures import ThreadPoolExecutor, as_completed
from typing import Any, Dict, List, Optional, Set, Tuple

from katalis import categories
from katalis.enrich import (
    ALLOWED_TIKTOK_HOSTS,
    fetch_live_shop_product,
    fetch_live_tiktok_video,
    is_safe_external_url,
)
from katalis.values import (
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


def compute_content_anomalies(items: List[Dict[str, Any]]) -> List[str]:
    """Deteksi anomali batch konten: video_id duplikat, GMV tanpa sales, GMV/unit outlier, komisi konflik."""
    warnings: List[str] = []

    # 1. video_id duplikat di dalam batch
    vid_counts: Dict[str, int] = {}
    for entry in items:
        vid = str(entry.get("id") or "")
        if vid:
            vid_counts[vid] = vid_counts.get(vid, 0) + 1
    dup_vids = [vid for vid, cnt in vid_counts.items() if cnt > 1]
    if dup_vids:
        warnings.append(
            f"Terdapat {len(dup_vids)} video_id duplikat di dalam batch ({', '.join(dup_vids[:5])}{'...' if len(dup_vids) > 5 else ''})."
        )

    # 2. sales == 0 && estimatedGmv > 0
    for idx, entry in enumerate(items):
        sales = entry.get("sales") or 0
        gmv = entry.get("estimatedGmv")
        if sales == 0 and gmv is not None and gmv > 0:
            warnings.append(
                f"Konten #{idx + 1} ({entry.get('id')}): Penjualan bernilai 0 tetapi GMV tercatat Rp{gmv:,}."
            )

    # 3. Outlier GMV/unit per productId & komisi konflik per productId
    by_pid_unit_gmv: Dict[str, List[Tuple[str, float]]] = {}
    by_pid_commissions: Dict[str, Set[float]] = {}
    for entry in items:
        pid = str(entry.get("productId") or "").strip()
        if not pid:
            continue
        sales = entry.get("sales") or 0
        gmv = entry.get("estimatedGmv")
        if sales > 0 and gmv is not None and gmv > 0:
            by_pid_unit_gmv.setdefault(pid, []).append((str(entry.get("id")), gmv / sales))
        comm = entry.get("commission")
        if comm is not None:
            by_pid_commissions.setdefault(pid, set()).add(round(float(comm), 2))

    for pid, vals in by_pid_unit_gmv.items():
        if len(vals) < 2:
            continue
        med = statistics.median(v for _, v in vals)
        if med <= 0:
            continue
        for vid, ugmv in vals:
            if ugmv > med * 2.5 or ugmv < med * 0.4:
                warnings.append(
                    f"Anomali GMV/unit pada video {vid} (produk {pid}): Rp{round(ugmv):,} vs median Rp{round(med):,}."
                )

    for pid, comms in by_pid_commissions.items():
        if len(comms) > 1:
            sorted_comms = ", ".join(f"{c}%" for c in sorted(comms))
            warnings.append(
                f"Komisi berbeda ditemukan untuk produk {pid} dalam satu batch ({sorted_comms})."
            )

    return warnings


def normalize_content_items(
    raw_items: List[Dict[str, Any]],
    enrich: bool = False,
    batch_category: Optional[str] = None,
    batch_subcategory: Optional[str] = None,
) -> Tuple[List[Dict[str, Any]], List[str], Dict[str, Any]]:
    """Validasi & normalisasi baris Trending Content (video TikTok affiliate)."""
    out: List[Dict[str, Any]] = []
    errors: List[str] = []
    live_results: Dict[int, Dict[str, Any]] = {}
    shop_checks: Dict[str, Dict[str, Any]] = {}

    if enrich:
        to_enrich: List[Tuple[int, str]] = []
        for idx, item in enumerate(raw_items[:25]):
            url = to_str(pick(item, "tiktokUrl", "tiktok_url", "videoUrl", "video_url", "url", "link", "share_url"))
            vid_hint = to_str(pick(item, "video_id", "videoId", "aweme_id", "id"))
            if not url and re.fullmatch(r"\d{15,24}", vid_hint):
                url = f"https://www.tiktok.com/video/{vid_hint}"
            if url and is_safe_external_url(url, ALLOWED_TIKTOK_HOSTS):
                to_enrich.append((idx, url))

        if to_enrich:
            with ThreadPoolExecutor(max_workers=6) as pool:
                future_map = {
                    pool.submit(fetch_live_tiktok_video, url, 5.0): idx
                    for idx, url in to_enrich
                }
                for fut in as_completed(future_map):
                    idx = future_map[fut]
                    try:
                        live_results[idx] = fut.result()
                    except Exception:
                        pass

    tiktok_verified_count = 0
    shop_verified_count = 0
    auto_cat_count = 0

    for idx, item in enumerate(raw_items):
        live = live_results.get(idx, {})

        tiktok_url = to_str(
            live.get("resolvedUrl")
            or pick(item, "tiktokUrl", "tiktok_url", "videoUrl", "video_url", "url", "link", "share_url")
        )
        raw_vid_id = to_str(
            live.get("videoId")
            or pick(item, "id", "video_id", "videoId", "aweme_id", "item_id")
            or extract_tiktok_video_id(tiktok_url)
        )

        # Tolak ID yang rusak berbentuk float / notasi ilmiah
        raw_id_val = pick(item, "id", "video_id", "videoId", "aweme_id", "item_id")
        if isinstance(raw_id_val, float) or (isinstance(raw_id_val, str) and re.search(r"[eE][+-]?\d+", raw_id_val)):
            errors.append(f"Konten #{idx + 1}: video_id berbentuk desimal/notasi ilmiah ('{raw_id_val}'); pastikan ID berupa angka utuh/string.")
            continue

        raw_caption = to_str(
            pick(item, "caption", "title", "desc", "description", "judul", "teks", "text")
            or live.get("caption")
        )
        if not raw_caption and not raw_vid_id and not tiktok_url:
            errors.append(f"Konten #{idx + 1}: isi minimal 'video_id', 'tiktokUrl', atau 'caption'.")
            continue

        caption = raw_caption or f"Video TikTok Affiliate #{raw_vid_id or (idx + 1)}"

        raw_creator = to_str(
            pick(item, "creatorHandle", "creator_handle", "creator", "author", "username", "handle", "kreator", "nickname")
            or live.get("creatorHandle")
        )
        creator = ""
        if raw_creator and raw_creator.lower() != "@creator.id":
            creator = raw_creator if raw_creator.startswith("@") else f"@{raw_creator}"

        raw_pid_val = pick(item, "productId", "product_id", "productUrl", "product_url", "tiktokShopUrl", "shop_url", "tokopedia_url")
        if isinstance(raw_pid_val, float) or (isinstance(raw_pid_val, str) and re.search(r"^\d+\.\d+[eE][+-]?\d+$", raw_pid_val)):
            errors.append(f"Konten #{idx + 1}: product_id berbentuk desimal/notasi ilmiah ('{raw_pid_val}').")
            continue

        product_id = extract_product_id(raw_pid_val or live.get("productId"))

        # Verifikasi opsional TikTok Shop bila product_id ada dan enrich=True
        shop_verified = False
        if product_id:
            if enrich and len(shop_checks) < 15:
                if product_id not in shop_checks:
                    shop_checks[product_id] = fetch_live_shop_product(product_id, 4.0)
                shop_verified = bool(shop_checks[product_id].get("shopVerified"))
            if shop_verified:
                shop_verified_count += 1

        content_type = to_str(pick(item, "type", "contentType", "format"), "video").lower()
        if content_type not in ("video", "photo"):
            content_type = "photo" if "/photo/" in tiktok_url.lower() else "video"

        duration_sec_in = to_int(pick(item, "durationSeconds", "duration_seconds", "durasi_detik"), None)
        duration_in = to_str(pick(item, "duration", "durasi"))
        if duration_sec_in is not None and duration_sec_in > 0:
            duration_sec = duration_sec_in
            duration = duration_in or format_duration(duration_sec)
        elif live.get("durationSeconds"):
            duration_sec = int(live["durationSeconds"])
            duration = to_str(live.get("duration"), format_duration(duration_sec))
        else:
            duration = duration_in or "00:30"
            duration_sec = parse_duration_seconds(duration, 30)

        raw_label = to_str(pick(item, "label", "badge", "promo_type")).upper()
        label = raw_label if raw_label in ("AD", "AI") else None

        source = to_str(pick(item, "source", "sumber"), "Creator Affiliate")
        if source not in ("Creator Affiliate", "Official Brand", "TikTok Shop Live"):
            source = "Creator Affiliate"

        raw_views_val = pick(item, "views", "view_count", "play_count", "playCount", "plays", "tayangan", "impressions") or live.get("views")
        try:
            views = int(round(parse_number_strict(raw_views_val, field_label="Views") or 0))
            likes = int(round(parse_number_strict(pick(item, "likes", "like_count", "digg_count", "diggCount", "suka") or live.get("likes"), field_label="Likes") or 0))
            comments = int(round(parse_number_strict(pick(item, "comments", "comment_count", "commentCount", "komentar", "komen") or live.get("comments"), field_label="Comments") or 0))
            shares = int(round(parse_number_strict(pick(item, "shares", "share_count", "shareCount", "bagikan", "share") or live.get("shares"), field_label="Shares") or 0))
            sales = int(round(parse_number_strict(pick(item, "sales", "unitsSold", "units_sold", "total_sales", "sold", "terjual", "penjualan", "orders"), field_label="Sales") or 0))
            gmv_parsed = parse_number_strict(
                pick(item, "estimatedGmv", "estimated_gmv", "gmv", "gmv_idr", "gmv_rp", "revenue", "revenue_idr", "omzet", "omzet_idr", "omset", "total_gmv"),
                field_label="Estimated GMV",
            )
            unit_price_parsed = parse_number_strict(pick(item, "price", "harga", "harga_idr"), field_label="Price")
            eng_parsed = parse_number_strict(pick(item, "engagementRate", "engagement_rate", "er"), field_label="Engagement Rate")
            comm_parsed = parse_number_strict(
                pick(item, "commission", "commission_pct", "commission_rate", "komisi", "komisi_pct", "komisi_persen"),
                field_label="Komisi",
            )
        except NumberParseError as exc:
            errors.append(f"Konten #{idx + 1}: {exc}")
            continue

        if comm_parsed is not None and (comm_parsed < 0 or comm_parsed > 100):
            errors.append(f"Konten #{idx + 1}: Komisi (%) harus 0-100.")
            continue

        gmv: Optional[int] = int(round(gmv_parsed)) if gmv_parsed is not None else None
        unit_price = int(round(unit_price_parsed)) if unit_price_parsed is not None else None
        if gmv is None and sales > 0 and unit_price and unit_price > 0:
            gmv = sales * unit_price

        if eng_parsed is not None:
            eng_rate: Optional[float] = round(float(eng_parsed), 2)
        elif views > 0 and (likes > 0 or comments > 0 or shares > 0):
            eng_rate = round(((likes + comments + shares) / views) * 100, 2)
        else:
            eng_rate = None

        explicit_cat = pick(item, "category", "kategori")
        explicit_subcat = to_str(pick(item, "subcategory", "subCategory", "sub_category", "subkategori") or batch_subcategory)
        shop_title_hint = to_str(shop_checks.get(product_id, {}).get("title")) if product_id else ""
        cat_info = categories.auto_categorize_v2(
            f"{raw_caption} {shop_title_hint}".strip(),
            explicit_cat,
            batch_category=batch_category,
            explicit_subcategory=explicit_subcat or None,
        )
        category = cat_info["category"]
        resolved_subcat = cat_info.get("subCategory") or explicit_subcat or None
        auto_vkey = cat_info["visualKey"]
        was_auto_cat = bool(cat_info["autoCategorized"])
        cat_source = cat_info["categorySource"]
        if was_auto_cat:
            auto_cat_count += 1

        if not raw_vid_id and not tiktok_url:
            errors.append(f"Konten #{idx + 1}: wajib memiliki video_id atau tiktokUrl untuk identitas unik.")
            continue

        video_id = raw_vid_id or slug_id("vid", idx, creator)
        if not tiktok_url:
            num_id = re.sub(r"[^0-9]", "", video_id)
            if not num_id:
                errors.append(f"Konten #{idx + 1}: wajib memiliki tiktokUrl atau video_id numerik.")
                continue
            if creator:
                tiktok_url = f"https://www.tiktok.com/@{creator.lstrip('@')}/video/{num_id}"
            else:
                tiktok_url = f"https://www.tiktok.com/video/{num_id}"

        img = to_str(
            pick(item, "image", "thumbnail", "thumbnail_url", "cover", "cover_url", "origin_cover", "poster")
            or live.get("image")
        )

        is_verified = bool(live.get("verified"))
        if is_verified:
            tiktok_verified_count += 1
        is_partial = (not raw_caption) or (not creator) or (raw_views_val is None)
        validation_status = "verified" if is_verified else ("partial" if is_partial else "manual")

        entry: Dict[str, Any] = {
            "id": video_id,
            "type": content_type,
            "caption": caption,
            "creatorHandle": creator,
            "publishedAt": to_str(pick(item, "publishedAt", "published_at", "tanggal"), now_date()),
            "duration": duration,
            "durationSeconds": duration_sec,
            "label": label,
            "source": source,
            "category": category,
            **({"categoryId": cat_info["categoryId"]} if cat_info.get("categoryId") else {}),
            **({"subCategory": resolved_subcat} if resolved_subcat else {}),
            **({"subcategoryId": cat_info["subcategoryId"]} if cat_info.get("subcategoryId") else {}),
            "views": views,
            "likes": likes,
            "comments": comments,
            "shares": shares,
            "engagementRate": eng_rate,
            "sales": sales,
            "estimatedGmv": gmv,
            "productId": product_id,
            **({"commission": round(float(comm_parsed), 2)} if comm_parsed is not None else {}),
            "visualKey": to_str(item.get("visualKey"), auto_vkey),
            "tiktokUrl": tiktok_url,
            "autoCategorized": was_auto_cat,
            "categorySource": cat_source,
            "shopVerified": shop_verified,
            "validationStatus": validation_status,
        }
        if img:
            entry["image"] = img
        if isinstance(item.get("_extra"), dict) and item["_extra"]:
            entry["extra"] = item["_extra"]
        out.append(entry)

    cat_counts: Dict[str, int] = {}
    for x in out:
        cat_counts[x["category"]] = cat_counts.get(x["category"], 0) + 1

    anomaly_warnings = compute_content_anomalies(out)

    return out, errors, {
        "total": len(out),
        "enriched": len(live_results),
        "tiktokVerified": tiktok_verified_count,
        "shopVerified": shop_verified_count,
        "autoCategorized": auto_cat_count,
        "detectedCategories": cat_counts,
        "warnings": anomaly_warnings,
    }


def normalize_product_items(
    raw_items: List[Dict[str, Any]],
    enrich: bool = False,
    batch_category: Optional[str] = None,
    batch_subcategory: Optional[str] = None,
) -> Tuple[List[Dict[str, Any]], List[str], Dict[str, Any]]:
    """Validasi & normalisasi baris Trending Products (produk affiliate TikTok Shop)."""
    out: List[Dict[str, Any]] = []
    errors: List[str] = []
    shop_verified_count = 0
    auto_cat_count = 0

    for idx, item in enumerate(raw_items):
        raw_pid = pick(item, "id", "productId", "product_id")
        if isinstance(raw_pid, float) or (isinstance(raw_pid, str) and re.search(r"^\d+\.\d+[eE][+-]?\d+$", raw_pid)):
            errors.append(f"Produk #{idx + 1}: 'product_id' berbentuk notasi ilmiah ('{raw_pid}') dan sudah kehilangan presisi.")
            continue

        pid = extract_product_id(
            pick(item, "id", "productId", "product_id", "tiktokShopUrl", "shop_url", "url", "tokopedia_url")
        ) or to_str(pick(item, "id", "productId", "product_id"))

        if not pid or not re.fullmatch(r"\d{8,24}", pid):
            errors.append(f"Produk #{idx + 1}: 'product_id' numerik valid (8-24 digit) wajib diisi.")
            continue

        shop_live: Dict[str, Any] = {}
        if enrich and idx < 15:
            shop_live = fetch_live_shop_product(pid, 4.0)

        name = to_str(
            pick(item, "name", "title", "product_name", "nama_produk", "nama")
            or shop_live.get("title")
        )
        if not name:
            errors.append(f"Produk #{idx + 1}: nama produk wajib diisi.")
            continue

        try:
            price_f = parse_number_strict(pick(item, "price", "harga", "harga_idr", "real_price"), field_label="Harga")
            commission = parse_number_strict(pick(item, "commission", "commission_pct", "komisi", "komisi_pct", "komisi_persen", "commission_rate"), field_label="Komisi")
            views_f = parse_number_strict(pick(item, "views", "view_count", "tayangan"), field_label="Views")
            sold_f = parse_number_strict(pick(item, "unitsSold", "units_sold", "sales", "total_sales", "sold", "terjual"), field_label="Terjual")
            gmv_f = parse_number_strict(pick(item, "estimatedGmv", "estimated_gmv", "gmv", "gmv_idr", "omzet", "revenue"), field_label="Estimated GMV")
            rating = parse_number_strict(pick(item, "rating", "skor"), field_label="Rating")
            sales_growth = parse_number_strict(pick(item, "salesGrowth", "sales_growth", "pertumbuhan", "growth"), allow_negative=True, field_label="Pertumbuhan")
            cvr = parse_number_strict(pick(item, "conversionRate", "conversion_rate", "cvr"), field_label="Conversion Rate")
            creators_f = parse_number_strict(pick(item, "affiliateCreators", "affiliate_creators", "creators_count"), field_label="Affiliate Creators")
            rank_f = parse_number_strict(pick(item, "trendingRank", "trending_rank", "rank"), field_label="Trending Rank")
        except NumberParseError as exc:
            errors.append(f"Produk #{idx + 1}: {exc}")
            continue

        if rating is not None and (rating < 0 or rating > 5):
            errors.append(f"Produk #{idx + 1}: Rating harus 0-5.")
            continue
        if commission is not None and (commission < 0 or commission > 100):
            errors.append(f"Produk #{idx + 1}: Komisi (%) harus 0-100.")
            continue

        price = int(round(price_f)) if price_f is not None else None
        views = int(round(views_f)) if views_f is not None else None
        units_sold = int(round(sold_f)) if sold_f is not None else None
        estimated_gmv = int(round(gmv_f)) if gmv_f is not None else None
        if estimated_gmv is None and price is not None and units_sold is not None:
            estimated_gmv = price * units_sold

        raw_badge = pick(item, "badge", "label")
        badge = raw_badge if raw_badge in ("Trending", "New") else None
        shop_url = to_str(pick(item, "tiktokShopUrl", "shop_url", "url")) or f"https://shop-id.tiktok.com/view/product/{pid}"
        img = to_str(pick(item, "image", "thumbnail", "cover") or shop_live.get("image"))

        explicit_cat = pick(item, "category", "kategori")
        explicit_subcat = to_str(pick(item, "subcategory", "subCategory", "sub_category", "subkategori") or batch_subcategory)
        cat_info = categories.auto_categorize_v2(
            f"{name} {to_str(pick(item, 'description', 'deskripsi', 'subcategory'))}",
            explicit_cat,
            batch_category=batch_category,
            explicit_subcategory=explicit_subcat or None,
        )
        category = cat_info["category"]
        resolved_subcat = cat_info.get("subCategory") or explicit_subcat or None
        auto_vkey = cat_info["visualKey"]
        was_auto_cat = bool(cat_info["autoCategorized"])
        cat_source = cat_info["categorySource"]
        if was_auto_cat:
            auto_cat_count += 1

        visual_key = to_str(item.get("visualKey"), auto_vkey)
        gallery = item.get("gallery")
        if not isinstance(gallery, list) or len(gallery) == 0:
            gallery = [{"id": "g1", "label": "Primary", "visualKey": visual_key, **({"image": img} if img else {})}]

        creators = item.get("creators") if isinstance(item.get("creators"), list) else []
        is_shop_verified = bool(shop_live.get("shopVerified"))
        if is_shop_verified:
            shop_verified_count += 1

        entry: Dict[str, Any] = {
            "id": pid,
            "name": name,
            "category": category,
            **({"categoryId": cat_info["categoryId"]} if cat_info.get("categoryId") else {}),
            "subcategory": resolved_subcat or "General",
            **({"subCategory": resolved_subcat} if resolved_subcat else {}),
            **({"subcategoryId": cat_info["subcategoryId"]} if cat_info.get("subcategoryId") else {}),
            "shopName": to_str(pick(item, "shopName", "shop_name", "toko", "seller"), "—"),
            "price": price,
            "rating": rating,
            "commission": commission,
            "views": views,
            "unitsSold": units_sold,
            "estimatedGmv": estimated_gmv,
            "salesGrowth": sales_growth,
            "conversionRate": cvr,
            "affiliateCreators": int(round(creators_f)) if creators_f is not None else None,
            "trendingRank": int(round(rank_f)) if rank_f is not None else None,
            "badge": badge,
            "description": to_str(pick(item, "description", "deskripsi"), f"Produk affiliate {name}"),
            "tiktokShopUrl": shop_url,
            "visualKey": visual_key,
            "gallery": gallery,
            "addedAt": to_str(pick(item, "addedAt", "added_at"), now_date()),
            "historicalData": item.get("historicalData") if isinstance(item.get("historicalData"), dict) else None,
            "creators": creators,
            "autoCategorized": was_auto_cat,
            "categorySource": cat_source,
            "shopVerified": is_shop_verified,
            "validationStatus": "verified" if is_shop_verified else "manual",
        }
        if img:
            entry["image"] = img
        if isinstance(item.get("_extra"), dict) and item["_extra"]:
            entry["extra"] = item["_extra"]
        out.append(entry)

    cat_counts: Dict[str, int] = {}
    for x in out:
        cat_counts[x["category"]] = cat_counts.get(x["category"], 0) + 1

    return out, errors, {
        "total": len(out),
        "enriched": shop_verified_count,
        "tiktokVerified": 0,
        "shopVerified": shop_verified_count,
        "autoCategorized": auto_cat_count,
        "detectedCategories": cat_counts,
        "warnings": [],
    }


def normalize_keyword_items(
    raw_items: List[Dict[str, Any]],
    enrich: bool = False,
    batch_category: Optional[str] = None,
    batch_subcategory: Optional[str] = None,
) -> Tuple[List[Dict[str, Any]], List[str], Dict[str, Any]]:
    """Validasi & normalisasi baris Keyword Volume (riset kata kunci)."""
    out: List[Dict[str, Any]] = []
    errors: List[str] = []
    auto_cat_count = 0
    cat_counts: Dict[str, int] = {}

    for idx, item in enumerate(raw_items):
        keyword = to_str(pick(item, "keyword", "kw", "kata_kunci", "query", "term"))
        if not keyword:
            errors.append(f"Keyword #{idx + 1}: field 'keyword' wajib diisi.")
            continue

        product_id_str = extract_product_id(pick(item, "productId", "product_id", "pid"))
        product_id: Optional[str] = product_id_str if product_id_str else None

        rel_in = to_str(pick(item, "relevance", "relevansi")).capitalize()
        relevance = rel_in if rel_in in ("High", "Medium", "Niche") else None

        comp_in = to_str(pick(item, "competition", "kompetisi")).capitalize()
        competition = comp_in if comp_in in ("Low", "Medium", "High") else None

        try:
            demand_f = parse_number_strict(pick(item, "demandIndex", "demand_index", "demand"), field_label="Demand Index")
            supply_f = parse_number_strict(pick(item, "supplyIndex", "supply_index", "supply"), field_label="Supply Index")
            gap_f = parse_number_strict(pick(item, "keywordGapScore", "keyword_gap_score", "gap"), field_label="Gap Score")
            opp_f = parse_number_strict(pick(item, "opportunityScore", "opportunity_score", "opportunity"), field_label="Opportunity Score")
            rel_score_f = parse_number_strict(pick(item, "relevanceScore", "relevance_score"), field_label="Relevance Score")
            vol_f = parse_number_strict(pick(item, "estimatedVolume", "estimated_volume", "volume", "pencarian"), field_label="Volume")
            growth_f = parse_number_strict(pick(item, "growth", "pertumbuhan"), allow_negative=True, field_label="Growth")
            rel_cnt_f = parse_number_strict(pick(item, "relatedContentCount", "related_content_count"), field_label="Content Count")
        except NumberParseError as exc:
            errors.append(f"Keyword #{idx + 1}: {exc}")
            continue

        demand = max(0, min(100, int(round(demand_f)))) if demand_f is not None else None
        supply = max(0, min(100, int(round(supply_f)))) if supply_f is not None else None

        if gap_f is not None:
            gap_score: Optional[int] = max(0, min(100, int(round(gap_f))))
        elif demand is not None and supply is not None:
            gap_score = min(99, max(0, round(max(0, demand - supply * 0.65) + 18)))
        else:
            gap_score = None

        if opp_f is not None:
            opp_score: Optional[int] = max(0, min(100, int(round(opp_f))))
        elif demand is not None and gap_score is not None:
            opp_score = round((demand + gap_score) / 2)
        else:
            opp_score = None

        raw_trend = item.get("trend")
        trend = raw_trend if isinstance(raw_trend, list) and len(raw_trend) > 0 else None

        related_raw = pick(item, "relatedKeywords", "related_keywords", default=[])
        angles_raw = pick(item, "suggestedAngles", "suggested_angles", default=[])
        related = [str(x).strip() for x in (related_raw if isinstance(related_raw, list) else []) if str(x).strip()]
        angles = [str(x).strip() for x in (angles_raw if isinstance(angles_raw, list) else []) if str(x).strip()]

        explicit_cat = pick(item, "category", "kategori")
        explicit_subcat = to_str(pick(item, "subcategory", "subCategory", "sub_category", "subkategori") or batch_subcategory)
        cat_info = categories.auto_categorize_v2(
            keyword,
            explicit_cat,
            batch_category=batch_category,
            explicit_subcategory=explicit_subcat or None,
        )
        cat = cat_info["category"]
        resolved_subcat = cat_info.get("subCategory") or explicit_subcat or None
        was_auto = bool(cat_info["autoCategorized"])
        cat_source = cat_info["categorySource"]
        if was_auto:
            auto_cat_count += 1
        cat_counts[cat] = cat_counts.get(cat, 0) + 1

        scope = product_id or "global"
        kw_slug = re.sub(r"[^a-z0-9]+", "_", keyword.lower()).strip("_")[:48]
        kw_entry: Dict[str, Any] = {
            "id": to_str(item.get("id")) or f"kw_{scope}_{kw_slug or (idx + 1)}",
            "productId": product_id,
            "keyword": keyword,
            "category": cat,
            **({"categoryId": cat_info["categoryId"]} if cat_info.get("categoryId") else {}),
            **({"subCategory": resolved_subcat} if resolved_subcat else {}),
            **({"subcategoryId": cat_info["subcategoryId"]} if cat_info.get("subcategoryId") else {}),
            "relevance": relevance,
            "relevanceScore": max(0, min(100, int(round(rel_score_f)))) if rel_score_f is not None else None,
            "estimatedVolume": max(0, int(round(vol_f))) if vol_f is not None else None,
            "growth": round(float(growth_f), 1) if growth_f is not None else None,
            "competition": competition,
            "relatedContentCount": max(0, int(round(rel_cnt_f))) if rel_cnt_f is not None else None,
            "demandIndex": demand,
            "supplyIndex": supply,
            "keywordGapScore": gap_score,
            "opportunityScore": opp_score,
            "trend": trend,
            "isLongTail": bool(item.get("isLongTail", len(keyword.split()) >= 3)),
            "relatedKeywords": related,
            "suggestedAngles": angles,
            "autoCategorized": was_auto,
            "categorySource": cat_source,
        }
        if isinstance(item.get("_extra"), dict) and item["_extra"]:
            kw_entry["extra"] = item["_extra"]
        out.append(kw_entry)

    return out, errors, {
        "total": len(out),
        "enriched": 0,
        "tiktokVerified": 0,
        "shopVerified": 0,
        "autoCategorized": auto_cat_count,
        "detectedCategories": cat_counts,
        "warnings": [],
    }


def normalize_product_view_items(
    raw_items: List[Dict[str, Any]],
    enrich: bool = False,
    batch_category: Optional[str] = None,
    batch_subcategory: Optional[str] = None,
) -> Tuple[List[Dict[str, Any]], List[str], Dict[str, Any]]:
    """Validasi & normalisasi baris Product View + Content Relevance (campaign produk)."""
    out: List[Dict[str, Any]] = []
    errors: List[str] = []
    shop_verified_count = 0
    auto_cat_count = 0
    cat_counts: Dict[str, int] = {}

    for idx, item in enumerate(raw_items):
        campaign_raw = item.get("campaign") if isinstance(item.get("campaign"), dict) else item
        product_id = extract_product_id(
            pick(item, "product_id", "productId", "id", "url", "tiktokShopUrl")
            or pick(campaign_raw, "product_id", "productId", "id")
        )
        if not product_id or not re.fullmatch(r"\d{8,24}", product_id):
            errors.append(f"Product View #{idx + 1}: 'product_id' numerik (8-24 digit) wajib diisi.")
            continue

        shop_live: Dict[str, Any] = {}
        if enrich and idx < 15:
            shop_live = fetch_live_shop_product(product_id, 4.0)
            if shop_live.get("shopVerified"):
                shop_verified_count += 1

        try:
            harga_f = parse_number_strict(pick(campaign_raw, "harga_idr", "price", "harga"), field_label="Harga IDR")
            komisi_f = parse_number_strict(pick(campaign_raw, "komisi_persen", "commission", "komisi", "commission_pct"), field_label="Komisi (%)")
            komisi_idr_f = parse_number_strict(pick(campaign_raw, "komisi_idr", "komisiIdr"), field_label="Komisi IDR")
            sales_f = parse_number_strict(pick(campaign_raw, "total_sales", "sales", "unitsSold", "terjual"), field_label="Total Sales")
            growth_f = parse_number_strict(pick(campaign_raw, "pertumbuhan_persen", "growth", "salesGrowth"), allow_negative=True, field_label="Pertumbuhan (%)")
        except NumberParseError as exc:
            errors.append(f"Product View #{idx + 1}: {exc}")
            continue

        harga = max(0, int(round(harga_f or 0)))
        komisi_persen = max(0.0, float(komisi_f or 0.0))
        komisi_idr = int(round(komisi_idr_f)) if komisi_idr_f is not None else round(harga * (komisi_persen / 100.0))

        videos_in = campaign_raw.get("videos") if isinstance(campaign_raw.get("videos"), list) else []
        videos: List[Dict[str, Any]] = []
        for v in videos_in:
            if isinstance(v, str):
                vid_str = extract_tiktok_video_id(v) or v.strip()
                if vid_str:
                    videos.append({"video_id": vid_str, "sales": 0, "engagement_rate": None})
                continue
            if not isinstance(v, dict):
                continue
            vid = to_str(pick(v, "video_id", "videoId", "id")) or extract_tiktok_video_id(v.get("url") or v.get("tiktokUrl"))
            if not vid:
                continue
            er_val = to_number(pick(v, "engagement_rate", "engagementRate", "er"), None)
            videos.append({
                "video_id": vid,
                "sales": max(0, to_int(pick(v, "sales", "terjual", "unitsSold"), 0) or 0),
                "engagement_rate": round(float(er_val), 2) if er_val is not None else None,
            })

        relevant_ids_in = (
            pick(campaign_raw, "relevantContentIds", "relevant_content_ids", "relevan", "related_videos")
            or pick(item, "relevantContentIds", "relevant_content_ids", "relevan", "related_videos")
            or []
        )
        if isinstance(relevant_ids_in, str):
            relevant_ids = [x.strip() for x in re.split(r"[,\s]+", relevant_ids_in) if x.strip()]
        elif isinstance(relevant_ids_in, list):
            relevant_ids = [str(x).strip() for x in relevant_ids_in if str(x).strip()]
        else:
            relevant_ids = []

        analisis_text = to_str(pick(campaign_raw, "analisis", "analysis", "ringkasan"), "")
        title_hint = to_str(pick(item, "title", "name") or shop_live.get("title"))
        explicit_cat = pick(campaign_raw, "kategori", "category")
        explicit_subcat = to_str(pick(campaign_raw, "subCategory", "subcategory", "sub_category", "subkategori") or batch_subcategory)
        cat_info = categories.auto_categorize_v2(
            f"{title_hint} {analisis_text}",
            explicit_cat,
            batch_category=batch_category,
            explicit_subcategory=explicit_subcat or None,
        )
        kategori = cat_info["category"]
        resolved_subcat = cat_info.get("subCategory") or explicit_subcat or None
        was_auto = bool(cat_info["autoCategorized"])
        if was_auto:
            auto_cat_count += 1
        cat_counts[kategori] = cat_counts.get(kategori, 0) + 1

        campaign = {
            "product_id": product_id,
            "harga_idr": harga,
            "komisi_persen": komisi_persen,
            "komisi_idr": komisi_idr,
            "total_sales": max(0, int(round(sales_f or 0))),
            "tren": to_str(pick(campaign_raw, "tren", "trend"), "naik"),
            "pertumbuhan_persen": round(float(growth_f or 0.0), 2),
            "analisis": analisis_text,
            "tingkat_keyakinan": to_str(pick(campaign_raw, "tingkat_keyakinan", "confidence"), "sedang"),
            "market": to_str(pick(campaign_raw, "market", "pasar"), "Indonesia"),
            "periode": to_str(pick(campaign_raw, "periode", "period"), now_date()),
            "kategori": kategori,
            **({"subCategory": resolved_subcat} if resolved_subcat else {}),
            "catatan": to_str(pick(campaign_raw, "catatan", "note"), ""),
            "videos": videos,
            **({"relevantContentIds": relevant_ids} if relevant_ids else {}),
        }

        custom_pv = item.get("customProductView") if isinstance(item.get("customProductView"), dict) else None
        if not custom_pv and (title_hint or item.get("images") or shop_live.get("image") or item.get("seller")):
            raw_imgs = item.get("images") if isinstance(item.get("images"), list) else []
            imgs = [str(u).strip() for u in raw_imgs if isinstance(u, str) and u.strip()]
            if not imgs and shop_live.get("image"):
                imgs = [str(shop_live["image"])]
            custom_pv = {
                "productId": product_id,
                "title": title_hint or f"Produk TikTok Shop {product_id}",
                "descriptionText": to_str(pick(item, "descriptionText", "description"), campaign["analisis"]),
                "images": imgs,
                "thumbnails": imgs,
                "categories": [campaign["kategori"]],
                "price": {
                    "realPrice": f"Rp{harga:,}".replace(",", ".") if harga > 0 else "Rp0",
                    "currency": "IDR",
                },
                "soldCount": campaign["total_sales"],
            }

        entry: Dict[str, Any] = {
            "product_id": product_id,
            "campaign": campaign,
            "updatedAt": now_iso(),
        }
        if custom_pv:
            entry["customProductView"] = custom_pv
        if isinstance(item.get("_extra"), dict) and item["_extra"]:
            entry["extra"] = item["_extra"]
        out.append(entry)

    return out, errors, {
        "total": len(out),
        "enriched": shop_verified_count,
        "tiktokVerified": 0,
        "shopVerified": shop_verified_count,
        "autoCategorized": auto_cat_count,
        "detectedCategories": cat_counts,
        "warnings": [],
    }
