// scripts/vendor.mjs (`npm run vendor`)
//
// Copies pinned third-party browser builds and fonts out of node_modules into
// static/vendor/ and static/fonts/, and regenerates THIRD_PARTY_NOTICES.md.
// OpenYoke has no bundler and its Content-Security-Policy forbids CDNs, so
// these copies are what the app ships. Nothing they produce is edited by hand:
// CI runs this script after `npm ci` and fails if the result differs from what
// is committed.
//
// To add or update a library: pin its exact version in package.json's
// devDependencies, run `npm install`, add or adjust its entry in PACKAGES, run
// `npm run vendor`, and commit everything that changed.

import { copyFileSync, existsSync, mkdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { basename, dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';

const ROOT = join(dirname(fileURLToPath(import.meta.url)), '..');
const NOTICES = 'THIRD_PARTY_NOTICES.md';
const FONTS_CSS = 'static/fonts/fonts.css';

// Fonts ship as variable-weight woff2, Latin and Latin Extended only; other
// scripts fall back to the system font.
const fontFiles = (family) =>
  ['latin', 'latin-ext'].flatMap((subset) =>
    ['normal', 'italic'].map((style) => `files/${family}-${subset}-wght-${style}.woff2`),
  );

/// Each entry copies `files` (paths inside the package) and `licenses` into
/// `dest`, flattened to their base names. `fontCss` lists the package's own
/// stylesheets to take the matching @font-face rules from.
const PACKAGES = [
  {
    name: 'markdown-it',
    use: 'Markdown parser (ES module)',
    dest: 'static/vendor/markdown-it',
    files: ['dist/browser/markdown-it.esm.min.mjs'],
    licenses: ['LICENSE'],
  },
  {
    name: '@highlightjs/cdn-assets',
    use: 'Syntax highlighting, common languages (ES module)',
    dest: 'static/vendor/highlight.js',
    files: ['es/highlight.min.js'],
    licenses: ['LICENSE'],
  },
  {
    name: 'dompurify',
    use: 'HTML sanitiser (ES module)',
    dest: 'static/vendor/dompurify',
    files: ['dist/purify.es.mjs'],
    licenses: ['LICENSE', 'LICENSE-MPL'],
  },
  {
    name: 'temml',
    use: 'LaTeX to MathML (ES module), with its stylesheet and font',
    dest: 'static/vendor/temml',
    files: ['dist/temml.mjs', 'dist/Temml-Local.css', 'dist/Temml.woff2'],
    licenses: ['LICENSE'],
  },
  {
    name: '@fontsource-variable/source-serif-4',
    use: 'Serif typeface for answers',
    dest: 'static/fonts/source-serif-4',
    files: fontFiles('source-serif-4'),
    licenses: ['LICENSE'],
    fontCss: ['wght.css', 'wght-italic.css'],
  },
  {
    name: '@fontsource-variable/inter',
    use: 'Sans-serif typeface for the interface',
    dest: 'static/fonts/inter',
    files: fontFiles('inter'),
    licenses: ['LICENSE'],
    fontCss: ['wght.css', 'wght-italic.css'],
  },
];

// Folders this script owns outright. They're emptied first, so a file dropped
// from PACKAGES disappears from the repo instead of lingering.
const OWNED_DIRS = ['static/vendor', 'static/fonts'];

const fail = (message) => {
  console.error(`vendor: ${message}`);
  process.exit(1);
};

const readJson = (path) => JSON.parse(readFileSync(path, 'utf8'));
const pkgDir = (name) => join(ROOT, 'node_modules', ...name.split('/'));

/// The installed copy must be exactly the version package.json pins, or the
/// output would depend on whatever happens to be in node_modules.
function installedPackage(name, pinned) {
  if (!pinned) fail(`${name} is not in package.json's devDependencies`);
  if (!/^\d+\.\d+\.\d+$/.test(pinned)) fail(`${name} must be pinned to an exact version, not "${pinned}"`);
  const manifest = join(pkgDir(name), 'package.json');
  if (!existsSync(manifest)) fail(`${name} is not installed. Run \`npm ci\` first.`);
  const pkg = readJson(manifest);
  if (pkg.version !== pinned) {
    fail(`${name} ${pkg.version} is installed but package.json pins ${pinned}. Run \`npm ci\` first.`);
  }
  return pkg;
}

function repositoryUrl(pkg) {
  const raw = typeof pkg.repository === 'string' ? pkg.repository : pkg.repository?.url;
  if (!raw) return pkg.homepage || `https://www.npmjs.com/package/${pkg.name}`;
  if (/^[\w.-]+\/[\w.-]+$/.test(raw)) return `https://github.com/${raw}`; // "owner/repo" shorthand
  return raw.replace(/^git\+/, '').replace(/^git:\/\//, 'https://').replace(/\.git$/, '');
}

/// The package's @font-face rules for the files we ship, with their URLs
/// pointed at our copies. Keeping its unicode-range lines means the browser
/// only downloads a subset when the text needs it.
function fontFaces(entry) {
  const wanted = new Map(entry.files.map((f) => [basename(f), false]));
  const folder = basename(entry.dest);
  const rules = [];
  for (const css of entry.fontCss) {
    const text = readFileSync(join(pkgDir(entry.name), css), 'utf8');
    for (const rule of text.match(/@font-face \{[^}]*\}/g) || []) {
      const file = rule.match(/url\(\.\/files\/([^)]+)\)/)?.[1];
      if (!wanted.has(file)) continue;
      wanted.set(file, true);
      rules.push(rule.replace(`./files/${file}`, `./${folder}/${file}`));
    }
  }
  const missing = [...wanted].filter(([, found]) => !found).map(([file]) => file);
  if (missing.length) fail(`${entry.name}: no @font-face rule for ${missing.join(', ')}`);
  return rules;
}

const devDependencies = readJson(join(ROOT, 'package.json')).devDependencies || {};

for (const dir of OWNED_DIRS) rmSync(join(ROOT, dir), { recursive: true, force: true });

const shipped = [];
const faces = [];
for (const entry of PACKAGES) {
  const pkg = installedPackage(entry.name, devDependencies[entry.name]);
  const dest = join(ROOT, entry.dest);
  mkdirSync(dest, { recursive: true });
  for (const file of [...entry.files, ...entry.licenses]) {
    const from = join(pkgDir(entry.name), file);
    if (!existsSync(from)) fail(`${entry.name} ${pkg.version} has no ${file}`);
    copyFileSync(from, join(dest, basename(file)));
  }
  if (entry.fontCss) faces.push(...fontFaces(entry));
  const licenseTexts = entry.licenses.map((file) => ({
    file,
    text: readFileSync(join(pkgDir(entry.name), file), 'utf8').replace(/\r\n/g, '\n').trim(),
  }));
  shipped.push({ ...entry, pkg, licenseTexts });
}

writeFileSync(
  join(ROOT, FONTS_CSS),
  [
    '/* Generated by scripts/vendor.mjs from the @fontsource-variable packages. Do not edit. */',
    ...faces,
  ].join('\n\n') + '\n',
);

// Fences longer than any run of backticks in a licence, so none can end early.
const fence = (text) => '`'.repeat(Math.max(3, ...(text.match(/`+/g) || []).map((r) => r.length + 1)));

const notices = [
  '# Third-party notices',
  '',
  '<!-- Generated by scripts/vendor.mjs. Do not edit by hand: run `npm run vendor`. -->',
  '',
  'OpenYoke ships the files below unmodified, copied from the npm packages',
  'pinned in `package.json`. Each folder also holds the package\'s own licence',
  'file. Rust crates compiled into the app are not covered here.',
  '',
  '| Package | Version | Licence | Used for | Shipped in |',
  '|---|---|---|---|---|',
  ...shipped.map(
    ({ name, pkg, use, dest }) =>
      `| [${name}](${repositoryUrl(pkg)}) | ${pkg.version} | ${pkg.license} | ${use} | \`${dest}/\` |`,
  ),
  ...shipped.flatMap(({ name, pkg, licenseTexts }) => [
    '',
    `## ${name} ${pkg.version}`,
    ...licenseTexts.flatMap(({ file, text }) => [
      '',
      ...(licenseTexts.length > 1 ? [`\`${file}\``, ''] : []),
      fence(text) + 'text',
      text,
      fence(text),
    ]),
  ]),
  '',
].join('\n');
writeFileSync(join(ROOT, NOTICES), notices);

console.log(
  `vendor: copied ${shipped.length} packages into ${OWNED_DIRS.join(' and ')}, wrote ${FONTS_CSS} and ${NOTICES}`,
);
