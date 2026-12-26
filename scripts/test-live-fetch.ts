import { fetchTikTokVideoLive } from '../lib/tiktok-video-service';

async function main() {
  const query = process.argv[2] ?? '7685750106695453973';
  const r = await fetchTikTokVideoLive(query);
  if (r.ok) {
    console.log('OK videoId:', r.data.videoId);
    console.log('coverUrl:', (r.data.coverUrl ?? 'TIDAK ADA').slice(0, 95));
    console.log('views:', r.data.stats.playCount, '| likes:', r.data.stats.likeCount);
    console.log('author:', r.data.author.uniqueId, '| durasi:', r.data.durationSeconds, 'dtk');
    console.log('variants:', r.data.variants.length, '| music:', r.data.music ? 'ada' : 'tidak');
  } else {
    console.log('GAGAL:', r.code, '|', r.error.slice(0, 140));
  }
}

void main();
