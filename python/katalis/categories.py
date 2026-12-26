"""Taksonomi 28 kategori resmi TikTok Shop Indonesia (nama kanonik Inggris),
alias Indonesia, fuzzy matching (Damerau-Levenshtein <= 2), migrasi kategori lama,
dan rule auto-kategori berbasis kata kunci.

Modul ini memisahkan DATA (taksonomi, alias, rule) dari FUNGSI murni (resolver),
dan harus setara (parity) dengan lib/categories.ts.
"""

from __future__ import annotations

import re
import unicodedata
from typing import Any, Dict, List, Optional, Tuple

MAX_CATEGORY_NAME_LENGTH = 60
REVIEW_CATEGORY_LABEL = "Perlu Tinjau"

# (name, aliases, visual_key, [(sub_name, sub_aliases)])
TAXONOMY: List[Tuple[str, List[str], str, List[Tuple[str, List[str]]]]] = [
    (
        "Womenswear & Underwear",
        ["womenswear", "women's wear", "pakaian wanita", "busana wanita", "fashion wanita", "wanita"],
        "video_hijab",
        [
            ("Women's Underwear", ["underwear", "pakaian dalam", "lingerie", "bra", "panties"]),
            ("Women's Suits & Sets", ["suits", "sets", "setelan wanita", "co-ord"]),
            ("Women's Dresses", ["dress", "dresses", "gaun", "maxi dress"]),
            ("Women's Tops", ["tops", "atasan", "blouse", "kaos", "t-shirt", "crop top"]),
            ("Women's Sleepwear & Loungewear", ["sleepwear", "loungewear", "piama", "pajamas"]),
            ("Women's Bottoms", ["bottoms", "celana", "rok", "pants", "skirt"]),
            ("Women's Special Clothing", ["special clothing", "busana khusus", "kebaya"]),
        ],
    ),
    (
        "Phones & Electronics",
        ["electronics", "elektronik", "gadget", "hp", "handphone", "ponsel", "phone", "mobile"],
        "earbuds_case",
        [
            ("Mobile Phone Accessories", ["aksesoris hp", "casing", "case hp", "charger", "powerbank"]),
            ("Audio & Video", ["audio", "speaker", "earbuds", "tws", "headset"]),
            ("Smart & Wearable Devices", ["smartwatch", "wearable", "smart watch", "jam pintar"]),
            ("Cameras & Photography", ["camera", "kamera", "photography"]),
            ("Universal Accessories", ["universal accessories", "aksesoris universal"]),
            ("Gaming & Consoles", ["gaming", "console", "konsol", "joystick"]),
            ("Phones & Tablets", ["smartphone", "tablet", "iphone", "android"]),
            ("Tablet & Computer Accessories", ["tablet accessories", "aksesoris tablet"]),
            ("Refurbished Electronics", ["refurbished", "elektronik refurbished"]),
            ("Education Devices", ["education devices", "perangkat edukasi"]),
        ],
    ),
    (
        "Fashion Accessories",
        ["fashion accessories", "aksesoris fashion", "aksesoris"],
        "video_linen",
        [
            ("Eyewear", ["kacamata", "glasses", "sunglasses"]),
            ("Hair Accessories", ["aksesoris rambut", "hairpin", "bandana"]),
            ("Costume Jewelry & Accessories", ["costume jewelry", "perhiasan fashion"]),
            ("Hair Extensions & Wigs", ["hair extension", "wig", "sambungan rambut"]),
            ("Clothes Accessories", ["clothes accessories", "aksesoris pakaian"]),
            ("Fashion Watches & Accessories", ["watches", "jam tangan", "watch"]),
            ("Dressmaking Fabrics", ["fabrics", "kain", "bahan dress"]),
            ("Wedding Accessories", ["wedding", "pernikahan", "aksesoris pengantin"]),
        ],
    ),
    (
        "Menswear & Underwear",
        ["menswear", "men's wear", "pakaian pria", "busana pria", "fashion pria", "pria"],
        "video_linen",
        [
            ("Men's Tops", ["kaos pria", "kemeja", "shirt", "polo", "atasan pria"]),
            ("Men's Bottoms", ["celana pria", "pants", "shorts"]),
            ("Men's Suits & Sets", ["jas", "suit", "setelan pria"]),
            ("Men's Underwear & Socks", ["underwear", "pakaian dalam", "kaus kaki", "socks"]),
            ("Men's Sleepwear & Loungewear", ["sleepwear", "piama", "pajamas"]),
            ("Men's Special Occasion Clothing", ["special occasion", "busana formal pria"]),
        ],
    ),
    (
        "Home Supplies",
        ["home & living", "home and living", "home", "perlengkapan rumah", "peralatan rumah tangga", "rumah tangga"],
        "air_purifier",
        [
            ("Home Care Supplies", ["home care", "pembersih", "cleaning", "detergent"]),
            ("Bathroom Supplies", ["bathroom", "kamar mandi", "perlengkapan mandi"]),
            ("Home Organizers", ["organizer", "rak", "storage", "penyimpanan"]),
            ("Home Decor", ["home decor", "dekorasi rumah", "dekorasi", "ornamen"]),
            ("Festive & Party Supplies", ["party", "festival", "perayaan", "dekorasi pesta"]),
            ("Laundry Tools & Accessories", ["laundry", "pakaian", "setrika", "cucian"]),
            ("Miscellaneous Home", ["misc home", "lainnya rumah"]),
        ],
    ),
    (
        "Beauty & Personal Care",
        ["beauty", "beauty & skincare", "beauty and skincare", "kecantikan", "skincare", "kosmetik", "makeup"],
        "video_serum",
        [
            ("Hand & Foot Care", ["hand care", "foot care", "perawatan tangan", "perawatan kaki"]),
            ("Eye & Ear Care", ["eye care", "ear care", "perawatan mata"]),
            ("Personal Care Appliances", ["personal care", "alat perawatan"]),
            ("Makeup", ["make up", "kosmetik", "foundation", "lipstick"]),
            ("Skincare", ["skin care", "perawatan kulit", "perawatan wajah", "face care"]),
            ("Haircare & Styling", ["haircare", "hair care", "perawatan rambut", "shampoo"]),
            ("Nasal & Oral Care", ["oral care", "perawatan gigi", "nasal"]),
            ("Bath & Body Care", ["bath & body", "body care", "perawatan tubuh"]),
            ("Fragrance", ["parfum", "perfume", "fragrance"]),
            ("Special Personal Care", ["special care", "perawatan khusus"]),
            ("Men's Care", ["men care", "perawatan pria"]),
            ("Feminine Care", ["feminine", "pembalut", "perawatan wanita"]),
        ],
    ),
    (
        "Shoes",
        ["sepatu", "footwear", "alas kaki", "sandal"],
        "video_linen",
        [
            ("Shoe Accessories", ["aksesoris sepatu", "shoe care"]),
            ("Women's Shoes", ["sepatu wanita", "heels", "flat shoes", "sneakers wanita"]),
            ("Men's Shoes", ["sepatu pria", "boots", "formal shoes"]),
        ],
    ),
    (
        "Sports & Outdoor",
        ["sports", "olahraga", "outdoor", "sports and outdoor"],
        "video_yoga",
        [
            ("Sports & Outdoor Accessories", ["sports accessories", "aksesoris olahraga"]),
            ("Sport & Outdoor Clothing", ["sport clothing", "baju olahraga", "sportswear"]),
            ("Fitness", ["gym", "fitness", "yoga", "olahraga"]),
            ("Swimwear, Surfwear & Wetsuits", ["swimwear", "baju renang", "surfing"]),
            ("Sports Footwear", ["sepatu olahraga", "running shoes"]),
            ("Camping & Hiking", ["camping", "hiking", "tenda", "gunung"]),
            ("Ball Sports", ["bola", "football", "basketball", "volley"]),
            ("Water Sports", ["water sports", "renang", "selam"]),
            ("Leisure & Outdoor Recreation Equipment", ["leisure", "recreation"]),
            ("Winter Sports", ["winter sports", "ski"]),
            ("Fan Shop", ["fan shop", "merchandise"]),
            ("Lawn Games", ["lawn games", "permainan halaman"]),
        ],
    ),
    (
        "Luggage & Bags",
        ["bags", "tas", "luggage", "koper"],
        "video_hijab",
        [
            ("Women's Bags", ["tas wanita", "handbag", "tote bag", "sling bag"]),
            ("Men's Bags", ["tas pria", "backpack pria"]),
            ("Functional Bags", ["functional bag", "tas fungsional"]),
            ("Luggage & Travel Bags", ["koper", "travel bag", "tas travel"]),
            ("Bag Accessories", ["aksesoris tas", "bag accessories"]),
        ],
    ),
    (
        "Toys & Hobbies",
        ["toys", "mainan", "hobi", "toys and hobbies"],
        "video_baby",
        [
            ("Classic & Novelty Toys", ["classic toys", "mainan klasik", "novelty"]),
            ("Dolls & Stuffed Toys", ["boneka", "doll", "stuffed toys", "plush"]),
            ("Games & Puzzles", ["puzzle", "board game", "games", "lego"]),
            ("Sports & Outdoor Play", ["outdoor play", "permainan luar ruang"]),
            ("Educational Toys", ["educational", "mainan edukasi"]),
            ("DIY", ["diy", "kerajinan", "craft"]),
            ("Electric & Remote Control Toys", ["remote control", "RC", "mainan remot"]),
            ("Musical Instruments & Accessories", ["musik", "instrument", "alat musik"]),
        ],
    ),
    (
        "Automotive & Motorcycle",
        ["automotive", "otomotif", "mobil", "motor"],
        "earbuds_case",
        [
            ("Car Interior Accessories", ["interior mobil", "aksesoris mobil"]),
            ("Car Washing & Maintenance", ["car wash", "cuci mobil", "perawatan mobil"]),
            ("Car Repair Tools", ["car repair", "alat perbaikan mobil"]),
            ("Car Electronics", ["car electronics", "elektronik mobil"]),
            ("Car Lights", ["lampu mobil", "car lights"]),
            ("Car Exterior Accessories", ["eksterior mobil", "aksesoris luar"]),
            ("Motorcycle Accessories", ["aksesoris motor", "helm", "motorcycle"]),
            ("Quads, Motorhomes & Boats", ["boat", "motorhome", "quad"]),
            ("Auto Replacement Parts", ["spare part", "replacement parts"]),
            ("Motorcycle Parts", ["spare part motor", "motorcycle parts"]),
        ],
    ),
    (
        "Kids' Fashion",
        ["kids fashion", "fashion anak", "pakaian anak", "anak"],
        "video_baby",
        [
            ("Girls' Footwear", ["sepatu anak perempuan", "girls shoes"]),
            ("Boys' Footwear", ["sepatu anak laki-laki", "boys shoes"]),
            ("Girls' Clothes", ["baju anak perempuan", "girls clothes", "dress anak"]),
            ("Kids' Fashion Accessories", ["aksesoris anak", "kids accessories"]),
            ("Boys' Clothes", ["baju anak laki-laki", "boys clothes"]),
        ],
    ),
    (
        "Kitchenware",
        ["kitchenware", "peralatan dapur", "dapur", "kitchen"],
        "tumbler",
        [
            ("Drinkware", ["tumbler", "botol minum", "gelas", "bottle"]),
            ("Kitchen Utensils & Gadgets", ["utensils", "alat dapur", "gadgets"]),
            ("Bakeware", ["bakeware", "alat panggang", "loaf"]),
            ("Kitchen Knives", ["knife", "pisau"]),
            ("Cookware", ["panci", "wajan", "cookware", "pan"]),
            ("Bar & Wine Utensils", ["bar", "wine", "wine utensils"]),
            ("Cutlery & Tableware", ["cutlery", "sendok", "tableware"]),
            ("Barbecue", ["bbq", "barbecue", "panggangan"]),
            ("Tea & Coffeeware", ["tea", "coffee", "teh", "kopi"]),
        ],
    ),
    (
        "Computers & Office Equipment",
        ["computers", "komputer", "office", "kantor", "laptop"],
        "earbuds_case",
        [
            ("Office Stationery & Supplies", ["stationery", "alat tulis", "pulpen"]),
            ("Data Storage & Software", ["storage", "flashdisk", "software"]),
            ("Computer Accessories", ["aksesoris komputer", "keyboard", "mouse"]),
            ("Office Equipment", ["office equipment", "peralatan kantor", "printer"]),
            ("Desktop & Laptop Components", ["components", "ram", "ssd"]),
            ("Network Components", ["network", "router", "jaringan"]),
            ("Desktop Computers, Laptops & Tablets", ["desktop", "laptop", "notebook"]),
        ],
    ),
    (
        "Baby & Maternity",
        ["mother & baby", "mother and baby", "ibu & bayi", "ibu dan bayi", "bayi", "maternity"],
        "video_baby",
        [
            ("Baby Care & Health", ["baby care", "perawatan bayi", "minyak telon"]),
            ("Baby Clothing & Shoes", ["baju bayi", "baby clothing", "popok"]),
            ("Baby Furniture", ["baby furniture", "perabot bayi"]),
            ("Maternity Supplies", ["maternity", "ibu hamil"]),
            ("Baby Toys", ["mainan bayi", "baby toys"]),
            ("Baby Safety", ["baby safety", "keamanan bayi"]),
            ("Baby Travel Gear", ["stroller", "baby travel", "kereta bayi"]),
            ("Baby Fashion Accessories", ["aksesoris bayi", "baby accessories"]),
            ("Nursing & Feeding", ["nursing", "breastfeeding", "botol susu", "feeding"]),
        ],
    ),
    (
        "Tools & Hardware",
        ["tools", "hardware", "perkakas", "alat"],
        "air_purifier",
        [
            ("Measuring Tools", ["measuring", "meteran", "pengukur"]),
            ("Power Tools", ["drill", "bor", "power tools"]),
            ("Garden Tools", ["garden tools", "alat berkebun"]),
            ("Hardware", ["hardware", "perangkat keras"]),
            ("Soldering Equipment", ["solder", "soldering"]),
            ("Hand Tools", ["hand tools", "obeng", "tang"]),
            ("Pumps & Plumbing", ["pump", "pompa", "plumbing"]),
            ("Tool Organizers", ["tool organizer", "kotak perkakas"]),
        ],
    ),
    (
        "Textiles & Soft Furnishings",
        ["textiles", "tekstil", "kain", "soft furnishings"],
        "video_hijab",
        [
            ("Bedding and Linens", ["bedding", "sprei", "bed cover", "linen"]),
            ("Household Textiles", ["household textiles", "tekstil rumah"]),
            ("Fabrics & Sewing Supplies", ["fabrics", "kain", "sewing", "jahit"]),
        ],
    ),
    (
        "Pet Supplies",
        ["pet supplies", "hewan peliharaan", "pet", "hewan"],
        "video_baby",
        [
            ("Dog & Cat Grooming", ["grooming", "perawatan hewan"]),
            ("Dog & Cat Litter", ["litter", "pasir kucing"]),
            ("Dog & Cat Accessories", ["aksesoris hewan", "kalung", "leash"]),
            ("Fish & Aquatic Supplies", ["fish", "aquatic", "ikan", "aquarium"]),
            ("Dog & Cat Healthcare", ["pet healthcare", "vitamin hewan"]),
            ("Small Animal Supplies", ["small animal", "hewan kecil"]),
            ("Dog & Cat Clothing", ["pet clothing", "baju hewan"]),
            ("Farm Animal & Poultry Supplies", ["farm", "poultry", "ternak"]),
            ("Dog & Cat Food", ["makanan kucing", "makanan anjing", "cat food", "dog food"]),
            ("Dog & Cat Furniture", ["pet furniture", "rumah kucing"]),
            ("Bird Supplies", ["bird", "burung"]),
            ("Reptile & Amphibian Supplies", ["reptile", "reptil"]),
        ],
    ),
    (
        "Home Improvement",
        ["home improvement", "perbaikan rumah", "renovasi"],
        "air_purifier",
        [
            ("Bathroom Fixtures", ["bathroom fixtures", "perlengkapan mandi"]),
            ("Garden Supplies", ["garden", "kebun", "tanaman"]),
            ("Lights & Lighting", ["lampu", "lighting", "led"]),
            ("Building Supplies", ["building", "bahan bangunan"]),
            ("Kitchen Fixtures", ["kitchen fixtures", "perlengkapan dapur"]),
            ("Electrical Equipment & Supplies", ["electrical", "listrik", "kabel"]),
            ("Security & Safety", ["security", "keamanan", "cctv"]),
            ("Smart Home Systems", ["smart home", "rumah pintar"]),
            ("Solar & Wind Power", ["solar", "panel surya", "wind power"]),
        ],
    ),
    (
        "Food & Beverages",
        ["food", "food & beverage", "food and beverage", "makanan", "minuman"],
        "matcha_pouch",
        [
            ("Pantry Food", ["pantry", "bahan makanan", "bumbu"]),
            ("Drinks", ["minuman", "drink", "kopi", "coffee", "tea", "teh", "juice"]),
            ("Snacks", ["snack", "camilan", "keripik", "kerupuk", "biskuit"]),
            ("Staples & Cooking Essentials", ["staples", "beras", "minyak goreng", "gula"]),
            ("Baking", ["baking", "panggang", "baking ingredients"]),
            ("Milk & Dairy", ["milk", "susu", "dairy", "keju", "yogurt"]),
            ("Fresh & Frozen Food", ["fresh food", "frozen", "beku"]),
            ("Beer, Wine & Spirits", ["beer", "wine", "spirits", "alkohol"]),
        ],
    ),
    (
        "Muslim Fashion",
        ["muslim fashion", "fashion muslim", "busana muslim", "pakaian muslim", "muslim"],
        "video_hijab",
        [
            ("Hijabs", ["hijab", "kerudung", "jilbab", "pashmina", "voal"]),
            ("Women's Islamic Clothing", ["gamis", "abaya", "tunik", "baju muslim", "busana muslim"]),
            ("Men's Islamic Clothing", ["baju koko", "koko", "sarung", "baju muslim pria"]),
            ("Islamic Accessories", ["islamic accessories", "aksesoris islami"]),
            ("Prayer Attire & Equipment", ["mukena", "sajadah", "prayer equipment", "perlengkapan sholat"]),
            ("Islamic Sportswear", ["sportswear muslim", "baju renang muslim"]),
            ("Outerwear", ["outer", "cardigan", "jas"]),
            ("Kids' Islamic Clothing", ["baju muslim anak", "kids islamic"]),
            ("Umroh Equipment", ["umroh", "haji", "perlengkapan umroh"]),
        ],
    ),
    (
        "Books, Magazines & Audio",
        ["books", "buku", "majalah", "books & magazines"],
        "video_serum",
        [
            ("Humanities & Social Sciences", ["humanities", "social sciences"]),
            ("Lifestyle & Hobbies", ["lifestyle", "hobbies"]),
            ("Literature & Art", ["literature", "art", "seni"]),
            ("Education & Schooling", ["education", "pendidikan", "sekolah"]),
            ("Children's & Infants' Books", ["children's books", "buku anak"]),
            ("Economics & Management", ["economics", "ekonomi", "management"]),
            ("Science & Technology", ["science", "teknologi"]),
            ("Magazines & Newspapers", ["magazines", "newspapers", "koran"]),
            ("Video & Music", ["video", "music", "musik"]),
        ],
    ),
    (
        "Household Appliances",
        ["household appliances", "peralatan rumah tangga", "peralatan rumah"],
        "air_purifier",
        [
            ("Home Appliances", ["home appliances", "peralatan rumah"]),
            ("Kitchen Appliances", ["kitchen appliances", "blender", "rice cooker", "air fryer"]),
            ("Large Home Appliances", ["large appliances", "kulkas", "mesin cuci"]),
            ("Commercial Appliances", ["commercial", "peralatan komersial"]),
        ],
    ),
    (
        "Health",
        ["health", "kesehatan", "health & wellness", "health and wellness"],
        "collagen_box",
        [
            ("Nutrition & Wellness", ["nutrition", "vitamin", "supplement", "suplemen", "wellness"]),
            ("Alternative Medications & Treatments", ["alternative", "herbal", "tradisional"]),
            ("Medical Supplies", ["medical", "alat kesehatan", "masker", "oximeter"]),
        ],
    ),
    (
        "Furniture",
        ["furniture", "perabot", "furnitur", "mebel"],
        "video_linen",
        [
            ("Commercial Furniture", ["commercial furniture", "furnitur komersial"]),
            ("Outdoor Furniture", ["outdoor furniture", "furnitur luar ruang"]),
            ("Indoor Furniture", ["indoor furniture", "sofa", "kursi", "meja", "lemari"]),
            ("Children's Furniture", ["kids furniture", "furnitur anak"]),
            ("Home Furniture", ["home furniture", "perabot rumah"]),
        ],
    ),
    (
        "Jewelry Accessories & Derivatives",
        ["jewelry", "jewellery", "perhiasan"],
        "lip_cream",
        [
            ("Natural Crystal", ["crystal", "kristal"]),
            ("Artificial Gemstones", ["gemstones", "batu permata"]),
            ("Platinum, Carat Gold", ["platinum", "gold", "emas"]),
            ("Silver", ["silver", "perak"]),
            ("Non-natural Crystal", ["non-natural crystal", "kristal sintetis"]),
            ("Jade", ["jade", "giok"]),
            ("Semiprecious Stones", ["semiprecious", "batu akik"]),
            ("Pearl", ["pearl", "mutiara"]),
            ("Mellite", ["mellite"]),
            ("Amber", ["amber"]),
            ("Gold", ["gold", "emas"]),
            ("Diamond", ["diamond", "berlian"]),
            ("Ruby, Sapphire & Emerald", ["ruby", "sapphire", "emerald", "safir"]),
        ],
    ),
    (
        "Collectibles",
        ["collectibles", "koleksi", "kolektor", "barang koleksi"],
        "video_serum",
        [
            ("Trading Cards & Accessories", ["trading cards", "kartu koleksi", "pokemon"]),
            ("Sports Collectibles", ["sports collectibles", "jersey koleksi"]),
            ("Entertainment", ["entertainment", "hiburan"]),
            ("Cultural Items", ["cultural", "budaya"]),
        ],
    ),
    (
        "Pre-Owned",
        ["pre-owned", "preloved", "pre-loved", "bekas", "second", "barang bekas"],
        "video_linen",
        [
            ("Footwear", ["sepatu bekas", "footwear bekas"]),
            ("Pre-Loved Luggage & Bags", ["tas bekas", "preloved bags"]),
            ("Fashion Accessories", ["aksesoris bekas", "fashion accessories bekas"]),
            ("Luggage & Travel", ["travel bekas", "luggage bekas"]),
            ("Collectible Trading Cards", ["kartu koleksi bekas", "trading cards bekas"]),
            ("Refurbished Phones & Electronics", ["hp bekas", "refurbished phones"]),
        ],
    ),
]


def slugify_category(label: str) -> str:
    """Ubah label kategori menjadi slug ASCII pendek (dipakai sebagai ID kategori/subkategori)."""
    norm = unicodedata.normalize("NFD", label or "")
    ascii_text = "".join(ch for ch in norm if unicodedata.category(ch) != "Mn").lower()
    slug = re.sub(r"[^a-z0-9]+", "-", ascii_text).strip("-")[:80]
    return slug or "kategori"


def build_category_tree() -> List[Dict[str, Any]]:
    """Bangun pohon kategori (root + subkategori beserta alias) dari data TAXONOMY."""
    tree: List[Dict[str, Any]] = []
    for main_name, main_aliases, visual_key, subs in TAXONOMY:
        root_slug = slugify_category(main_name)
        tree.append(
            {
                "id": f"cat_{root_slug}",
                "name": main_name,
                "slug": root_slug,
                "aliases": list(main_aliases),
                "visualKey": visual_key,
                "subcategories": [
                    {
                        "id": f"sub_{root_slug}_{slugify_category(sub_name)}",
                        "name": sub_name,
                        "slug": slugify_category(sub_name),
                        "aliases": list(sub_aliases),
                    }
                    for sub_name, sub_aliases in subs
                ],
            }
        )
    return tree


TIKTOK_SHOP_ID_SEED_TREE: List[Dict[str, Any]] = build_category_tree()


def sanitize_category_label(raw: str) -> str:
    """Bersihkan label kategori (kontrol char, tag, spasi ganda) dan batasi panjangnya."""
    cleaned = re.sub(r"[\x00-\x1f\x7f<>]", " ", raw or "")
    cleaned = re.sub(r"\s+", " ", cleaned).strip()
    if len(cleaned) <= MAX_CATEGORY_NAME_LENGTH:
        return cleaned
    return cleaned[:MAX_CATEGORY_NAME_LENGTH].strip()


def _normalize_key(raw: str) -> str:
    value = unicodedata.normalize("NFKD", raw or "").lower()
    value = value.replace("&", " dan ")
    value = re.sub(r"[^a-z0-9\s]", " ", value)
    return re.sub(r"\s+", " ", value).strip()


def _compact(raw: str) -> str:
    return _normalize_key(raw).replace(" ", "")


def damerau_levenshtein(a: str, b: str) -> int:
    """Jarak edit Damerau-Levenshtein (pertukaran dua huruf berdekatan dihitung 1)."""
    la, lb = len(a), len(b)
    if la == 0:
        return lb
    if lb == 0:
        return la
    d = [[0] * (lb + 1) for _ in range(la + 1)]
    for i in range(la + 1):
        d[i][0] = i
    for j in range(lb + 1):
        d[0][j] = j
    for i in range(1, la + 1):
        for j in range(1, lb + 1):
            cost = 0 if a[i - 1] == b[j - 1] else 1
            val = min(d[i - 1][j] + 1, d[i][j - 1] + 1, d[i - 1][j - 1] + cost)
            if i > 1 and j > 1 and a[i - 1] == b[j - 2] and a[i - 2] == b[j - 1]:
                val = min(val, d[i - 2][j - 2] + 1)
            d[i][j] = val
    return d[la][lb]


def _match_node(needle: str, pool: List[Dict[str, Any]]) -> Optional[Tuple[Dict[str, Any], str]]:
    needle_key = _normalize_key(needle)
    if not needle_key:
        return None
    for c in pool:
        # slug memakai tanda hubung sedangkan needle_key menyimpan spasi —
        # samakan dulu (paritas dengan lib/categories.ts) agar pencocokan
        # slug untuk label multi-kata tidak selalu gagal.
        if (
            _normalize_key(c["name"]) == needle_key
            or c["slug"] == re.sub(r"\s+", "-", needle_key)
        ):
            return c, "exact"
    for c in pool:
        for alias in c.get("aliases", []):
            if _normalize_key(alias) == needle_key:
                return c, "alias"
    if len(_compact(needle)) >= 4:
        best = None
        best_dist = 99
        ties = 0
        for c in pool:
            for cand in [c["name"], *c.get("aliases", [])]:
                dist = damerau_levenshtein(_compact(needle), _compact(cand))
                if dist > 2:
                    continue
                if best is None or dist < best_dist:
                    best, best_dist = c, dist
                    ties = 1
                elif dist == best_dist:
                    ties += 1
        if best is not None and ties == 1:
            return best, "fuzzy"
    return None


def resolve_category_in_tree(
    raw_main: Optional[str],
    raw_sub: Optional[str] = None,
) -> Dict[str, Any]:
    """Resolusi kategori/subkategori ke node taksonomi: exact → alias → fuzzy (DL <= 2).

    Label tak dikenal dikembalikan apa adanya (matchedBy='new'); label yang ternyata
    nama subkategori global diangkat ke kategori parent-nya.
    """
    main_in = sanitize_category_label(raw_main or "")
    sub_in = sanitize_category_label(raw_sub or "")
    main_key = _normalize_key(main_in)

    if not main_key:
        return {
            "matched": False,
            "category": REVIEW_CATEGORY_LABEL,
            "subCategory": sub_in or None,
            "categoryId": None,
            "subcategoryId": None,
            "visualKey": "video_skincare",
            "matchedBy": "new",
        }

    roots = TIKTOK_SHOP_ID_SEED_TREE
    root_hit = _match_node(main_in, roots)

    if not root_hit:
        # Label ternyata nama sub global -> angkat ke parent.
        for parent in roots:
            for sub in parent["subcategories"]:
                if _normalize_key(sub["name"]) == main_key or any(
                    _normalize_key(a) == main_key for a in sub.get("aliases", [])
                ):
                    return {
                        "matched": True,
                        "category": parent["name"],
                        "subCategory": sub["name"],
                        "categoryId": parent["id"],
                        "subcategoryId": sub["id"],
                        "visualKey": parent["visualKey"],
                        "matchedBy": "alias",
                    }
        return {
            "matched": False,
            "category": main_in,
            "subCategory": sub_in or None,
            "categoryId": None,
            "subcategoryId": None,
            "visualKey": "video_skincare",
            "matchedBy": "new",
            "needsSubCreate": bool(sub_in),
        }

    parent, matched_by = root_hit
    if not sub_in:
        return {
            "matched": True,
            "category": parent["name"],
            "subCategory": None,
            "categoryId": parent["id"],
            "subcategoryId": None,
            "visualKey": parent["visualKey"],
            "matchedBy": matched_by,
        }

    sub_hit = _match_node(sub_in, parent["subcategories"])
    if not sub_hit:
        return {
            "matched": True,
            "category": parent["name"],
            "subCategory": sub_in,
            "categoryId": parent["id"],
            "subcategoryId": None,
            "visualKey": parent["visualKey"],
            "matchedBy": matched_by,
            "needsSubCreate": True,
        }
    sub_node, sub_by = sub_hit
    return {
        "matched": True,
        "category": parent["name"],
        "subCategory": sub_node["name"],
        "categoryId": parent["id"],
        "subcategoryId": sub_node["id"],
        "visualKey": parent["visualKey"],
        "matchedBy": matched_by if sub_by == "exact" else sub_by,
    }


LEGACY_CATEGORY_MAP: Dict[str, Dict[str, Any]] = {
    "beauty": {"category": "Beauty & Personal Care"},
    "beauty & skincare": {"category": "Beauty & Personal Care", "subCategory": "Skincare"},
    "beauty and skincare": {"category": "Beauty & Personal Care", "subCategory": "Skincare"},
    "fashion": {"isReview": True},
    "other categories": {"isReview": True},
    "other": {"isReview": True},
    "electronics": {"category": "Phones & Electronics"},
    "home & living": {"category": "Home Supplies"},
    "home and living": {"category": "Home Supplies"},
    "food & beverage": {"category": "Food & Beverages"},
    "food and beverage": {"category": "Food & Beverages"},
    "health & wellness": {"category": "Health"},
    "health and wellness": {"category": "Health"},
    "mother & baby": {"category": "Baby & Maternity"},
    "mother and baby": {"category": "Baby & Maternity"},
    "sports & outdoor": {"category": "Sports & Outdoor"},
    "sports and outdoor": {"category": "Sports & Outdoor"},
    "automotive": {"category": "Automotive & Motorcycle"},
}

LEGACY_SUBCATEGORY_MAP: Dict[str, str] = {
    "sunscreen & uv care": "Skincare",
    "sunscreen": "Skincare",
    "skincare": "Skincare",
    "skin care": "Skincare",
    "makeup": "Makeup",
    "hair care": "Haircare & Styling",
    "fragrance": "Fragrance",
    "bath & body": "Bath & Body Care",
}


def map_legacy_category(
    category: Optional[str],
    sub_category: Optional[str] = None,
    hint: Optional[str] = None,
) -> Dict[str, Any]:
    """Migrasikan nama kategori lama ke taksonomi baru (paritas lib/categories.ts mapLegacyCategory).

    Label yang tak terpetakan dicoba di-resolve langsung; `hint` dipakai untuk menebak
    via auto-kategori bila label lama tidak dikenal.
    """
    main_in = sanitize_category_label(category or "")
    sub_in = sanitize_category_label(sub_category or "")
    key = main_in.lower()
    mapped = LEGACY_CATEGORY_MAP.get(key)
    if mapped and mapped.get("isReview"):
        return {"migrated": True, "category": REVIEW_CATEGORY_LABEL, "isReview": True}
    if mapped and mapped.get("category"):
        sub_name = LEGACY_SUBCATEGORY_MAP.get(sub_in.lower()) or (sub_in or None)
        res = resolve_category_in_tree(mapped["category"], sub_name)
        return {
            "migrated": True,
            "category": res["category"],
            "subCategory": res["subCategory"],
            "categoryId": res["categoryId"],
            "subcategoryId": res["subcategoryId"],
        }
    if main_in and hint:
        guessed = auto_categorize_v2(hint)
        if guessed["category"] != REVIEW_CATEGORY_LABEL:
            return {
                "migrated": True,
                "category": guessed["category"],
                "subCategory": guessed["subCategory"],
                "categoryId": guessed["categoryId"],
                "subcategoryId": guessed["subcategoryId"],
            }
    res = resolve_category_in_tree(main_in, sub_in or None)
    return {
        "migrated": False,
        "category": res["category"],
        "subCategory": res["subCategory"],
        "categoryId": res["categoryId"],
        "subcategoryId": res["subcategoryId"],
    }


# (category, sub_category, visual_key, terms)
AUTO_CATEGORY_RULES: List[Tuple[str, Optional[str], str, List[str]]] = [
    ("Beauty & Personal Care", "Skincare", "video_serum", ["skincare", "skin care", "serum", "sunscreen", "moisturizer", "pelembab", "perawatan kulit", "niacinamide", "brightening", "anti aging", "toner", "essence", "sheet mask"]),
    ("Beauty & Personal Care", "Makeup", "video_serum", ["makeup", "make up", "foundation", "lipstick", "lip cream", "eyeshadow", "mascara", "blush", "kosmetik"]),
    ("Beauty & Personal Care", "Haircare & Styling", "video_serum", ["haircare", "hair care", "shampoo", "conditioner", "hair mask", "perawatan rambut", "cat rambut"]),
    ("Beauty & Personal Care", "Fragrance", "video_serum", ["parfum", "perfume", "fragrance", "aromatherapy"]),
    ("Beauty & Personal Care", "Bath & Body Care", "video_serum", ["body care", "bodycare", "sabun", "body wash", "lulur"]),
    ("Muslim Fashion", "Hijabs", "video_hijab", ["hijab", "kerudung", "jilbab", "pashmina", "voal", "hijab instant"]),
    ("Muslim Fashion", "Women's Islamic Clothing", "video_hijab", ["gamis", "abaya", "tunik", "baju muslim", "busana muslim"]),
    ("Muslim Fashion", "Men's Islamic Clothing", "video_hijab", ["baju koko", "koko", "baju muslim pria"]),
    ("Muslim Fashion", "Prayer Attire & Equipment", "video_hijab", ["mukena", "sajadah", "perlengkapan sholat"]),
    ("Phones & Electronics", "Mobile Phone Accessories", "earbuds_case", ["case hp", "casing", "charger", "powerbank", "aksesoris hp", "tempered glass", "screen protector"]),
    ("Phones & Electronics", "Audio & Video", "earbuds_case", ["earbuds", "earpods", "tws", "speaker", "headset", "earphone", "soundbar", "bluetooth"]),
    ("Phones & Electronics", "Smart & Wearable Devices", "earbuds_case", ["smartwatch", "smart watch", "wearable", "jam pintar"]),
    ("Phones & Electronics", "Phones & Tablets", "earbuds_case", ["smartphone", "tablet", "iphone", "android", "hp"]),
    ("Phones & Electronics", "Gaming & Consoles", "earbuds_case", ["gaming", "console", "joystick", "konsol"]),
    ("Phones & Electronics", "Cameras & Photography", "earbuds_case", ["kamera", "camera", "lensa"]),
    ("Fashion Accessories", "Eyewear", "video_linen", ["kacamata", "sunglasses", "frame kacamata"]),
    ("Fashion Accessories", "Fashion Watches & Accessories", "video_linen", ["jam tangan", "watch"]),
    ("Fashion Accessories", "Hair Accessories", "video_linen", ["aksesoris rambut", "hairpin", "bandana", "scrunchie"]),
    ("Menswear & Underwear", "Men's Tops", "video_linen", ["kemeja", "kaos pria", "polo", "shirt pria", "atasan pria"]),
    ("Menswear & Underwear", "Men's Bottoms", "video_linen", ["celana pria", "pendek pria"]),
    ("Menswear & Underwear", "Men's Suits & Sets", "video_linen", ["jas", "suit", "blazer"]),
    ("Womenswear & Underwear", "Women's Tops", "video_hijab", ["blouse", "atasan", "kaos", "t-shirt", "crop top"]),
    ("Womenswear & Underwear", "Women's Dresses", "video_hijab", ["dress", "gaun", "maxi dress", "rok"]),
    ("Womenswear & Underwear", "Women's Bottoms", "video_hijab", ["celana", "skirt", "legging"]),
    ("Womenswear & Underwear", "Women's Underwear", "video_hijab", ["bra", "panties", "lingerie", "pakaian dalam"]),
    ("Home Supplies", "Home Decor", "air_purifier", ["home decor", "dekorasi", "ornamen", "vas", "wall art", "air purifier"]),
    ("Home Supplies", "Home Organizers", "air_purifier", ["organizer", "rak", "storage", "penyimpanan"]),
    ("Home Supplies", "Home Care Supplies", "air_purifier", ["pembersih", "cleaning", "detergent", "pewangi", "sapu", "pel"]),
    ("Home Supplies", "Laundry Tools & Accessories", "air_purifier", ["laundry", "setrika", "cucian", "hanger"]),
    ("Home Supplies", "Festive & Party Supplies", "air_purifier", ["party", "festival", "perayaan", "dekorasi pesta", "balon"]),
    ("Kitchenware", "Cookware", "tumbler", ["panci", "wajan", "cookware", "steamer", "rice pot"]),
    ("Kitchenware", "Drinkware", "tumbler", ["tumbler", "botol minum", "gelas", "bottle"]),
    ("Kitchenware", "Kitchen Utensils & Gadgets", "tumbler", ["alat dapur", "utensil", "spatula", "knife"]),
    ("Kitchenware", "Tea & Coffeeware", "tumbler", ["teh", "kopi", "tea set", "coffee maker"]),
    ("Food & Beverages", "Snacks", "matcha_pouch", ["snack", "camilan", "keripik", "kerupuk", "biskuit"]),
    ("Food & Beverages", "Drinks", "matcha_pouch", ["minuman", "kopi", "coffee", "tea", "teh", "juice", "matcha", "latte", "premix"]),
    ("Food & Beverages", "Staples & Cooking Essentials", "matcha_pouch", ["beras", "minyak goreng", "gula", "bumbu"]),
    ("Food & Beverages", "Milk & Dairy", "matcha_pouch", ["susu", "milk", "keju", "yogurt"]),
    ("Sports & Outdoor", "Fitness", "video_yoga", ["fitness", "gym", "yoga", "dumbbell", "matras", "olahraga"]),
    ("Sports & Outdoor", "Camping & Hiking", "video_yoga", ["camping", "hiking", "tenda", "gunung", "sleeping bag"]),
    ("Sports & Outdoor", "Sports Footwear", "video_yoga", ["sepatu olahraga", "running shoes", "sneakers"]),
    ("Sports & Outdoor", "Sport & Outdoor Clothing", "video_yoga", ["baju olahraga", "sportswear", "jersey"]),
    ("Luggage & Bags", "Women's Bags", "video_hijab", ["tas wanita", "handbag", "tote bag", "sling bag", "tas selempang"]),
    ("Luggage & Bags", "Luggage & Travel Bags", "video_hijab", ["koper", "travel bag", "tas travel", "luggage"]),
    ("Luggage & Bags", "Functional Bags", "video_hijab", ["ransel", "backpack", "tas fungsional"]),
    ("Shoes", "Women's Shoes", "video_linen", ["sepatu wanita", "heels", "flat shoes", "sneakers wanita"]),
    ("Shoes", "Men's Shoes", "video_linen", ["sepatu pria", "boots", "formal shoes"]),
    ("Toys & Hobbies", "Dolls & Stuffed Toys", "video_baby", ["boneka", "doll", "stuffed", "plush"]),
    ("Toys & Hobbies", "Games & Puzzles", "video_baby", ["puzzle", "board game", "lego", "games"]),
    ("Toys & Hobbies", "Educational Toys", "video_baby", ["mainan edukasi", "educational"]),
    ("Toys & Hobbies", "Electric & Remote Control Toys", "video_baby", ["remote control", "rc car", "mainan remot"]),
    ("Automotive & Motorcycle", "Car Interior Accessories", "earbuds_case", ["aksesoris mobil", "interior mobil", "car accessories", "sarung jok", "mobil"]),
    ("Automotive & Motorcycle", "Motorcycle Accessories", "earbuds_case", ["aksesoris motor", "helm", "motorcycle", "motor"]),
    ("Automotive & Motorcycle", "Car Electronics", "earbuds_case", ["car electronics", "elektronik mobil", "camera mobil", "dashcam"]),
    ("Automotive & Motorcycle", "Auto Replacement Parts", "earbuds_case", ["spare part", "oli", "ban"]),
    ("Kids' Fashion", "Girls' Clothes", "video_baby", ["baju anak perempuan", "dress anak", "girls clothes"]),
    ("Kids' Fashion", "Boys' Clothes", "video_baby", ["baju anak laki-laki", "boys clothes"]),
    ("Kids' Fashion", "Girls' Footwear", "video_baby", ["sepatu anak"]),
    ("Baby & Maternity", "Baby Clothing & Shoes", "video_baby", ["baju bayi", "popok", "diaper", "baby clothing"]),
    ("Baby & Maternity", "Baby Care & Health", "video_baby", ["baby lotion", "minyak telon", "perawatan bayi"]),
    ("Baby & Maternity", "Nursing & Feeding", "video_baby", ["botol susu", "breastfeeding", "nursing"]),
    ("Baby & Maternity", "Baby Travel Gear", "video_baby", ["stroller", "kereta bayi"]),
    ("Pet Supplies", "Dog & Cat Food", "video_baby", ["makanan kucing", "makanan anjing", "cat food", "dog food"]),
    ("Pet Supplies", "Dog & Cat Accessories", "video_baby", ["kalung kucing", "leash", "aksesoris hewan"]),
    ("Pet Supplies", "Dog & Cat Litter", "video_baby", ["pasir kucing", "litter"]),
    ("Pet Supplies", "Dog & Cat Grooming", "video_baby", ["grooming", "sampo hewan"]),
    ("Health", "Nutrition & Wellness", "collagen_box", ["vitamin", "supplement", "suplemen", "wellness", "kesehatan"]),
    ("Health", "Medical Supplies", "collagen_box", ["masker", "alat kesehatan", "oximeter", "medical"]),
    ("Furniture", "Indoor Furniture", "video_linen", ["sofa", "kursi", "meja", "lemari", "furnitur", "perabot"]),
    ("Furniture", "Outdoor Furniture", "video_linen", ["outdoor furniture", "kursi taman"]),
    ("Computers & Office Equipment", "Computer Accessories", "earbuds_case", ["keyboard", "mouse", "monitor", "aksesoris komputer"]),
    ("Computers & Office Equipment", "Office Stationery & Supplies", "earbuds_case", ["pulpen", "buku tulis", "stationery", "alat tulis"]),
    ("Computers & Office Equipment", "Desktop Computers, Laptops & Tablets", "earbuds_case", ["laptop", "notebook", "desktop", "macbook"]),
    ("Jewelry Accessories & Derivatives", "Silver", "lip_cream", ["silver", "perak", "anting", "kalung", "cincin", "gelang"]),
    ("Jewelry Accessories & Derivatives", "Pearl", "lip_cream", ["pearl", "mutiara"]),
    ("Books, Magazines & Audio", "Children's & Infants' Books", "video_serum", ["buku anak", "children books"]),
    ("Books, Magazines & Audio", "Education & Schooling", "video_serum", ["buku sekolah", "pendidikan"]),
    ("Household Appliances", "Kitchen Appliances", "air_purifier", ["blender", "rice cooker", "air fryer", "microwave", "kulkas"]),
    ("Household Appliances", "Home Appliances", "air_purifier", ["vacuum", "setrika uap", "fan"]),
    ("Tools & Hardware", "Power Tools", "air_purifier", ["drill", "bor", "power tools"]),
    ("Tools & Hardware", "Hand Tools", "air_purifier", ["obeng", "tang", "hand tools"]),
    ("Textiles & Soft Furnishings", "Bedding and Linens", "video_hijab", ["sprei", "bedding", "bed cover", "sarung bantal"]),
    ("Home Improvement", "Lights & Lighting", "air_purifier", ["lampu", "lighting", "led"]),
    ("Home Improvement", "Smart Home Systems", "air_purifier", ["smart home", "rumah pintar"]),
    ("Pre-Owned", "Refurbished Phones & Electronics", "video_linen", ["refurbished", "hp bekas", "second"]),
    ("Collectibles", "Trading Cards & Accessories", "video_serum", ["trading cards", "kartu koleksi", "pokemon card"]),
]


def _matches_term(lower_text: str, term: str) -> bool:
    if " " in term or len(term) >= 5:
        return term in lower_text
    pattern = rf"(?:^|[^a-z0-9]){re.escape(term)}(?:$|[^a-z0-9])"
    return re.search(pattern, lower_text, flags=re.IGNORECASE) is not None


def auto_categorize_v2(
    text: str,
    explicit_category: Any = None,
    batch_category: Any = None,
    explicit_subcategory: Any = None,
) -> Dict[str, Any]:
    """Auto-kategori berbasis rule kata kunci; prioritas: label eksplisit → kategori batch → rule.

    Skor antar kategori yang berdekatan (selisih 0, atau 1 dengan skor <= 2) dianggap
    ambigu dan dikembalikan sebagai "Perlu Tinjau" (tidak pernah mengarang default).
    """
    skip_tokens = ("auto", "otomatis", "general", "all", "-", "review", "n/a", "perlu tinjau")
    explicit = sanitize_category_label(str(explicit_category or ""))
    sub_clean = sanitize_category_label(str(explicit_subcategory or ""))

    if explicit and explicit.lower() not in skip_tokens:
        if explicit.lower() in ("fashion", "other categories", "lainnya"):
            return {
                "category": REVIEW_CATEGORY_LABEL,
                "subCategory": sub_clean or None,
                "categoryId": None,
                "subcategoryId": None,
                "visualKey": "video_skincare",
                "autoCategorized": True,
                "categorySource": "review",
                "willCreateCategory": False,
            }
        res = resolve_category_in_tree(explicit, sub_clean or None)
        if res["matched"]:
            return {
                "category": res["category"],
                "subCategory": res["subCategory"],
                "categoryId": res["categoryId"],
                "subcategoryId": res["subcategoryId"],
                "visualKey": res["visualKey"],
                "autoCategorized": False,
                "categorySource": "source" if res["matchedBy"] == "exact" else "alias",
                "willCreateCategory": bool(sub_clean and not res["subcategoryId"]),
            }
        return {
            "category": explicit,
            "subCategory": sub_clean or None,
            "categoryId": None,
            "subcategoryId": None,
            "visualKey": "video_skincare",
            "autoCategorized": False,
            "categorySource": "source",
            "willCreateCategory": True,
        }

    batch_cat = sanitize_category_label(str(batch_category or ""))
    if batch_cat and batch_cat.lower() not in skip_tokens:
        res = resolve_category_in_tree(batch_cat, sub_clean or None)
        if res["matched"]:
            return {
                "category": res["category"],
                "subCategory": res["subCategory"],
                "categoryId": res["categoryId"],
                "subcategoryId": res["subcategoryId"],
                "visualKey": res["visualKey"],
                "autoCategorized": False,
                "categorySource": "manual",
                "willCreateCategory": bool(sub_clean and not res["subcategoryId"]),
            }
        return {
            "category": batch_cat,
            "subCategory": sub_clean or None,
            "categoryId": None,
            "subcategoryId": None,
            "visualKey": "video_skincare",
            "autoCategorized": False,
            "categorySource": "manual",
            "willCreateCategory": True,
        }

    lower = text.strip().lower()
    if not lower:
        return {
            "category": REVIEW_CATEGORY_LABEL,
            "subCategory": sub_clean or None,
            "categoryId": None,
            "subcategoryId": None,
            "visualKey": "video_skincare",
            "autoCategorized": True,
            "categorySource": "review",
            "willCreateCategory": False,
        }

    by_main: Dict[str, Tuple[int, Optional[str], str]] = {}
    for main_cat, sub_cat, vkey, terms in AUTO_CATEGORY_RULES:
        score = 0
        for term in terms:
            if _matches_term(lower, term):
                score += 2 if (" " in term or len(term) >= 6) else 1
        if score > 0:
            prev = by_main.get(main_cat)
            if prev is None or score > prev[0]:
                by_main[main_cat] = (score, sub_cat, vkey)

    if not by_main:
        return {
            "category": REVIEW_CATEGORY_LABEL,
            "subCategory": sub_clean or None,
            "categoryId": None,
            "subcategoryId": None,
            "visualKey": "video_skincare",
            "autoCategorized": True,
            "categorySource": "review",
            "willCreateCategory": False,
        }

    ranked = sorted(
        [(sc, mc, subc, vk) for mc, (sc, subc, vk) in by_main.items()],
        key=lambda x: x[0],
        reverse=True,
    )
    top_score, top_cat, top_sub, top_vkey = ranked[0]
    if len(ranked) > 1:
        second_score = ranked[1][0]
        if top_score == second_score or (top_score - second_score == 1 and top_score <= 2):
            return {
                "category": REVIEW_CATEGORY_LABEL,
                "subCategory": sub_clean or None,
                "categoryId": None,
                "subcategoryId": None,
                "visualKey": top_vkey,
                "autoCategorized": True,
                "categorySource": "review",
                "willCreateCategory": False,
            }

    resolved_hit = resolve_category_in_tree(top_cat, sub_clean or top_sub)
    return {
        "category": resolved_hit["category"],
        "subCategory": resolved_hit["subCategory"],
        "categoryId": resolved_hit["categoryId"],
        "subcategoryId": resolved_hit["subcategoryId"],
        "visualKey": resolved_hit["visualKey"],
        "autoCategorized": True,
        "categorySource": "rule",
        "willCreateCategory": False,
    }
