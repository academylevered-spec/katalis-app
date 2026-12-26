/**
 * [MILIK AGEN R1] Dump taksonomi + vektor uji dari TypeScript ke JSON untuk server Rust.
 *
 * Jalankan dari root proyek work/:
 *   npx tsx scripts/dump_taxonomy.mjs
 *
 * Output:
 *   server-rust/src/taxonomy.json        — seed nodes + auto rules + peta legacy (embed Rust)
 *   server-rust/tests/vectors_taxonomy.json — vektor paritas resolve/mapLegacy/slugify/dll
 *   server-rust/tests/vectors_pricing.json  — vektor paritas parser harga Indonesia
 *
 * Sumber kebenaran: lib/categories.ts + lib/import-validator.ts (fungsi TS dipanggil langsung,
 * hasilnya ditulis apa adanya — tidak ada logika yang di-reimplementasi, kecuali
 * LEGACY_SUBCATEGORY_MAP yang tidak diekspor (disalin verbatim, lihat bawah).
 */
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

import {
  buildSeedCategoryNodes,
  TIKTOK_AUTO_CATEGORY_RULES,
  REVIEW_CATEGORY_LABEL,
  MAX_AUTO_CATEGORIES_PER_BATCH,
  MAX_CATEGORY_NAME_LENGTH,
  LEGACY_CATEGORY_MIGRATION_MAP,
  mapLegacyItemCategory,
  resolveCategoryInTree,
  slugifyCategory,
  sanitizeCategoryLabel,
  normalizeCategoryKey,
  damerauLevenshtein,
  buildCategoryTreeWithCounts,
} from '../lib/categories.ts';

import {
  parseIndonesianPriceRange,
  parseIndonesianNumber,
  validatePriceFloor,
  priceWarning,
  gmvPerUnitWarning,
} from '../lib/import-validator.ts';

const scriptDir = path.dirname(fileURLToPath(import.meta.url));
const workRoot = path.resolve(scriptDir, '..');
const serverRustDir = path.join(workRoot, 'server-rust');
const testsDir = path.join(serverRustDir, 'tests');

const nodes = buildSeedCategoryNodes();
const mains = nodes.filter((n) => n.parentId === null);
const subs = nodes.filter((n) => n.parentId !== null);
if (mains.length !== 28) throw new Error(`Seed utama harus 28, dapat ${mains.length}`);
if (subs.length < 60) throw new Error(`Seed sub harus >= 60, dapat ${subs.length}`);

/* ------------------------------------------------------------------ */
/* 1. taxonomy.json                                                    */
/* ------------------------------------------------------------------ */

// TIDAK diekspor dari lib/categories.ts — disalin verbatim (baris 645-654).
const LEGACY_SUBCATEGORY_MAP = {
  'sunscreen & uv care': 'Skincare',
  'sunscreen': 'Skincare',
  'skincare': 'Skincare',
  'skin care': 'Skincare',
  'makeup': 'Makeup',
  'hair care': 'Haircare & Styling',
  'fragrance': 'Fragrance',
  'bath & body': 'Bath & Body Care',
};

const taxonomy = {
  reviewLabel: REVIEW_CATEGORY_LABEL,
  maxAutoCategoriesPerBatch: MAX_AUTO_CATEGORIES_PER_BATCH,
  maxCategoryNameLength: MAX_CATEGORY_NAME_LENGTH,
  seedNodes: nodes,
  seedTree: null, // diisi di bawah (TIKTOK_SHOP_ID_SEED_TREE bila tersedia)
  autoRules: TIKTOK_AUTO_CATEGORY_RULES,
  legacyCategoryMigrationMap: LEGACY_CATEGORY_MIGRATION_MAP,
  legacySubcategoryMap: LEGACY_SUBCATEGORY_MAP,
};

// TIKTOK_SHOP_ID_SEED_TREE opsional — tidak wajib untuk Rust, tulis bila ada.
try {
  const mod = await import('../lib/categories.ts');
  if (mod.TIKTOK_SHOP_ID_SEED_TREE) taxonomy.seedTree = mod.TIKTOK_SHOP_ID_SEED_TREE;
} catch {
  /* abaikan */
}

/* ------------------------------------------------------------------ */
/* 2. vectors_taxonomy.json                                            */
/* ------------------------------------------------------------------ */

/**
 * Setiap vektor: input (category, subCategory, text) → hasil mapLegacyItemCategory +
 * resolveCategoryInTree dari TS (dua-duanya dipanggil dengan input yang sama;
 * `text` hanya dipakai mapLegacyItemCategory sebagai hint).
 */
const resolveCases = [
  // [id, category, subCategory, text]
  ['exact-main-sub', 'Womenswear & Underwear', "Women's Dresses", null],
  ['exact-main-only', 'Kitchenware', null, null],
  ['case-insensitive', 'BEAUTY & PERSONAL CARE', 'MAKEUP', null],
  ['slug-main', 'womenswear-underwear', null, null],
  ['slug-main-2', 'food-beverages', null, null],
  ['slug-sub', 'Kitchenware', 'drinkware', null],
  ['id-main', 'cat_food-beverages', null, null],
  ['id-sub', 'Kitchenware', 'sub_kitchenware_drinkware', null],
  ['alias-main-indo', 'kecantikan', null, null],
  ['alias-main-indo-2', 'Elektronik', null, null],
  ['alias-main-indo-3', 'mainan dan hobi', null, null],
  ['alias-sub', 'Beauty & Personal Care', 'Skin Care', null],
  ['alias-sub-indo', 'Muslim Fashion', 'kerudung', null],
  ['alias-sub-indo-2', 'Muslim Fashion', 'busana muslim', null],
  ['and-variant-fuzzy', 'Beauty and Personal Care', null, null],
  ['fuzzy-typo-1', 'Elketronik', null, null],
  ['fuzzy-typo-2', 'Womenswear & Underwaer', null, null],
  ['fuzzy-typo-3', 'Health and Wellnes', null, null],
  ['fuzzy-sub-1', 'Beauty & Personal Care', 'Skincar', null],
  ['fuzzy-sub-transpose', 'Muslim Fashion', 'Hijbas', null],
  ['sub-as-main', 'Skincare', null, null],
  ['sub-as-main-alias', 'Kacamata', null, null],
  ['unmatched-new', 'Kriya Nusantara', null, null],
  ['unmatched-new-sub', 'Kriya Nusantara', 'Tenun', null],
  ['empty-main', '', 'Skincare', null],
  ['empty-main-empty-sub', '', '', null],
  ['null-main', null, null, null],
  ['root-only', 'Food & Beverages', null, null],
  ['sub-needs-create', 'Home Supplies', 'Rak Dapur Custom', null],
  ['sub-needs-create-2', 'Toys & Hobbies', 'Puzzle Anak', null],
  ['visual-key-check', 'Health', 'Nutrition & Wellness', null],
  ['visual-key-check-2', 'Jewelry Accessories & Derivatives', 'Silver', null],
  ['hyphen-name', 'Books, Magazines & Audio', "Children's & Infants' Books", null],
  ['apostrophe-name', "Kids' Fashion", "Girls' Clothes", null],
  ['fuzzy-prefix-2', 'Sepa', null, null], // compact 'sepa' (4 char) → DL('sepa','sepatu') = 2 → Shoes
  ['ambiguous-fuzzy', 'Prayer Attire & Eqipment', null, null],
];

const taxonomyVectors = resolveCases.map(([id, category, subCategory, text]) => ({
  id,
  input: { category, subCategory, text },
  expected: {
    mapLegacy: mapLegacyItemCategory(category, subCategory, text),
    resolve: resolveCategoryInTree(category, subCategory, nodes),
  },
}));

/**
 * Vektor auto-rule teks (matcha, dashcam, sarung jok, latte, premix, hijab, sunscreen, ...).
 * autoCategorizeFromText tidak diekspor; diakses lewat mapLegacyItemCategory dengan
 * label utama probe 'General' (tidak ada di peta legacy & tidak match pohon →
 * migrated=true ⇔ guess ditemukan).
 */
const AUTO_TEXT_CASES = [
  'matcha latte premix enak',
  'sarung jok mobil premium',
  'dashcam kamera mobil',
  'dashcam mobil', // skor seri Car Interior vs Car Electronics → null
  'hijab voal premium',
  'sunscreen spf 50',
  'latte',
  'premix kopi gula aren',
  'baju koko pria',
  'powerbank charger 20000mah',
  'casing hp anti crack',
  'smartwatch jam pintar',
  'stroller bayi ringkas',
  'pasir kucing wangi',
  'air fryer 5 liter',
  'tumbler stainless 1 liter',
  'mukena dewasa katun',
  'sepatu running pria',
  'gundam model kit', // tanpa rule → null
  'random text tanpa aturan', // null
  'boneka plush gajah',
  'vitamin suplemen daily',
  'koper travel 24 inch',
];

const probe = resolveCategoryInTree('General', null, nodes);
if (probe.matched) throw new Error("Label probe 'General' ternyata match; ganti label probe");

const autoRuleVectors = AUTO_TEXT_CASES.map((text) => {
  const mapped = mapLegacyItemCategory('General', null, text);
  let guess;
  if (mapped.migrated) {
    guess = { category: mapped.category };
    if (mapped.subCategory !== undefined) guess.subCategory = mapped.subCategory;
    if (mapped.categoryId !== undefined) guess.categoryId = mapped.categoryId;
    if (mapped.subcategoryId !== undefined) guess.subcategoryId = mapped.subcategoryId;
  } else {
    guess = null;
  }
  return { text, expected: guess };
});

// expected SELALU dihitung TS (sumber kebenaran); nilai literal hanya pengaman
// untuk kasus yang dilakukan test TS (lib/categories.test.ts).
const slugifyVectors = [
  ['Buku, Majalah & Audio', 'buku-majalah-audio'], // dari lib/categories.test.ts
  ["Kids' Fashion"],
  ['Jewelry Accessories & Derivatives'],
  ['  Serum <script> Wajah \n Anti Flek  '],
  ['Pre-Owned'],
  ["Children's & Infants' Books"],
  ['Kafé Latte'],
  ['Ｂｕｋｕ Majalah'], // fullwidth → NFKC
  ['A'.repeat(90)],
  [''],
  ['   '],
  ['Swimwear, Surfwear & Wetsuits'],
].map(([input, must]) => {
  const expected = slugifyCategory(input);
  if (must !== undefined && expected !== must) {
    throw new Error(`slugify(${input}) = ${expected}, test TS mengharapkan ${must}`);
  }
  return { input, expected };
});

const sanitizeVectors = [
  ['  Serum <script> Wajah \n Anti Flek  ', 'Serum script Wajah Anti Flek'], // dari lib/categories.test.ts
  ['A'.repeat(90), 'A'.repeat(60)],
  ['', ''],
  ['   ', ''],
  ['<b>Test</b>'],
  ['Ｂｕｋｕ \u200BAnak'],
  ['Kafé \uFEFFWajah'],
  ['Niacinamide\t10%\tSerum'],
].map(([input, must]) => {
  const expected = sanitizeCategoryLabel(input);
  if (must !== undefined && expected !== must) {
    throw new Error(`sanitize(${input}) = ${expected}, test TS mengharapkan ${must}`);
  }
  return { input, expected };
});

const normalizeKeyVectors = [
  'Beauty & Personal Care',
  '  Ｋｅｃａｎｔｉｋａｎ  ',
  'Kafé',
  'Hijab-Instant (Voal)',
  '',
].map((input) => ({ input, expected: normalizeCategoryKey(input) }));

const damerauVectors = [
  ['elketronik', 'elektronik', 1], // dari lib/categories.test.ts
  ['ab', 'ba', 1],
  ['abc', 'abc', 0],
  ['kitten', 'sitting', 3],
  ['hijbas', 'hijab', 1],
  ['flaw', 'lawn', 2],
  ['', 'abc', 3],
  ['a', '', 1],
  ['ca', 'abc', 3],
].map(([a, b, expected]) => ({ a, b, expected }));

/* --- buildCategoryTreeWithCounts --- */

const treeCases = [];

// Skenario A: seed nodes, campuran item id/nama/alias/typo.
{
  const videos = [
    { categoryId: 'cat_beauty-personal-care', subcategoryId: 'sub_beauty-personal-care_skincare' },
    { category: 'Muslim Fashion', subCategory: 'Hijabs' },
    { category: 'kecantikan' },
    { category: 'Elketronik' },
    { categoryId: 'cat_kriya-nusantara' },
    {},
    { category: 'Kitchenware', subCategory: 'Rak Custom' },
    { category: 'Skincare', subCategory: 'Masker' },
    { category: 'Food & Beverages', subCategory: 'Matcha' },
  ];
  const products = [
    { categoryId: 'sub_food-beverages_drinks' }, // categoryId menunjuk node SUB → tidak dihitung (quirk TS)
    { categoryId: 'cat_food-beverages', subCategory: 'minuman' },
    { category: 'Beauty & Personal Care', subCategory: 'Skincare' },
    { category: 'Beauty & Skincare' },
  ];
  const keywords = [
    { category: 'Food & Beverages', subCategory: 'Matcha' },
    { category: 'health & wellness' },
    { subCategory: 'Hijabs' },
  ];
  treeCases.push({
    id: 'seed-mixed',
    useSeed: true,
    videos,
    products,
    keywords,
    includeHidden: false,
    includePending: false,
  });
}

// Skenario B: node custom dengan status hidden/pending/inactive + sort tie.
{
  const customNodes = [
    { id: 'cat_alpha', parentId: null, name: 'Alpha', slug: 'alpha', sortOrder: 10, isActive: true, status: 'active', source: 'admin', visualKey: 'video_linen', aliases: ['alfa'] },
    { id: 'cat_beta', parentId: null, name: 'Beta', slug: 'beta', sortOrder: 10, isActive: true, status: 'active', source: 'admin' },
    { id: 'cat_alpha_h', parentId: null, name: 'Alpha Hidden', slug: 'alpha-hidden', sortOrder: 20, isActive: true, status: 'hidden', source: 'admin' },
    { id: 'cat_alpha_p', parentId: null, name: 'Alpha Pending', slug: 'alpha-pending', sortOrder: 30, isActive: true, status: 'pending_review', source: 'admin' },
    { id: 'cat_alpha_off', parentId: null, name: 'Alpha Off', slug: 'alpha-off', sortOrder: 40, isActive: false, status: 'active', source: 'admin' },
    { id: 'sub_alpha_1', parentId: 'cat_alpha', name: 'Sub Satu', slug: 'sub-satu', sortOrder: 10, isActive: true, status: 'active', source: 'admin' },
    { id: 'sub_alpha_2', parentId: 'cat_alpha', name: 'Sub Dua Hidden', slug: 'sub-dua-hidden', sortOrder: 20, isActive: true, status: 'hidden', source: 'admin' },
    { id: 'sub_alpha_3', parentId: 'cat_alpha', name: 'Sub Tiga Pending', slug: 'sub-tiga-pending', sortOrder: 30, isActive: true, status: 'pending_review', source: 'admin' },
  ];
  const videos = [
    { categoryId: 'cat_alpha', subcategoryId: 'sub_alpha_1' },
    { category: 'alfa', subCategory: 'Sub Satu' },
    { categoryId: 'cat_alpha_h' },
    { categoryId: 'cat_alpha_p' },
  ];
  const products = [
    { categoryId: 'cat_alpha_off' },
    { categoryId: 'cat_beta' },
  ];
  const keywords = [
    { category: 'Alpha', subCategory: 'Sub Dua Hidden' },
    { category: 'Alpha Hidden', subCategory: 'X' },
  ];
  for (const [includeHidden, includePending] of [
    [false, false],
    [true, false],
    [true, true],
  ]) {
    treeCases.push({
      id: `custom-${includeHidden ? 'H' : 'h'}${includePending ? 'P' : 'p'}`,
      useSeed: false,
      categories: customNodes,
      videos,
      products,
      keywords,
      includeHidden,
      includePending,
    });
  }
}

function compactTree(tree) {
  return tree.map((g) => ({
    mainId: g.main.id,
    counts: { content: g.counts.content, products: g.counts.products, keywords: g.counts.keywords, total: g.counts.total },
    subcategories: g.subcategories.map((s) => ({
      id: s.id,
      counts: { content: s.counts.content, products: s.counts.products, keywords: s.counts.keywords, total: s.counts.total },
    })),
  }));
}

const treeVectors = treeCases.map((tc) => {
  const cats = tc.useSeed ? nodes : tc.categories;
  const full = buildCategoryTreeWithCounts(
    cats,
    { videos: tc.videos, products: tc.products, keywords: tc.keywords },
    { includeHidden: tc.includeHidden, includePending: tc.includePending }
  );
  return {
    id: tc.id,
    input: {
      categories: tc.useSeed ? null : tc.categories,
      videos: tc.videos,
      products: tc.products,
      keywords: tc.keywords,
      includeHidden: tc.includeHidden,
      includePending: tc.includePending,
    },
    expectedFull: JSON.parse(JSON.stringify(full)), // bentuk utuh (node + counts)
    expectedCompact: compactTree(full),
  };
});

const vectorsTaxonomy = {
  meta: {
    source: 'lib/categories.ts',
    generator: 'scripts/dump_taxonomy.mjs',
    mainCount: mains.length,
    subCount: subs.length,
    reviewLabel: REVIEW_CATEGORY_LABEL,
  },
  vectors: taxonomyVectors,
  autoRuleTexts: autoRuleVectors,
  slugify: slugifyVectors,
  sanitize: sanitizeVectors,
  normalizeKey: normalizeKeyVectors,
  damerau: damerauVectors,
  treeCounts: treeVectors,
};

/* ------------------------------------------------------------------ */
/* 3. vectors_pricing.json                                             */
/* ------------------------------------------------------------------ */

// --- parseIndonesianPriceRange ---
const rangeInputs = [
  null,
  '',
  '   ',
  'Rp 49.990',
  '49.990-59.990',
  '149.999',
  '1.5 jt',
  '50 rb',
  'Rp 49.990 - Rp 59.990',
  'Rp 22.500 - Rp 73.100', // dari lib/pricing.test.ts
  'Rp 1.250.000', // dari lib/pricing.test.ts
  'Rp 22.500 – Rp 73.100', // en dash
  'Rp 22.500—Rp 73.100', // em dash
  'Rp 22.500 s.d. Rp 73.100',
  'Rp 22.500 sd 73.100',
  'Rp 22.500 sampai Rp 73.100',
  'Rp 22.500 to Rp 73.100',
  '1.250.000-1.500.000',
  '50-60-70', // 3 part → single parse → error
  '-5', // split → single '5'
  ' - 5',
  'Rp 50.000 -',
  '12,5',
  '129.000,50',
  '129,000.50',
  '12,5 jt',
  '2rb',
  '49k',
  '3 miliar',
  '1,5jt',
  '1.250 jt',
  '5 stok', // 'to' di dalam kata → split aneh → error
  'Toko Makmur', // 'to' prefix
  'abc',
  'Rp 1.2.3',
  '$29',
  'USD 29',
  'RM 29',
  'SGD 29',
  '€29',
  '£12',
  '¥100',
  'THB 5',
  'VND 1000',
  'PHP 50',
  'Rp 1000000000',
  '0',
  '0 - 0',
  '75rb',
  'Rp49.340',
  '  Rp 10.000  -  20.000  ',
];

const rangeVectors = rangeInputs.map((raw) => ({
  input: { raw },
  expected: parseIndonesianPriceRange(raw),
}));

// --- parseIndonesianNumber ---
const numberCases = [
  [{ raw: 'Rp49.340', options: { integer: true } }, 49340], // dari lib/pricing.test.ts
  [{ raw: '49.340', options: { integer: true } }, 49340],
  [{ raw: 'Rp 1.250.000', options: { integer: true } }, 1250000],
  [{ raw: '1,5jt', options: { integer: true } }, 1500000],
  [{ raw: '2rb', options: { integer: true } }, 2000],
  [{ raw: '49k', options: { integer: true } }, 49000],
  [{ raw: '12,5', options: {} }, 12.5],
  [{ raw: '129.000,50', options: {} }, 129000.5],
  [{ raw: '129.000,50', options: { integer: true } }, 129001],
  [{ raw: '129,000.50', options: {} }, 129000.5],
  [{ raw: '1.250 jt', options: { integer: true } }, 1250000],
  [{ raw: '3 miliar', options: { integer: true } }, 3000000000],
  [{ raw: '2,5 M', options: { integer: true } }, 2500000],
  [{ raw: '100 b', options: { integer: true } }, 100000000000],
  [{ raw: '-3', options: {} }, null],
  [{ raw: '-3', options: { allowNegative: true } }, -3],
  [{ raw: '-1,5 jt', options: { allowNegative: true } }, -1500000],
  [{ raw: '50%', options: {} }, 50],
  [{ raw: '50%', options: { allowPercent: true } }, 50],
  [{ raw: null, options: {} }, null],
  [{ raw: '', options: {} }, null],
  [{ raw: '-', options: {} }, null],
  [{ raw: '—', options: {} }, null],
  [{ raw: 'n/a', options: {} }, null],
  [{ raw: 'NA', options: {} }, null],
  [{ raw: 'null', options: {} }, null],
  [{ raw: 'none', options: {} }, null],
  [{ raw: true, options: {} }, null],
  [{ raw: 42, options: {} }, 42],
  [{ raw: -7.5, options: { allowNegative: true } }, -7.5],
  [{ raw: 7.5, options: { integer: true } }, 8],
  [{ raw: 'Rp 10 rb', options: { integer: true } }, 10000],
  [{ raw: 'Rp. 25.000', options: { integer: true } }, 25000],
  [{ raw: '50.000 IDR', options: { integer: true } }, 50000],
  [{ raw: 'abc', options: {} }, null],
  [{ raw: '1.2.3', options: {} }, null],
  [{ raw: '$29', options: { integer: true } }, null],
  [{ raw: 'USD 29', options: { integer: true } }, null],
  [{ raw: '999999999999999999999999', options: {} }, null],
];

const numberVectors = numberCases.map(([spec, expectedValue]) => {
  const res = parseIndonesianNumber(spec.raw, spec.options);
  if (expectedValue !== null && !res.ok) {
    throw new Error(`Dump: parseIndonesianNumber(${JSON.stringify(spec)}) gagal: ${res.error}`);
  }
  return { input: spec, expected: res };
});

// --- validatePriceFloor / priceWarning ---
const floorInputs = [null, 0, 50, 99, 100, 101, 5000, 499999, 500000000, 500000001, 600000000, -5];
const floorVectors = floorInputs.map((price) => ({
  input: { price },
  expected: validatePriceFloor(price),
}));

const priceWarnInputs = [null, 0, 100000, 499999999, 500000000, 500000001, 600000000];
const priceWarnVectors = priceWarnInputs.map((price) => ({
  input: { price },
  expected: priceWarning(price),
}));

// --- gmvPerUnitWarning ---
const gmvCases = [
  [1000000, 10, 10000, 20000],
  [150000, 10, 10000, 20000],
  [null, 10, 10000, 20000],
  [0, 10, 10000, 20000],
  [100000, null, 10000, 20000],
  [100000, 0, 10000, 20000],
  [100000, -5, 10000, 20000],
  [100000, 10, null, 20000],
  [100000, 10, 10000, null],
  [1000000, 200, 10000, 20000],
  [50000, 10, 10000, 20000], // perUnit = 5000 = priceMin*0.5 (boundary, tidak warning)
  [49999, 10, 10000, 20000], // 4999.9 < 5000 → warning
  [300000, 10, 10000, 20000], // perUnit = 30000 = priceMax*1.5 (boundary)
  [300001, 10, 10000, 20000],
  [12345, 7, 1500, 2500], // perUnit ≈ 1763.57 di dalam rentang
  [999999999, 3, 100000, 200000], // perUnit ≈ 333333333 > 300000 → warning
  [7500, 10, 10000, 20000], // 750 di bawah → warning (angka bulat Math.round)
];

const gmvVectors = gmvCases.map(([gmv, sales, min, max]) => ({
  input: { estimatedGmv: gmv, sales, priceMin: min, priceMax: max },
  expected: gmvPerUnitWarning(gmv, sales, min, max),
}));

const vectorsPricing = {
  meta: {
    source: 'lib/import-validator.ts',
    generator: 'scripts/dump_taxonomy.mjs',
  },
  parseRange: rangeVectors,
  parseNumber: numberVectors,
  priceFloor: floorVectors,
  priceWarning: priceWarnVectors,
  gmvPerUnit: gmvVectors,
};

/* ------------------------------------------------------------------ */
/* Tulis file                                                          */
/* ------------------------------------------------------------------ */

fs.mkdirSync(testsDir, { recursive: true });

const taxonomyPath = path.join(serverRustDir, 'src', 'taxonomy.json');
fs.writeFileSync(taxonomyPath, JSON.stringify(taxonomy, null, 2) + '\n', 'utf8');

const vectorsTaxonomyPath = path.join(testsDir, 'vectors_taxonomy.json');
fs.writeFileSync(vectorsTaxonomyPath, JSON.stringify(vectorsTaxonomy, null, 2) + '\n', 'utf8');

const vectorsPricingPath = path.join(testsDir, 'vectors_pricing.json');
fs.writeFileSync(vectorsPricingPath, JSON.stringify(vectorsPricing, null, 2) + '\n', 'utf8');

const totalTaxonomyVectors =
  taxonomyVectors.length +
  autoRuleVectors.length +
  slugifyVectors.length +
  sanitizeVectors.length +
  normalizeKeyVectors.length +
  damerauVectors.length +
  treeVectors.length;
const totalPricingVectors =
  rangeVectors.length +
  numberVectors.length +
  floorVectors.length +
  priceWarnVectors.length +
  gmvVectors.length;

console.log(`✓ ${path.relative(workRoot, taxonomyPath)} (28 main + ${subs.length} sub)`);
console.log(`✓ ${path.relative(workRoot, vectorsTaxonomyPath)} (${totalTaxonomyVectors} vektor)`);
console.log(`✓ ${path.relative(workRoot, vectorsPricingPath)} (${totalPricingVectors} vektor)`);
