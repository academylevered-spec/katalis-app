import { downloadImageSafe, fetchAndStoreThumbnail } from '../lib/thumbnails';

const URL_ = 'https://p16-oec-sg.ibyteimg.com/tos-alisg-i-aphluv4xwc-sg/4bd7b0d783144d51b490d618c44a4649~tplv-aphluv4xwc-origin-jpeg.jpeg?dr=15582&t=555f072d&ps=933b5bde&shp=c940a200&shcp=9b759fb9&idc=my&from=3376456192';

async function main() {
  try {
    const dl = await downloadImageSafe(URL_);
    console.log('UNDUH OK:', dl.buffer.byteLength, 'bytes |', dl.contentType);
    const stored = await fetchAndStoreThumbnail(URL_, { shape: 'square' });
    console.log('PROSES OK:', stored.key, `${stored.width}x${stored.height}`);
  } catch (err) {
    console.log('GAGAL:', err instanceof Error ? err.message : String(err));
  }
}

void main();
