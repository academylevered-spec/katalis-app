"""Unit test fungsi-fungsi hasil restrukturisasi paket `python/katalis` (R5).

Melengkapi scripts/test_sync_validator.py (test kontrak tingkat CLI). Konsisten
dengan `python3 -m unittest discover -s scripts -p 'test_*.py'`.
"""

import json
import subprocess
import sys
import unittest
from pathlib import Path

_PY_ROOT = Path(__file__).resolve().parent.parent / "python"
if str(_PY_ROOT) not in sys.path:
    sys.path.insert(0, str(_PY_ROOT))

from katalis import categories, enrich, schema_infer, sync, values  # noqa: E402


class TestValues(unittest.TestCase):
    """Primitif koersi & validasi nilai (katalis.values)."""

    def test_parse_number_strict_compact_and_currency(self):
        self.assertEqual(values.parse_number_strict("1,2jt"), 1_200_000.0)
        self.assertEqual(values.parse_number_strict("120rb"), 120_000.0)
        self.assertEqual(values.parse_number_strict("45K"), 45_000.0)
        self.assertEqual(values.parse_number_strict("Rp22.500.000"), 22_500_000.0)
        self.assertEqual(values.parse_number_strict("Rp49.340"), 49_340.0)
        self.assertEqual(values.parse_number_strict("+130.9%"), 130.9)
        self.assertIsNone(values.parse_number_strict("n/a"))
        self.assertIsNone(values.parse_number_strict(""))

    def test_parse_number_strict_rejects_foreign_currency_and_bool(self):
        with self.assertRaises(values.NumberParseError):
            values.parse_number_strict("$29")
        with self.assertRaises(values.NumberParseError):
            values.parse_number_strict(True)
        with self.assertRaises(values.NumberParseError):
            values.parse_number_strict("-5")
        self.assertEqual(values.parse_number_strict("-5", allow_negative=True), -5.0)

    def test_extract_product_id_variants(self):
        self.assertEqual(values.extract_product_id("1738327764336346660"), "1738327764336346660")
        self.assertEqual(
            values.extract_product_id("https://shop-id.tokopedia.com/pdp/product/1738327764336346660"),
            "1738327764336346660",
        )
        self.assertEqual(values.extract_product_id("product_id=1738327764"), "1738327764")
        self.assertEqual(values.extract_product_id("tidak ada angka panjang"), "")

    def test_extract_tiktok_video_id_variants(self):
        self.assertEqual(values.extract_tiktok_video_id("https://www.tiktok.com/@a/video/7450000000001"), "7450000000001")
        self.assertEqual(values.extract_tiktok_video_id("https://vt.tiktok.com/x?item_id=7450000000001"), "7450000000001")
        self.assertEqual(values.extract_tiktok_video_id("7450000000001234"), "7450000000001234")
        self.assertEqual(values.extract_tiktok_video_id("12"), "")

    def test_duration_and_slug_helpers(self):
        self.assertEqual(values.parse_duration_seconds("01:30"), 90)
        self.assertEqual(values.parse_duration_seconds("bukan durasi"), 30)
        self.assertEqual(values.format_duration(90), "01:30")
        self.assertEqual(values.format_duration(1), "00:01")
        self.assertEqual(values.slug_id("vid", 2, "@reza.tech!"), "vid_reza_tech_3")
        self.assertEqual(values.slug_id("vid", 0, ""), "vid_item_1_1")


class TestCategories(unittest.TestCase):
    """Taksonomi + resolver kategori (katalis.categories)."""

    def test_taxonomy_tree_shape(self):
        tree = categories.build_category_tree()
        self.assertEqual(len(tree), 28)
        self.assertEqual(tree, categories.TIKTOK_SHOP_ID_SEED_TREE)
        for node in tree:
            self.assertTrue(node["id"].startswith("cat_"))
            for sub in node["subcategories"]:
                self.assertTrue(sub["id"].startswith(f"sub_{node['slug']}_"))

    def test_damerau_levenshtein(self):
        self.assertEqual(categories.damerau_levenshtein("", ""), 0)
        self.assertEqual(categories.damerau_levenshtein("kitten", "sitting"), 3)
        self.assertEqual(categories.damerau_levenshtein("hijba", "hijab"), 1)  # transposisi

    def test_sanitize_category_label_truncates(self):
        self.assertEqual(categories.sanitize_category_label("  Beauty\x1b & <Care>  "), "Beauty & Care")
        self.assertEqual(len(categories.sanitize_category_label("x" * 200)), categories.MAX_CATEGORY_NAME_LENGTH)

    def test_resolve_category_in_tree_exact_alias_and_lifting(self):
        exact = categories.resolve_category_in_tree("Beauty & Personal Care", "Skincare")
        self.assertTrue(exact["matched"])
        self.assertEqual(exact["matchedBy"], "exact")
        self.assertEqual(exact["visualKey"], "video_serum")

        alias = categories.resolve_category_in_tree("skincare")
        self.assertTrue(alias["matched"])
        self.assertEqual(alias["category"], "Beauty & Personal Care")
        self.assertEqual(alias["matchedBy"], "alias")

        # Label yang ternyata nama subkategori global diangkat ke parent-nya
        lifted = categories.resolve_category_in_tree("Dresses")
        self.assertTrue(lifted["matched"])
        self.assertEqual(lifted["category"], "Womenswear & Underwear")
        self.assertEqual(lifted["subCategory"], "Women's Dresses")

        unknown = categories.resolve_category_in_tree("Label Misterius Baru")
        self.assertFalse(unknown["matched"])
        self.assertEqual(unknown["matchedBy"], "new")

    def test_auto_categorize_v2_priorities_and_ambiguity(self):
        rule = categories.auto_categorize_v2("Review serum niacinamide sunscreen spf 50")
        self.assertEqual(rule["category"], "Beauty & Personal Care")
        self.assertTrue(rule["autoCategorized"])
        self.assertEqual(rule["categorySource"], "rule")

        explicit = categories.auto_categorize_v2("apapun", explicit_category="Beauty & Skincare")
        self.assertEqual(explicit["category"], "Beauty & Personal Care")
        self.assertEqual(explicit["categorySource"], "alias")

        batch = categories.auto_categorize_v2("apapun", batch_category="Muslim Fashion")
        self.assertEqual(batch["category"], "Muslim Fashion")
        self.assertEqual(batch["categorySource"], "manual")

        review = categories.auto_categorize_v2("fashion")
        self.assertEqual(review["category"], categories.REVIEW_CATEGORY_LABEL)
        self.assertEqual(review["categorySource"], "review")

        ambiguous = categories.auto_categorize_v2("serum hijab")
        self.assertEqual(ambiguous["category"], categories.REVIEW_CATEGORY_LABEL)

    def test_map_legacy_category(self):
        res = categories.map_legacy_category("beauty & skincare", "sunscreen")
        self.assertTrue(res["migrated"])
        self.assertEqual(res["category"], "Beauty & Personal Care")
        self.assertEqual(res["subCategory"], "Skincare")
        review = categories.map_legacy_category("other")
        self.assertEqual(review["category"], categories.REVIEW_CATEGORY_LABEL)


class TestSchemaInfer(unittest.TestCase):
    """Flattener & column mapper (katalis.schema_infer)."""

    def test_parse_json_lossless_bigint(self):
        data = schema_infer.parse_json_lossless('{"id": 1738327764336346660, "small": 42}')
        self.assertEqual(data["id"], "1738327764336346660")
        self.assertEqual(data["small"], 42)

    def test_infer_and_flatten_grouped_json(self):
        res = schema_infer.infer_and_flatten(json.dumps({
            "1737796693388133506": [{"video_id": "7698586464937954581", "total_sales": 936}],
        }))
        self.assertTrue(res["ok"])
        self.assertEqual(res["inputFormat"], "json")
        self.assertEqual(res["rows"][0]["productId"], "1737796693388133506")

    def test_map_and_infer_rows_preserves_unmapped_in_extra(self):
        rows = [{"video_id": "7450000000001", "Terjual": "12", "Catatan Ajaib": "zz"}]
        mapped, report = schema_infer.map_and_infer_rows(rows)
        self.assertEqual(mapped[0]["id"], "7450000000001")
        self.assertEqual(mapped[0]["sales"], "12")
        self.assertEqual(mapped[0]["_extra"], {"Catatan Ajaib": "zz"})
        methods = {r["sourceColumn"]: r for r in report}
        self.assertEqual(methods["video_id"]["targetField"], "id")

    def test_detect_section_product_view(self):
        rows, report = schema_infer.map_and_infer_rows([
            {"harga_idr": "5000", "analisis": "kuat", "relevant_content_ids": ["a"]},
        ])
        self.assertEqual(schema_infer.detect_section(rows, report), "product-view")


class TestSyncEngine(unittest.TestCase):
    """Engine sinkron (katalis.sync) — parser teks & orkestrasi."""

    def test_split_quick_fields_priority(self):
        self.assertEqual(sync.split_quick_fields("a | b,c"), ["a", "b,c"])
        self.assertEqual(sync.split_quick_fields("a\tb"), ["a", "b"])
        self.assertEqual(sync.split_quick_fields("a,b"), ["a", "b"])
        self.assertEqual(sync.split_quick_fields('{"a": 1, "b": 2}'), ['{"a": 1, "b": 2}'])

    def test_parse_text_rows_content_and_keywords(self):
        rows = sync.parse_text_rows("content", "https://www.tiktok.com/@a/video/7450000000001 | sales: 850")
        self.assertEqual(rows[0]["tiktokUrl"], "https://www.tiktok.com/@a/video/7450000000001")
        self.assertEqual(rows[0]["sales"], "850")
        kw = sync.parse_text_rows("keywords", "sunscreen spf 50, tws bluetooth anc")
        self.assertEqual(kw, [{"keyword": "sunscreen spf 50"}, {"keyword": "tws bluetooth anc"}])

    def test_extract_items_with_schema_unknown_format(self):
        items, errs, meta = sync.extract_items_with_schema("content", "### tidak valid ###")
        self.assertEqual(items, [])
        self.assertEqual(meta["inputFormat"], "unknown")
        self.assertTrue(errs[0].startswith("Format input tidak dikenali"))

    def test_validate_section_row_limit(self):
        res = sync.validate_section("keywords", json.dumps([{"keyword": f"kw {i}"} for i in range(1001)]))
        self.assertFalse(res["ok"])
        self.assertIn("batas maksimal", res["errors"][0])
        self.assertEqual(res["engine"], "python")

    def test_validate_section_unknown_section(self):
        res = sync.validate_section("section-hantu", json.dumps([{"id": "7450000000999"}]))
        self.assertFalse(res["ok"])
        self.assertEqual(res["errors"], ["Section tidak dikenal: section-hantu"])

    def test_validate_section_auto_content(self):
        res = sync.validate_section(
            "auto",
            json.dumps([{"video_id": "7450000000001", "caption": "Serum glowing", "total_sales": 5}]),
        )
        self.assertTrue(res["ok"])
        self.assertEqual(res["detectedSection"], "content")
        self.assertEqual(res["items"][0]["id"], "7450000000001")


class TestEnrichGuards(unittest.TestCase):
    """Guard SSRF (katalis.enrich) — tanpa jaringan eksternal."""

    def test_is_safe_external_url_blocks_unsafe(self):
        self.assertFalse(enrich.is_safe_external_url("http://www.tiktok.com/@a/video/1"))  # bukan https
        self.assertFalse(enrich.is_safe_external_url("https://127.0.0.1/admin"))  # host tidak di allowlist
        self.assertFalse(enrich.is_safe_external_url("https://169.254.169.254/meta"))  # host tidak di allowlist
        self.assertFalse(enrich.is_safe_external_url("https://evil.example.com/payload"))
        self.assertFalse(enrich.is_safe_external_url("bukan url"))

    def test_fetch_shop_product_rejects_bad_id(self):
        self.assertEqual(enrich.fetch_live_shop_product("bukan-angka"), {"shopVerified": False})


class TestCliContract(unittest.TestCase):
    """Kontrak CLI via subprocess — identik dengan pemanggilan lib/python-sync.ts."""

    def test_cli_products_exit_zero_json(self):
        proc = subprocess.run(
            ["python3", str(Path(__file__).resolve().parent / "sync_validator.py"), "products"],
            input=json.dumps({"id": "1798000000000", "name": "Serum niacinamide sunscreen spf 50"}),
            capture_output=True,
            text=True,
            timeout=30,
        )
        self.assertEqual(proc.returncode, 0)
        data = json.loads(proc.stdout)
        self.assertTrue(data["ok"])
        self.assertEqual(data["engine"], "python")
        self.assertEqual(data["items"][0]["category"], "Beauty & Personal Care")
        self.assertEqual(data["items"][0]["id"], "1798000000000")

    def test_cli_missing_section_argument_exits_one(self):
        proc = subprocess.run(
            ["python3", str(Path(__file__).resolve().parent / "sync_validator.py")],
            input="",
            capture_output=True,
            text=True,
            timeout=30,
        )
        self.assertEqual(proc.returncode, 1)
        self.assertEqual(json.loads(proc.stdout)["errors"], ["Missing section argument"])

    def test_cli_flag_style_category_and_subcategory(self):
        proc = subprocess.run(
            ["python3", str(Path(__file__).resolve().parent / "sync_validator.py"),
             "content", "--category=Beauty", "--subcategory", "Serum"],
            input=json.dumps([{"video_id": "7450000000999", "caption": "apa saja"}]),
            capture_output=True,
            text=True,
            timeout=30,
        )
        self.assertEqual(proc.returncode, 0)
        data = json.loads(proc.stdout)
        self.assertEqual(data["items"][0]["category"], "Beauty & Personal Care")
        self.assertEqual(data["items"][0]["subCategory"], "Serum")
        self.assertEqual(data["items"][0]["categorySource"], "manual")


if __name__ == "__main__":
    unittest.main()
