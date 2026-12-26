import json
import unittest
from pathlib import Path
import sys

sys.path.insert(0, str(Path(__file__).resolve().parent))
import sync_validator  # noqa: E402


class TestSyncValidator(unittest.TestCase):
    def test_content_normalization_and_auto_categorization(self):
        raw = json.dumps([
            {
                "id": "7450000000999",
                "caption": "Review serum niacinamide viral untuk kulit jerawat glowing",
                "creatorHandle": "nadia.id",
                "views": "1.8M",
                "likes": "120rb",
                "komentar": 450,
                "shares": 300,
                "terjual": "1,2jt",
                "estimatedGmv": "Rp22.500.000",
                "productId": "https://shop-id.tokopedia.com/pdp/product/1738327764336346660",
            }
        ])
        res = sync_validator.validate_section("content", raw)
        self.assertTrue(res["ok"])
        self.assertEqual(len(res["items"]), 1)
        item = res["items"][0]
        self.assertEqual(item["creatorHandle"], "@nadia.id")
        self.assertEqual(item["views"], 1800000)
        self.assertEqual(item["likes"], 120000)
        self.assertEqual(item["comments"], 450)
        self.assertEqual(item["sales"], 1200000)
        self.assertEqual(item["estimatedGmv"], 22500000)
        self.assertEqual(item["productId"], "1738327764336346660")
        self.assertEqual(item["category"], "Beauty & Personal Care")
        self.assertTrue(item["autoCategorized"])

    def test_polymorphic_compact_paste_and_ndjson(self):
        compact_content = "\n".join([
            "https://www.tiktok.com/@reza.tech/video/7450000000001 | sales: 850 | caption: Unboxing TWS ANC Bluetooth 5.4 mic bening",
            "https://www.tiktok.com/@aulia.hijab/video/7450000000002 | sales: 1200 | caption: Tutorial hijab voal pashmina kondangan",
        ])
        res = sync_validator.validate_section("content", compact_content)
        self.assertTrue(res["ok"])
        self.assertEqual(len(res["items"]), 2)
        self.assertEqual(res["items"][0]["id"], "7450000000001")
        self.assertEqual(res["items"][0]["category"], "Phones & Electronics")
        self.assertEqual(res["items"][0]["sales"], 850)
        self.assertEqual(res["items"][1]["category"], "Muslim Fashion")

        ndjson_kw = '\n'.join([
            '{"keyword": "sunscreen tanpa whitecast", "estimatedVolume": "45K"}',
            '{"keyword": "matras yoga anti slip 10mm", "volume": 12000}',
        ])
        res_kw = sync_validator.validate_section("keywords", ndjson_kw)
        self.assertTrue(res_kw["ok"])
        self.assertEqual(len(res_kw["items"]), 2)
        self.assertEqual(res_kw["items"][0]["estimatedVolume"], 45000)
        self.assertEqual(res_kw["items"][1]["estimatedVolume"], 12000)

    def test_plain_comma_keywords_and_product_auto_cat(self):
        res_kw = sync_validator.validate_section(
            "keywords",
            "sunscreen spf 50, tws bluetooth anc, tumbler tahan dingin"
        )
        self.assertTrue(res_kw["ok"])
        self.assertEqual(len(res_kw["items"]), 3)

        res_prod = sync_validator.validate_section(
            "products",
            "1738327764336346660 | Matcha Uji Latte Premix 250g | 65000 | 10% | 3400"
        )
        self.assertTrue(res_prod["ok"])
        self.assertEqual(res_prod["items"][0]["category"], "Food & Beverages")
        self.assertEqual(res_prod["items"][0]["price"], 65000)
        self.assertEqual(res_prod["items"][0]["commission"], 10.0)
        self.assertEqual(res_prod["items"][0]["unitsSold"], 3400)

    def test_ssrf_url_allowlist_blocks_internal_hosts(self):
        self.assertFalse(sync_validator.is_safe_external_url("http://www.tiktok.com/@a/video/1"))
        self.assertFalse(sync_validator.is_safe_external_url("https://127.0.0.1/admin"))
        self.assertFalse(sync_validator.is_safe_external_url("https://169.254.169.254/latest/meta-data"))
        self.assertFalse(sync_validator.is_safe_external_url("https://evil.example.com/payload"))

    def test_product_view_relevance_normalization(self):
        raw = json.dumps({
            "product_id": "1738327764336346660",
            "harga_idr": "Rp49.340",
            "komisi_persen": 9,
            "total_sales": "44.731",
            "pertumbuhan_persen": "+130.9%",
            "tingkat_keyakinan": "tinggi",
            "relevant_content_ids": ["vid_901", "vid_903"],
            "videos": [
                {"video_id": "7713946925740854549", "sales": 4657, "engagement_rate": None}
            ],
        })
        res = sync_validator.validate_section("product-view", raw)
        self.assertTrue(res["ok"])
        entry = res["items"][0]
        self.assertEqual(entry["product_id"], "1738327764336346660")
        self.assertEqual(entry["campaign"]["harga_idr"], 49340)
        self.assertEqual(entry["campaign"]["total_sales"], 44731)
        self.assertEqual(entry["campaign"]["komisi_idr"], 4441)
        self.assertEqual(entry["campaign"]["relevantContentIds"], ["vid_901", "vid_903"])
        self.assertIsNone(entry["campaign"]["videos"][0]["engagement_rate"])

    def test_empty_input_fails_gracefully(self):
        res = sync_validator.validate_section("keywords", "   ")
        self.assertFalse(res["ok"])
        self.assertGreater(len(res["errors"]), 0)

    def test_uncategorized_returns_review_and_never_fabricates_defaults(self):
        raw = json.dumps([
            {
                "id": "9988776655443322119",
                "name": "Produk Serbaguna Minimalis Unik",
                "price": 0,
                "unitsSold": 15,
            }
        ])
        res = sync_validator.validate_section("products", raw)
        self.assertTrue(res["ok"])
        item = res["items"][0]
        self.assertEqual(item["category"], "Perlu Tinjau")
        self.assertEqual(item["categorySource"], "review")
        self.assertEqual(item["shopName"], "—")
        self.assertEqual(item["price"], 0)
        self.assertIsNone(item["commission"])
        self.assertIsNone(item["views"])
        self.assertIsNone(item["salesGrowth"])

    def test_automotive_and_foreign_currency_and_precision_limits(self):
        auto_res = sync_validator.validate_section(
            "products",
            json.dumps({"id": "1790001122", "name": "Sarung Jok Motor Waterproof Dashcam Mobil"})
        )
        self.assertTrue(auto_res["ok"])
        self.assertEqual(auto_res["items"][0]["category"], "Automotive & Motorcycle")

        usd_res = sync_validator.validate_section(
            "products",
            json.dumps([{"id": "1790002", "name": "Gadget Impor", "price": "$29"}])
        )
        self.assertFalse(usd_res["ok"])

        lossless_int = sync_validator.validate_section(
            "products",
            '[{"id": 1738327764336346660, "name": "Lossless 19 Digit Int"}]'
        )
        self.assertTrue(lossless_int["ok"])
        self.assertEqual(lossless_int["items"][0]["id"], "1738327764336346660")

        sci_float = sync_validator.validate_section(
            "products",
            '[{"id": 1.7383277643363466e+18, "name": "Scientific Float Corrupt"}]'
        )
        self.assertFalse(sci_float["ok"])

        many_rows = [{"keyword": f"keyword uji {i}"} for i in range(1001)]
        over_limit = sync_validator.validate_section("keywords", json.dumps(many_rows))
        self.assertFalse(over_limit["ok"])

    def test_partial_50_video_unquoted_bigint_with_batch_category_and_extra(self):
        products = [
            ("1737796693388133506", 5),
            ("1735769448425096601", 10),
            ("1738372432821454018", 10),
            ("1737346454665725530", 9),
            ("1736854700759549055", 6),
        ]
        lines = []
        idx = 0
        for pid, comm in products:
            for j in range(10):
                vid = f"76985864649379545{idx:02d}"
                sales = 500 + j * 40
                gmv = sales * 115000
                extra_col = f',"custom_tag":"batch-{j}"' if idx == 0 else ""
                lines.append(
                    f'{{"video_id":{vid},"total_sales":{sales},"gmv_idr":{gmv},"product_id":{pid},"commission_pct":{comm}{extra_col}}}'
                )
                idx += 1
        raw = "[" + ",".join(lines) + "]"

        res = sync_validator.validate_section(
            "auto",
            raw,
            batch_category="Beauty",
            batch_subcategory="Serum",
        )
        self.assertTrue(res["ok"], msg=f"Unexpected errors: {res.get('errors')}")
        self.assertEqual(res["detectedSection"], "content")
        self.assertEqual(len(res["items"]), 50)
        first = res["items"][0]
        self.assertEqual(first["id"], "7698586464937954500")
        self.assertEqual(first["productId"], "1737796693388133506")
        self.assertEqual(first["estimatedGmv"], 500 * 115000)
        self.assertEqual(first["commission"], 5.0)
        self.assertEqual(first["category"], "Beauty & Personal Care")
        self.assertEqual(first["subCategory"], "Serum")
        self.assertEqual(first["creatorHandle"], "")
        self.assertEqual(first["validationStatus"], "partial")
        self.assertEqual(first["tiktokUrl"], "https://www.tiktok.com/video/7698586464937954500")
        self.assertEqual(first.get("extra"), {"custom_tag": "batch-0"})
        self.assertIn("warnings", res)

    def test_grouped_json_markdown_and_anomaly_detection(self):
        grouped_raw = json.dumps({
            "1737796693388133506": [
                {"video_id": "7698586464937954581", "total_sales": 936, "gmv_idr": 108440000, "commission_pct": 5},
                {"video_id": "7699412184199187730", "total_sales": 477, "gmv_idr": 55220000, "commission_pct": 8},
                {"video_id": "7699412184199187731", "total_sales": 10, "gmv_idr": 95000000, "commission_pct": 5},
                {"video_id": "7699412184199187732", "total_sales": 0, "gmv_idr": 1200000, "commission_pct": 5},
                {"video_id": "7698586464937954581", "total_sales": 100, "gmv_idr": 11500000, "commission_pct": 5},
            ]
        })
        res_grp = sync_validator.validate_section("auto", grouped_raw, batch_category="Skincare Khusus")
        self.assertTrue(res_grp["ok"])
        self.assertEqual(res_grp["detectedSection"], "content")
        self.assertEqual(res_grp["items"][0]["productId"], "1737796693388133506")
        self.assertEqual(res_grp["items"][0]["category"], "Skincare Khusus")
        warnings_text = "\n".join(res_grp.get("warnings", []))
        self.assertIn("duplikat", warnings_text.lower())
        self.assertIn("komisi berbeda", warnings_text.lower())
        self.assertIn("penjualan bernilai 0", warnings_text.lower())
        self.assertIn("anomali gmv/unit", warnings_text.lower())

        md_raw = "\n".join([
            "| video_id | Terjual | GMV (Rp) | product_id | Komisi % | Catatan Sumber |",
            "|---|---|---|---|---|---|",
            "| 7698586464937954581 | 936 | Rp108.440.000 | 1737796693388133506 | 5% | Batch A |",
        ])
        res_md = sync_validator.validate_section("auto", md_raw, batch_category="Beauty")
        self.assertTrue(res_md["ok"])
        self.assertEqual(res_md["inputFormat"], "markdown")
        self.assertEqual(res_md["items"][0]["sales"], 936)
        self.assertEqual(res_md["items"][0]["estimatedGmv"], 108440000)
        self.assertEqual(res_md["items"][0]["commission"], 5.0)
        self.assertEqual(res_md["items"][0]["extra"], {"Catatan Sumber": "Batch A"})


if __name__ == "__main__":
    unittest.main()


