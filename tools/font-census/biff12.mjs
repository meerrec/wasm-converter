function u32(value) {
  const out = Buffer.alloc(4);
  out.writeUInt32LE(value >>> 0);
  return out;
}

export function wideString(text) {
  const units = Buffer.from(text, 'utf16le');
  return Buffer.concat([u32(units.length / 2), units]);
}

export function record(id, data = Buffer.alloc(0)) {
  const type = id < 0x80 ? Buffer.from([id]) : Buffer.from([0x80 | (id & 0x7f), id >> 7]);
  const size = [];
  let value = data.length;
  do {
    let byte = value & 0x7f;
    value >>>= 7;
    if (value !== 0) byte |= 0x80;
    size.push(byte);
  } while (value !== 0);
  return Buffer.concat([type, Buffer.from(size), data]);
}

function cell(col, style = 0) {
  const out = Buffer.alloc(8);
  out.writeUInt32LE(col, 0);
  out.writeUIntLE(style, 4, 3);
  return out;
}

export function workbookBin(name = 'FontCorpus') {
  const props = Buffer.concat([u32(0), u32(0), wideString('Book')]);
  const sheet = Buffer.concat([
    u32(0),
    u32(1),
    wideString('rId1'),
    wideString(name),
  ]);
  return Buffer.concat([
    record(131),
    record(153, props),
    record(143),
    record(156, sheet),
    record(144),
    record(132),
  ]);
}

export function sstBin(strings) {
  const count = u32(strings.length);
  return Buffer.concat([
    record(159, Buffer.concat([count, count])),
    ...strings.map((text) => record(19, Buffer.concat([Buffer.from([0]), wideString(text)]))),
    record(160),
  ]);
}

export function sheetBin(strings) {
  const cells = strings.map((text, index) => record(7, Buffer.concat([cell(index), u32(index)])));
  return Buffer.concat([
    record(129),
    record(145),
    record(0, u32(0)),
    ...cells,
    record(146),
    record(130),
  ]);
}

export function defaultStylesBin() {
  return Buffer.concat([record(278), record(279)]);
}

export function xlsbEntries(strings) {
  return [
    { name: 'xl/workbook.bin', data: workbookBin() },
    {
      name: 'xl/_rels/workbook.bin.rels',
      data: Buffer.from('<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.bin"/></Relationships>'),
    },
    { name: 'xl/sharedStrings.bin', data: sstBin(strings) },
    { name: 'xl/styles.bin', data: defaultStylesBin() },
    { name: 'xl/worksheets/sheet1.bin', data: sheetBin(strings) },
  ];
}

export function readRecords(input) {
  const bytes = Buffer.from(input);
  const records = [];
  let offset = 0;
  while (offset < bytes.length) {
    let id = bytes[offset++];
    if (id & 0x80) id = (id & 0x7f) | (bytes[offset++] << 7);
    let size = 0;
    let shift = 0;
    for (;;) {
      if (offset >= bytes.length || shift > 28) throw new Error('truncated BIFF12 size');
      const byte = bytes[offset++];
      size |= (byte & 0x7f) << shift;
      if ((byte & 0x80) === 0) break;
      shift += 7;
    }
    if (offset + size > bytes.length) throw new Error('truncated BIFF12 record');
    records.push({ id, data: bytes.subarray(offset, offset + size) });
    offset += size;
  }
  return records;
}

export function readWideString(input, offset = 0) {
  const length = input.readUInt32LE(offset);
  if (length === 0xffffffff) return { value: null, offset: offset + 4 };
  const start = offset + 4;
  const end = start + length * 2;
  if (end > input.length) throw new Error('truncated XLWideString');
  return { value: input.toString('utf16le', start, end), offset: end };
}

export function xlsbText(stringsBytes) {
  const texts = [];
  for (const entry of readRecords(stringsBytes)) {
    if (entry.id !== 19) continue;
    const text = readWideString(entry.data, 1);
    if (text.value !== null) texts.push(text.value);
  }
  return texts;
}
