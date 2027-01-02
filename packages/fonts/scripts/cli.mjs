#!/usr/bin/env node
import { fileURLToPath } from 'node:url';
import { join } from 'node:path';
import { generateManifests, updateSources, verifyAssets, verifyLicenses, verifyPackage } from './pipeline.mjs';

const root = fileURLToPath(new URL('../../../', import.meta.url));
const assets = join(root, 'packages/fonts/assets');
const [command = 'verify'] = process.argv.slice(2);

switch (command) {
  case 'generate': {
    const result = generateManifests(assets);
    console.log(`Generated ${result.files} files for ${result.manifest.families.length} fragments; hash ${result.manifest.manifestHash}`);
    break;
  }
  case 'verify': {
    const result = verifyAssets(root);
    console.log(`OK: ${result.fragments} fragments, ${result.faces} faces, ${result.bytes} output bytes, ${result.licenses} licenses`);
    console.log(`Manifest hash: ${result.manifestHash}`);
    break;
  }
  case 'verify-licenses': {
    const result = verifyLicenses(root);
    console.log(`OK: ${result.checked} license records`);
    break;
  }
  case 'update': {
    const result = await updateSources(root, join(root, 'target/font-assets-source'));
    console.log(`Downloaded and verified ${result.length} pinned source records into target/font-assets-source`);
    break;
  }
  case 'package': {
    const result = verifyPackage(root);
    console.log(`OK: npm tarball ${result.bytes} bytes, ${result.files} files, ${result.unpackedBytes} unpacked bytes`);
    break;
  }
  default:
    throw new Error('usage: node packages/fonts/scripts/cli.mjs <generate|verify|verify-licenses|update|package>');
}
