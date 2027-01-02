import { inflateRawSync } from 'node:zlib';

const LOCAL = 0x04034b50;
const CENTRAL = 0x02014b50;
const END = 0x06054b50;
const UTF8 = 0x0800;
const DOS_DATE = 0x0021; // 1980-01-01

function safeName(name) {
  if (typeof name !== 'string' || name.length === 0 || name.startsWith('/')
    || name.includes('\\') || name.split('/').includes('..')) {
    throw new Error(`unsafe ZIP entry: ${name}`);
  }
  return name;
}

const CRC_TABLE = Array.from({ length: 256 }, (_, value) => {
  let crc = value;
  for (let bit = 0; bit < 8; bit += 1) crc = (crc >>> 1) ^ ((crc & 1) ? 0xedb88320 : 0);
  return crc >>> 0;
});

export function crc32(input) {
  const bytes = Buffer.from(input);
  let crc = 0xffffffff;
  for (const byte of bytes) crc = (crc >>> 8) ^ CRC_TABLE[(crc ^ byte) & 0xff];
  return (crc ^ 0xffffffff) >>> 0;
}

/** Stored ZIP with fixed timestamps and caller-defined entry order. */
export function writeZip(entries) {
  if (!Array.isArray(entries) || entries.length === 0 || entries.length > 0xffff) {
    throw new Error('ZIP entries must be a nonempty array');
  }
  const names = new Set();
  const locals = [];
  const centrals = [];
  let offset = 0;
  for (const entry of entries) {
    const name = safeName(entry.name);
    if (names.has(name)) throw new Error(`duplicate ZIP entry: ${name}`);
    names.add(name);
    const nameBytes = Buffer.from(name, 'utf8');
    const data = Buffer.from(entry.data);
    if (nameBytes.length > 0xffff || data.length > 0xffffffff) throw new Error(`ZIP entry too large: ${name}`);
    const crc = crc32(data);
    const local = Buffer.alloc(30);
    local.writeUInt32LE(LOCAL, 0);
    local.writeUInt16LE(20, 4);
    local.writeUInt16LE(UTF8, 6);
    local.writeUInt16LE(0, 8);
    local.writeUInt16LE(0, 10);
    local.writeUInt16LE(DOS_DATE, 12);
    local.writeUInt32LE(crc, 14);
    local.writeUInt32LE(data.length, 18);
    local.writeUInt32LE(data.length, 22);
    local.writeUInt16LE(nameBytes.length, 26);
    local.writeUInt16LE(0, 28);
    locals.push(local, nameBytes, data);

    const central = Buffer.alloc(46);
    central.writeUInt32LE(CENTRAL, 0);
    central.writeUInt16LE(20, 4);
    central.writeUInt16LE(20, 6);
    central.writeUInt16LE(UTF8, 8);
    central.writeUInt16LE(0, 10);
    central.writeUInt16LE(0, 12);
    central.writeUInt16LE(DOS_DATE, 14);
    central.writeUInt32LE(crc, 16);
    central.writeUInt32LE(data.length, 20);
    central.writeUInt32LE(data.length, 24);
    central.writeUInt16LE(nameBytes.length, 28);
    central.writeUInt16LE(0, 30);
    central.writeUInt16LE(0, 32);
    central.writeUInt16LE(0, 34);
    central.writeUInt16LE(0, 36);
    central.writeUInt32LE(0, 38);
    central.writeUInt32LE(offset, 42);
    centrals.push(central, nameBytes);
    offset += local.length + nameBytes.length + data.length;
  }
  const centralBytes = Buffer.concat(centrals);
  const end = Buffer.alloc(22);
  end.writeUInt32LE(END, 0);
  end.writeUInt16LE(0, 4);
  end.writeUInt16LE(0, 6);
  end.writeUInt16LE(entries.length, 8);
  end.writeUInt16LE(entries.length, 10);
  end.writeUInt32LE(centralBytes.length, 12);
  end.writeUInt32LE(offset, 16);
  end.writeUInt16LE(0, 20);
  return Buffer.concat([...locals, centralBytes, end]);
}

/** Bounded Stored/Deflate ZIP reader for synthetic census inputs. */
export function readZip(input, options = {}) {
  const bytes = Buffer.from(input);
  const maxEntries = options.maxEntries ?? 128;
  const maxEntryBytes = options.maxEntryBytes ?? 2 * 1024 * 1024;
  const maxTotalBytes = options.maxTotalBytes ?? 8 * 1024 * 1024;
  let endOffset = -1;
  for (let offset = bytes.length - 22; offset >= Math.max(0, bytes.length - 65_557); offset -= 1) {
    if (bytes.readUInt32LE(offset) === END) { endOffset = offset; break; }
  }
  if (endOffset < 0) throw new Error('ZIP end record is missing');
  const count = bytes.readUInt16LE(endOffset + 10);
  const centralSize = bytes.readUInt32LE(endOffset + 12);
  const centralOffset = bytes.readUInt32LE(endOffset + 16);
  if (count > maxEntries || centralOffset + centralSize > bytes.length) throw new Error('ZIP directory exceeds limits');
  const entries = new Map();
  let cursor = centralOffset;
  let total = 0;
  for (let index = 0; index < count; index += 1) {
    if (cursor + 46 > bytes.length || bytes.readUInt32LE(cursor) !== CENTRAL) throw new Error('invalid ZIP central entry');
    const method = bytes.readUInt16LE(cursor + 10);
    const expectedCrc = bytes.readUInt32LE(cursor + 16);
    const compressedSize = bytes.readUInt32LE(cursor + 20);
    const size = bytes.readUInt32LE(cursor + 24);
    const nameLength = bytes.readUInt16LE(cursor + 28);
    const extraLength = bytes.readUInt16LE(cursor + 30);
    const commentLength = bytes.readUInt16LE(cursor + 32);
    const localOffset = bytes.readUInt32LE(cursor + 42);
    const name = safeName(bytes.toString('utf8', cursor + 46, cursor + 46 + nameLength));
    if (entries.has(name) || size > maxEntryBytes || total + size > maxTotalBytes) throw new Error(`ZIP entry limit: ${name}`);
    if (localOffset + 30 > bytes.length || bytes.readUInt32LE(localOffset) !== LOCAL) throw new Error(`invalid local entry: ${name}`);
    const localNameLength = bytes.readUInt16LE(localOffset + 26);
    const localExtraLength = bytes.readUInt16LE(localOffset + 28);
    const dataOffset = localOffset + 30 + localNameLength + localExtraLength;
    if (dataOffset + compressedSize > bytes.length) throw new Error(`truncated ZIP entry: ${name}`);
    const compressed = bytes.subarray(dataOffset, dataOffset + compressedSize);
    let data;
    if (method === 0) data = Buffer.from(compressed);
    else if (method === 8) data = inflateRawSync(compressed, { maxOutputLength: size + 1 });
    else throw new Error(`unsupported ZIP compression ${method}: ${name}`);
    if (data.length !== size || crc32(data) !== expectedCrc) throw new Error(`ZIP integrity mismatch: ${name}`);
    entries.set(name, data);
    total += size;
    cursor += 46 + nameLength + extraLength + commentLength;
  }
  return {
    names: () => [...entries.keys()],
    has: (name) => entries.has(name),
    read: (name) => {
      const data = entries.get(name);
      if (data === undefined) throw new Error(`missing ZIP entry: ${name}`);
      return Buffer.from(data);
    },
    text: (name) => {
      const data = entries.get(name);
      if (data === undefined) throw new Error(`missing ZIP entry: ${name}`);
      return data.toString('utf8');
    },
  };
}
