import fs from 'node:fs';
import { validatePriceFloor, priceWarning, gmvPerUnitWarning } from '../lib/import-validator.ts';

const path = 'server-rust/tests/vectors_pricing.json';
const v = JSON.parse(fs.readFileSync(path, 'utf8'));

// Buang vektor tambahan salah format dari percobaan sebelumnya (kembali ke jumlah awal)
v.priceFloor = v.priceFloor.slice(0, 12);
v.priceWarning = v.priceWarning.slice(0, 7);
v.gmvPerUnit = v.gmvPerUnit.slice(0, 17);

// priceFloor/priceWarning: input {price}
const priceCases = [49000, 50000, 50001, 0, 99, 100, 500000000, 500000001, 600000000, 1234567];
for (const price of priceCases) {
  v.priceFloor.push({ input: { price }, expected: validatePriceFloor(price) ?? null });
  v.priceWarning.push({ input: { price }, expected: priceWarning(price) ?? null });
}

// gmvPerUnit: input {estimatedGmv, sales, priceMin, priceMax}
const gmvCases = [
  [1000000, 1, 49000, 99000],
  [1000000, 10, 49000, 99000],
  [99000, 1, 49000, 99000],
  [0, 0, 49000, 99000],
  [500000, 10, 0, 0],
  [250000, 5, 10000, 20000],
  [999999, 3, 99000, 199000],
  [50000, 25, 5000, 15000],
  [750000, 50, 10000, 20000],
];
for (const [estimatedGmv, sales, priceMin, priceMax] of gmvCases) {
  v.gmvPerUnit.push({
    input: { estimatedGmv, sales, priceMin, priceMax },
    expected: gmvPerUnitWarning(estimatedGmv, sales, priceMin, priceMax) ?? null,
  });
}

console.log('floor', v.priceFloor.length, 'warn', v.priceWarning.length, 'gmv', v.gmvPerUnit.length);
fs.writeFileSync(path, JSON.stringify(v, null, 2));
