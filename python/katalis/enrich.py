"""Helper jaringan live yang aman SSRF: verifikasi URL TikTok/TikTok Shop/Tokopedia.

Semua fetch wajib melewati allowlist host + HTTPS + pengecekan IP privat/loopback,
termasuk pada redirect. Kegagalan jaringan tidak pernah melempar exception ke
pemanggil — fungsi fetch selalu mengembalikan hasil parsial (`verified`: False dst.).
"""

from __future__ import annotations

import ipaddress
import json
import re
import socket
import urllib.error
import urllib.parse
import urllib.request
from typing import Any, Dict, Set, Tuple

from katalis.values import extract_product_id, extract_tiktok_video_id, format_duration, to_int, to_str

ALLOWED_TIKTOK_HOSTS: Set[str] = {
    "www.tiktok.com",
    "tiktok.com",
    "m.tiktok.com",
    "vt.tiktok.com",
    "vm.tiktok.com",
}

ALLOWED_SHOP_HOSTS: Set[str] = {
    "shop.tiktok.com",
    "shop-id.tiktok.com",
    "shop-id.tokopedia.com",
    "tokopedia.link",
    "vt.tiktok.com",
    "vm.tiktok.com",
}

ALL_ALLOWED_HOSTS: Set[str] = ALLOWED_TIKTOK_HOSTS | ALLOWED_SHOP_HOSTS


def is_safe_external_url(url: str, allowed_hosts: Set[str] = ALL_ALLOWED_HOSTS) -> bool:
    """True hanya untuk URL https dengan host di allowlist dan seluruh IP resolusinya publik."""
    try:
        parsed = urllib.parse.urlparse(url.strip())
    except ValueError:
        return False
    if parsed.scheme != "https":
        return False
    host = (parsed.hostname or "").lower()
    if not host:
        return False
    if host not in allowed_hosts:
        return False
    try:
        infos = socket.getaddrinfo(host, 443, proto=socket.IPPROTO_TCP)
        for info in infos:
            ip_str = info[4][0]
            ip_obj = ipaddress.ip_address(ip_str)
            if (
                ip_obj.is_private
                or ip_obj.is_loopback
                or ip_obj.is_link_local
                or ip_obj.is_multicast
                or ip_obj.is_reserved
                or ip_obj.is_unspecified
            ):
                return False
    except OSError:
        return False
    return True


class _SafeRedirectHandler(urllib.request.HTTPRedirectHandler):
    """Redirect handler yang menolak tujuan redirect di luar allowlist."""

    def redirect_request(self, req, fp, code, msg, headers, newurl):  # type: ignore[no-untyped-def]
        abs_url = urllib.parse.urljoin(req.full_url, newurl)
        if not is_safe_external_url(abs_url):
            raise urllib.error.URLError("Blocked unsafe redirect host")
        return super().redirect_request(req, fp, code, msg, headers, abs_url)


def _safe_http_get(url: str, timeout: float = 5.0, allowed_hosts: Set[str] = ALL_ALLOWED_HOSTS) -> Tuple[str, str]:
    """GET HTTPS dengan validasi SSRF sebelum & sesudah redirect; batasi body 1.5MB."""
    if not is_safe_external_url(url, allowed_hosts):
        raise ValueError(f"Host URL tidak diizinkan: {url}")
    opener = urllib.request.build_opener(_SafeRedirectHandler)
    req = urllib.request.Request(
        url,
        headers={
            "User-Agent": (
                "Mozilla/5.0 (Windows NT 10.0; Win64; x64) "
                "AppleWebKit/537.36 (KHTML, like Gecko) Chrome/126.0.0.0 Safari/537.36"
            ),
            "Accept-Language": "id-ID,id;q=0.9,en-US;q=0.8",
            "Accept": "text/html,application/json;q=0.9,*/*;q=0.8",
        },
    )
    with opener.open(req, timeout=timeout) as resp:
        final_url = resp.geturl()
        raw = resp.read(1_500_000)
        return final_url, raw.decode("utf-8", errors="replace")


def _extract_meta_content(html: str, prop: str) -> str:
    """Ambil isi atribut content dari tag <meta> og:* (urutan atribut apa pun)."""
    m = re.search(
        rf'<meta[^>]+(?:property|name)=["\']{re.escape(prop)}["\'][^>]+content=["\']([^"\']+)["\']',
        html,
        flags=re.IGNORECASE,
    )
    if m:
        return m.group(1).strip()
    m2 = re.search(
        rf'<meta[^>]+content=["\']([^"\']+)["\'][^>]+(?:property|name)=["\']{re.escape(prop)}["\']',
        html,
        flags=re.IGNORECASE,
    )
    return m2.group(1).strip() if m2 else ""


def fetch_live_tiktok_video(video_url: str, timeout: float = 5.0) -> Dict[str, Any]:
    """Validasi & ambil metadata publik video TikTok dengan aman.

    Langkah: (1) resolve shortlink vt/vm dengan aman, (2) oEmbed resmi TikTok untuk
    caption/kreator/thumbnail, (3) parse HTML halaman (__UNIVERSAL_DATA_FOR_REHYDRATION__
    / SIGI_STATE) untuk views, likes, comments, shares, durasi, dan product_id Shop.
    Kegagalan apa pun hanya mengurangi data hasil, tidak melempar exception.
    """
    result: Dict[str, Any] = {
        "verified": False,
        "resolvedUrl": video_url,
    }
    if not is_safe_external_url(video_url, ALLOWED_TIKTOK_HOSTS):
        return result

    resolved_url = video_url
    # Langkah 1: resolve shortlink vt/vm dengan aman
    parsed = urllib.parse.urlparse(video_url)
    if (parsed.hostname or "").lower() in ("vt.tiktok.com", "vm.tiktok.com"):
        try:
            final_url, _ = _safe_http_get(video_url, timeout=timeout, allowed_hosts=ALLOWED_TIKTOK_HOSTS)
            if final_url:
                resolved_url = final_url.split("?")[0]
                result["resolvedUrl"] = resolved_url
        except Exception:
            pass

    vid_id = extract_tiktok_video_id(resolved_url)
    if vid_id:
        result["videoId"] = vid_id

    # Langkah 2: oEmbed TikTok (caption + author + thumbnail publik yang andal)
    try:
        oembed_url = "https://www.tiktok.com/oembed?url=" + urllib.parse.quote(resolved_url, safe="")
        _, oembed_raw = _safe_http_get(oembed_url, timeout=timeout, allowed_hosts={"www.tiktok.com"})
        oembed_data = json.loads(oembed_raw)
        if isinstance(oembed_data, dict):
            if oembed_data.get("title"):
                result["caption"] = to_str(oembed_data["title"])
            if oembed_data.get("author_unique_id"):
                result["creatorHandle"] = f"@{to_str(oembed_data['author_unique_id']).lstrip('@')}"
            elif oembed_data.get("author_name"):
                result["creatorHandle"] = f"@{re.sub(r'[^a-zA-Z0-9._]', '', to_str(oembed_data['author_name']))}"
            if oembed_data.get("thumbnail_url"):
                result["image"] = to_str(oembed_data["thumbnail_url"])
            result["verified"] = True
    except Exception:
        pass

    # Langkah 3: metadata HTML halaman TikTok (views / likes / comments / shares / anchor Shop)
    try:
        final_url, html = _safe_http_get(resolved_url, timeout=timeout, allowed_hosts=ALLOWED_TIKTOK_HOSTS)
        if final_url and "/video/" in final_url:
            result["resolvedUrl"] = final_url.split("?")[0]
            result["videoId"] = extract_tiktok_video_id(result["resolvedUrl"]) or result.get("videoId")

        og_img = _extract_meta_content(html, "og:image")
        og_desc = _extract_meta_content(html, "og:description")
        if og_img and not result.get("image"):
            result["image"] = og_img
        if og_desc and not result.get("caption"):
            result["caption"] = og_desc

        rehydration_match = re.search(
            r'<script[^>]+id=["\']__UNIVERSAL_DATA_FOR_REHYDRATION__["\'][^>]*>(.*?)</script>',
            html,
            flags=re.DOTALL | re.IGNORECASE,
        )
        if rehydration_match:
            data = json.loads(rehydration_match.group(1))
            default_scope = data.get("__DEFAULT_SCOPE__", {}) if isinstance(data, dict) else {}
            video_detail = default_scope.get("webapp.video-detail", {})
            item_info = video_detail.get("itemInfo", {}).get("itemStruct", {})
            if isinstance(item_info, dict) and item_info:
                result["verified"] = True
                if item_info.get("desc") and not result.get("caption"):
                    result["caption"] = to_str(item_info.get("desc"))
                author = item_info.get("author", {})
                if isinstance(author, dict) and author.get("uniqueId") and not result.get("creatorHandle"):
                    result["creatorHandle"] = f"@{to_str(author['uniqueId']).lstrip('@')}"
                video_obj = item_info.get("video", {})
                if isinstance(video_obj, dict):
                    dur = to_int(video_obj.get("duration"), 0) or 0
                    if dur > 0:
                        result["durationSeconds"] = dur
                        result["duration"] = format_duration(dur)
                    cover = to_str(video_obj.get("cover") or video_obj.get("originCover") or video_obj.get("dynamicCover"))
                    if cover and not result.get("image"):
                        result["image"] = cover
                stats = item_info.get("stats", {})
                if isinstance(stats, dict):
                    for k_src, k_dst in (
                        ("playCount", "views"),
                        ("diggCount", "likes"),
                        ("commentCount", "comments"),
                        ("shareCount", "shares"),
                    ):
                        val = to_int(stats.get(k_src), None)
                        if val is not None and val >= 0:
                            result[k_dst] = val
                anchors = item_info.get("anchors") or []
                if isinstance(anchors, list):
                    for anc in anchors:
                        if not isinstance(anc, dict):
                            continue
                        anc_pid = extract_product_id(anc.get("id") or anc.get("extra") or anc.get("keyword"))
                        if anc_pid:
                            result["productId"] = anc_pid
                            break
    except Exception:
        pass

    return result


def fetch_live_shop_product(product_id: str, timeout: float = 5.0) -> Dict[str, Any]:
    """Verifikasi aman Product ID TikTok Shop / Tokopedia via shop-id.tokopedia.com."""
    out: Dict[str, Any] = {"shopVerified": False}
    if not re.fullmatch(r"\d{8,24}", product_id):
        return out
    url = f"https://shop-id.tokopedia.com/pdp/product/{product_id}"
    try:
        _, html = _safe_http_get(url, timeout=timeout, allowed_hosts=ALLOWED_SHOP_HOSTS)
        if not html or "security check" in html.lower() or "captcha" in html.lower():
            return out
        og_title = _extract_meta_content(html, "og:title")
        og_image = _extract_meta_content(html, "og:image")
        if og_title:
            out["title"] = og_title
            out["shopVerified"] = True
        if og_image:
            out["image"] = og_image
            out["shopVerified"] = True
    except Exception:
        pass
    return out
