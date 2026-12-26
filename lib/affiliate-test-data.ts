import type { AffiliateCampaignProduct } from './types';

export const AFFILIATE_TEST_PRODUCTS: Record<string, AffiliateCampaignProduct> = {
  '1738327764336346660': {
    product_id: '1738327764336346660',
    market: 'ID',
    periode: '2026-11-30 hingga 2026-12-13',
    kategori: 'Beauty & Personal Care',
    catatan:
      'engagement_rate null karena likes/komentar/share per video tidak tersedia pada data yang ditemukan. Video di bawah adalah 20 video penjualan tertinggi per produk pada periode yang sama.',
    harga_idr: 49340,
    komisi_persen: 9,
    komisi_idr: 4441,
    total_sales: 44731,
    tren: 'naik',
    pertumbuhan_persen: 130.9,
    analisis:
      'Harga Rp49.340 dengan 514 kreator dan 94,6% penjualan dari video; paruh kedua Rp1,54 M vs paruh pertama Rp667 jt.',
    tingkat_keyakinan: 'tinggi',
    videos: [
      { video_id: '7713946925740854549', sales: 1850, engagement_rate: null },
      { video_id: '7716314071171206406', sales: 1420, engagement_rate: null },
      { video_id: '7715316112262466822', sales: 1180, engagement_rate: null },
      { video_id: '7715499425061227796', sales: 1150, engagement_rate: null },
      { video_id: '7714201841017310482', sales: 1070, engagement_rate: null },
      { video_id: '7715410041674714386', sales: 802, engagement_rate: null },
      { video_id: '7713513995411459348', sales: 786, engagement_rate: null },
      { video_id: '7714658917376216321', sales: 774, engagement_rate: null },
      { video_id: '7708969389512527112', sales: 745, engagement_rate: null },
      { video_id: '7713516405815069953', sales: 722, engagement_rate: null },
      { video_id: '7716490220715248948', sales: 703, engagement_rate: null },
      { video_id: '7715657867109371143', sales: 651, engagement_rate: null },
      { video_id: '7716168857672617234', sales: 645, engagement_rate: null },
      { video_id: '7710931827095063826', sales: 553, engagement_rate: null },
      { video_id: '7715464851396594952', sales: 547, engagement_rate: null },
      { video_id: '7708072548285549842', sales: 540, engagement_rate: null },
      { video_id: '7713057873848241426', sales: 534, engagement_rate: null },
      { video_id: '7712673869940722952', sales: 502, engagement_rate: null },
      { video_id: '7714545740642553096', sales: 495, engagement_rate: null },
      { video_id: '7715718963560238388', sales: 482, engagement_rate: null },
    ],
  },
};

export function getAffiliateCampaignInsight(
  productId: string
): AffiliateCampaignProduct | null {
  return AFFILIATE_TEST_PRODUCTS[productId] ?? null;
}
