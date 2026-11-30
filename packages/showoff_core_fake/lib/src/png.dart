import 'dart:io';
import 'dart:typed_data';

/// Encodes a small opaque RGB PNG: a flat [rgb] field with a lighter band and
/// a darker corner block, so seeded thumbnails are told apart at a glance.
Uint8List encodePng({
  required int width,
  required int height,
  required int rgb,
}) {
  final r = (rgb >> 16) & 0xff, g = (rgb >> 8) & 0xff, b = rgb & 0xff;
  final raw = BytesBuilder(copy: false);
  final bandTop = height ~/ 6, bandBottom = height ~/ 3;
  for (var y = 0; y < height; y++) {
    final row = Uint8List(1 + width * 3); // filter byte 0, then pixels
    final band = y >= bandTop && y < bandBottom;
    for (var x = 0; x < width; x++) {
      final block = x < width ~/ 4 && y > height * 2 ~/ 3;
      final shift = band ? 48 : (block ? -40 : 0);
      row[1 + x * 3] = (r + shift).clamp(0, 255);
      row[2 + x * 3] = (g + shift).clamp(0, 255);
      row[3 + x * 3] = (b + shift).clamp(0, 255);
    }
    raw.add(row);
  }

  final header = ByteData(13)
    ..setUint32(0, width)
    ..setUint32(4, height)
    ..setUint8(8, 8) // bit depth
    ..setUint8(9, 2); // colour type: RGB
  final out = BytesBuilder(copy: false)
    ..add(const [0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]);
  _chunk(out, 'IHDR', header.buffer.asUint8List());
  _chunk(out, 'IDAT', Uint8List.fromList(zlib.encode(raw.takeBytes())));
  _chunk(out, 'IEND', Uint8List(0));
  return out.takeBytes();
}

void _chunk(BytesBuilder out, String type, Uint8List data) {
  final body = Uint8List(4 + data.length)
    ..setAll(0, type.codeUnits)
    ..setAll(4, data);
  out
    ..add((ByteData(4)..setUint32(0, data.length)).buffer.asUint8List())
    ..add(body)
    ..add((ByteData(4)..setUint32(0, _crc32(body))).buffer.asUint8List());
}

final Uint32List _crcTable = () {
  final table = Uint32List(256);
  for (var n = 0; n < 256; n++) {
    var c = n;
    for (var k = 0; k < 8; k++) {
      c = c & 1 == 1 ? 0xedb88320 ^ (c >> 1) : c >> 1;
    }
    table[n] = c;
  }
  return table;
}();

int _crc32(Uint8List bytes) {
  var c = 0xffffffff;
  for (final byte in bytes) {
    c = _crcTable[(c ^ byte) & 0xff] ^ (c >> 8);
  }
  return c ^ 0xffffffff;
}
