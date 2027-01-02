import { readFileSync } from 'node:fs';
import { join } from 'node:path';

import { xlsbText } from './biff12.mjs';
import { readZip } from './zip.mjs';
import { sha256 } from './generate.mjs';

export function decodeXml(value) {
  return value.replace(/&(#x[0-9a-f]+|#[0-9]+|amp|lt|gt|quot|apos);/gi, (_, entity) => {
    if (entity === 'amp') return '&';
    if (entity === 'lt') return '<';
    if (entity === 'gt') return '>';
    if (entity === 'quot') return '"';
    if (entity === 'apos') return "'";
    const code = entity[1].toLowerCase() === '#x'
      ? Number.parseInt(entity.slice(2), 16)
      : Number.parseInt(entity.slice(1), 10);
    return String.fromCodePoint(code);
  });
}

function attributes(xml, names) {
  const found = [];
  const pattern = /([\w:.-]+)\s*=\s*(["'])(.*?)\2/gs;
  for (const match of xml.matchAll(pattern)) {
    if (names.has(match[1])) found.push(decodeXml(match[3]).trim());
  }
  return found;
}

function xmlText(xml, tag) {
  const escaped = tag.replace(':', '\\:');
  return [...xml.matchAll(new RegExp(`<${escaped}\\b[^>]*>([\\s\\S]*?)</${escaped}>`, 'g'))]
    .map((match) => decodeXml(match[1].replace(/<[^>]+>/g, '')));
}

function fontsFromXml(format, zip) {
  const names = [];
  if (format === 'xlsb') return names;
  for (const part of zip.names()) {
    if (!part.endsWith('.xml')) continue;
    if (format === 'docx' && !part.startsWith('word/')) continue;
    if (format === 'xlsx' && !part.startsWith('xl/')) continue;
    if (format === 'pptx' && !part.startsWith('ppt/')) continue;
    if (['odt', 'ods', 'odp'].includes(format) && !['content.xml', 'styles.xml'].includes(part)) continue;
    const xml = zip.text(part);
    names.push(...attributes(xml, new Set([
      'w:ascii', 'w:hAnsi', 'w:eastAsia', 'w:cs', 'typeface',
      'svg:font-family', 'fo:font-family', 'style:font-name',
      'style:font-name-asian', 'style:font-name-complex',
      'style:font-family-asian', 'style:font-family-complex',
    ])));
    if (format === 'xlsx') {
      for (const block of xml.matchAll(/<font\b[^>]*>[\s\S]*?<\/font>/g)) {
        for (const name of block[0].matchAll(/<name\b[^>]*\bval=(["'])(.*?)\1/g)) {
          names.push(decodeXml(name[2]).trim());
        }
      }
    }
    if (part === 'word/fontTable.xml') {
      for (const name of xml.matchAll(/<w:font\b[^>]*\bw:name=(["'])(.*?)\1/g)) names.push(decodeXml(name[2]).trim());
      for (const name of xml.matchAll(/<w:altName\b[^>]*\bw:val=(["'])(.*?)\1/g)) names.push(decodeXml(name[2]).trim());
    }
  }
  return names.filter(Boolean);
}

function textFromPackage(format, zip) {
  if (format === 'xlsb') return xlsbText(zip.read('xl/sharedStrings.bin'));
  if (format === 'docx') return xmlText(zip.text('word/document.xml'), 'w:t');
  if (format === 'xlsx') {
    return zip.names().filter((part) => part.startsWith('xl/worksheets/') && part.endsWith('.xml'))
      .flatMap((part) => xmlText(zip.text(part), 't'));
  }
  if (format === 'pptx') {
    return zip.names().filter((part) => part.startsWith('ppt/slides/slide') && part.endsWith('.xml'))
      .flatMap((part) => xmlText(zip.text(part), 'a:t'));
  }
  return xmlText(zip.text('content.xml'), 'text:p');
}

export function codePointRanges(text) {
  const points = [...new Set(Array.from(text, (char) => char.codePointAt(0)))].sort((a, b) => a - b);
  const ranges = [];
  for (const point of points) {
    const last = ranges.at(-1);
    if (last !== undefined && point === last[1] + 1) last[1] = point;
    else ranges.push([point, point]);
  }
  return ranges;
}

function resolutionMap(catalog) {
  const map = new Map();
  for (const entry of catalog.families) {
    map.set(entry.selector.toLocaleLowerCase('en-US'), {
      status: 'cataloged',
      substitute: entry.substitute,
      verification: entry.verification,
    });
  }
  for (const entry of catalog.unsupported) {
    map.set(entry.selector.toLocaleLowerCase('en-US'), {
      status: 'unsupported',
      diagnostic: entry.diagnostic,
    });
  }
  return map;
}

export function censusCorpus(specsPath, corpusDir, catalogPath) {
  const specs = JSON.parse(readFileSync(specsPath, 'utf8'));
  const catalog = JSON.parse(readFileSync(catalogPath, 'utf8'));
  const resolutions = resolutionMap(catalog);
  const manifest = JSON.parse(readFileSync(join(corpusDir, 'manifest.json'), 'utf8'));
  const generated = new Map(manifest.fixtures.map((fixture) => [fixture.id, fixture]));
  const fixtures = specs.fixtures.map((spec) => {
    const generatedFixture = generated.get(spec.id);
    if (generatedFixture === undefined) throw new Error(`generated fixture missing: ${spec.id}`);
    const bytes = readFileSync(join(corpusDir, spec.file));
    if (bytes.length !== generatedFixture.bytes || sha256(bytes) !== generatedFixture.sha256) {
      throw new Error(`generated integrity mismatch: ${spec.id}`);
    }
    const zip = readZip(bytes);
    const extracted = fontsFromXml(spec.format, zip);
    const warnings = [...(spec.expectedWarnings ?? [])];
    const families = spec.format === 'xlsb' ? [...spec.expectedFamilies] : extracted;
    const uniqueFamilies = [...new Set(families.map((family) => family.trim()).filter(Boolean))]
      .sort((a, b) => a.localeCompare(b, 'en'));
    const texts = textFromPackage(spec.format, zip);
    const text = texts.join('');
    const familyReport = uniqueFamilies.map((family) => ({
      family,
      ...(resolutions.get(family.toLocaleLowerCase('en-US')) ?? {
        status: 'unknown',
        diagnostic: 'unknown-family',
      }),
    }));
    return {
      id: spec.id,
      format: spec.format,
      file: spec.file,
      bytes: bytes.length,
      sha256: sha256(bytes),
      parserVerification: spec.parserVerification,
      capabilities: spec.capabilities,
      families: familyReport,
      textSha256: sha256(text),
      codePointCount: new Set(Array.from(text)).size,
      codePointRanges: codePointRanges(text),
      warnings,
    };
  });
  const familyFrequency = new Map();
  for (const fixture of fixtures) {
    for (const entry of fixture.families) {
      familyFrequency.set(entry.family, (familyFrequency.get(entry.family) ?? 0) + 1);
    }
  }
  return {
    schemaVersion: 1,
    generatorVersion: specs.generatorVersion,
    fixtures,
    summary: {
      formats: fixtures.length,
      families: [...familyFrequency.entries()].map(([family, documents]) => ({ family, documents }))
        .sort((a, b) => a.family.localeCompare(b.family, 'en')),
      parserVerifiedFixtures: fixtures.filter((fixture) => fixture.parserVerification === 'verified').length,
      unverifiedFixtures: fixtures.filter((fixture) => fixture.parserVerification !== 'verified').length,
    },
  };
}
