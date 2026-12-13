// Licences of the installed npm packages of Studio, from their package.json (nothing is downloaded).
// Usage: node scripts/npm-licenses.cjs apps/seshat-studio   (after `npm ci` there)
// Lists, by licence, every package of package-lock.json, `prod` or `dev`; read the odd ones by hand (docs/licensing.md).
const fs = require('fs'), path = require('path');
const root = process.argv[2];
const lock = JSON.parse(fs.readFileSync(path.join(root, 'package-lock.json'), 'utf8'));
const by = {};
for (const [p, info] of Object.entries(lock.packages || {})) {
  if (!p) continue;
  const dir = path.join(root, p);
  let pj; try { pj = JSON.parse(fs.readFileSync(path.join(dir, 'package.json'), 'utf8')); } catch { continue; }
  let lic = pj.license || (pj.licenses && pj.licenses.map(l => l.type).join(' OR ')) || 'UNKNOWN';
  if (typeof lic === 'object') lic = lic.type || 'UNKNOWN';
  const key = (info.dev ? 'dev   ' : 'prod  ') + lic;
  (by[key] = by[key] || []).push(`${pj.name}@${pj.version}`);
}
for (const [k, v] of Object.entries(by).sort((a, b) => b[1].length - a[1].length)) {
  console.log(String(v.length).padStart(4), k, v.length <= 8 ? '  <- ' + v.join(', ') : '');
}
