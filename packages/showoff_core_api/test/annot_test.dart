import 'dart:convert';

import 'package:showoff_core_api/showoff_core_api.dart';
import 'package:test/test.dart';

// JSON as `showoff-annot` writes it (serde, snake_case, tagged on `kind`,
// floats written with a decimal point, optional fields left out at their
// default). Shapes taken from the crate's types and its own pinned tests.
const _document = '''
{"version":1,"base":{"width_px":800,"height_px":600,"scale":2.0},
 "crop":{"x":10.0,"y":20.0,"w":300.0,"h":200.0},
 "objects":[
  {"id":1,"kind":"arrow","from":{"x":0.0,"y":0.0},"to":{"x":9.0,"y":9.0},
   "stroke":{"color":"#ff3b30ff","width":6.0},"head":"triangle","opacity":1.0},
  {"id":2,"kind":"arrow","from":{"x":0.0,"y":0.0},"to":{"x":9.0,"y":9.0},
   "stroke":{"color":"#ff3b30ff","width":6.0},"head":"open","tail":"triangle",
   "opacity":0.5},
  {"id":3,"kind":"line","from":{"x":1.0,"y":2.0},"to":{"x":3.0,"y":4.0},
   "stroke":{"color":"#000000ff","width":2.0},"opacity":1.0},
  {"id":4,"kind":"rectangle","rect":{"x":1.0,"y":2.0,"w":3.0,"h":4.0},
   "stroke":{"color":"#ff3b30ff","width":6.0},"fill":null,
   "corner_radius":0.0,"opacity":1.0},
  {"id":5,"kind":"ellipse","rect":{"x":1.0,"y":2.0,"w":3.0,"h":4.0},
   "stroke":{"color":"#ff3b30ff","width":6.0},"fill":"#0a84ff80",
   "opacity":1.0},
  {"id":6,"kind":"freehand","points":[{"x":1.0,"y":1.0},{"x":2.5,"y":3.0}],
   "stroke":{"color":"#ff3b30ff","width":6.0},"opacity":1.0},
  {"id":7,"kind":"text","origin":{"x":5.0,"y":5.0},"text":"Hi\\nthere",
   "font_size":32.0,"color":"#ff3b30ff","background":null,"opacity":1.0},
  {"id":8,"kind":"text","origin":{"x":5.0,"y":5.0},"text":"wrapped",
   "width":240.0,"font_size":32.0,"color":"#ff3b30ff",
   "background":"#ffffffff","opacity":1.0},
  {"id":9,"kind":"callout","rect":{"x":1.0,"y":2.0,"w":200.0,"h":80.0},
   "tip":{"x":0.0,"y":120.0},"text":"Look","font_size":24.0,
   "color":"#ffffffff","fill":"#ff3b30ff",
   "stroke":{"color":"#ffffffff","width":0.0},"corner_radius":10.0,
   "opacity":1.0},
  {"id":10,"kind":"step","center":{"x":40.0,"y":40.0},"radius":22.0,
   "fill":"#ff3b30ff","color":"#ffffffff","opacity":1.0},
  {"id":11,"kind":"highlight","rect":{"x":1.0,"y":2.0,"w":3.0,"h":4.0},
   "color":"#ffe600ff","opacity":1.0},
  {"id":12,"kind":"spotlight","rect":{"x":1.0,"y":2.0,"w":3.0,"h":4.0},
   "shape":"ellipse","corner_radius":0.0,"dim":0.6},
  {"id":13,"kind":"blur","rect":{"x":1.0,"y":2.0,"w":3.0,"h":4.0},
   "radius":12.0},
  {"id":14,"kind":"blur","rect":{"x":1.0,"y":2.0,"w":3.0,"h":4.0},
   "radius":12.0,"feather":8.0},
  {"id":15,"kind":"pixelate","rect":{"x":1.0,"y":2.0,"w":3.0,"h":4.0},
   "cell_size":12.0}
 ],
 "next_id":16}
''';

Object? _decode(String json) => jsonDecode(json);

void main() {
  test('a document round-trips the Rust JSON exactly', () {
    final json = _decode(_document)! as Map<String, Object?>;
    final doc = AnnotDocument.fromJson(json);
    expect(doc.objects.map((o) => o.shape.kind).toSet(), hasLength(12));
    expect(
      doc.objects.whereType<AnnotObject>().map((o) => o.shape),
      everyElement(isNot(isA<UnknownShape>())),
    );
    expect(_decode(jsonEncode(doc.toJson())), json);
    // Floats stay floats on the way out, as serde writes them.
    expect(jsonEncode(doc.toJson()), contains('"scale":2.0'));
  });

  test('missing style fields take the Rust defaults', () {
    final callout =
        AnnotShape.fromJson({
              'kind': 'callout',
              'rect': {'x': 0, 'y': 0, 'w': 10, 'h': 10},
              'tip': {'x': 0, 'y': 20},
              'text': '',
            })
            as CalloutShape;
    expect(callout.fontSize, 24);
    expect(callout.fill, AnnotColor.red);
    expect(callout.color, AnnotColor.white);
    expect(callout.stroke.width, 0);
    expect(callout.cornerRadius, 10);
    final step =
        AnnotShape.fromJson({
              'kind': 'step',
              'center': {'x': 1, 'y': 2},
            })
            as StepShape;
    expect(step.radius, 22);
    final arrow =
        AnnotShape.fromJson({
              'kind': 'arrow',
              'from': {'x': 0, 'y': 0},
              'to': {'x': 1, 'y': 1},
            })
            as ArrowShape;
    expect(arrow.head, ArrowHead.triangle);
    expect(arrow.tail, ArrowHead.none);
    expect(arrow.stroke, const Stroke());
    expect(arrow.toJson().containsKey('tail'), isFalse);
  });

  test('unknown keys and kinds survive a round trip', () {
    final json = {
      'version': 1,
      'base': {'width_px': 10, 'height_px': 10, 'scale': 1.0, 'hdr': true},
      'crop': null,
      'objects': [
        {
          'id': 1,
          'kind': 'step',
          'center': {'x': 1.0, 'y': 2.0},
          'radius': 22.0,
          'fill': '#ff3b30ff',
          'color': '#ffffffff',
          'opacity': 1.0,
          'in': 1.5,
          'keyframes': [
            {'t': 0},
          ],
        },
        {
          'id': 2,
          'kind': 'sticker',
          'emoji': 'x',
          'at': {'x': 1, 'y': 1},
        },
      ],
      'next_id': 3,
      'tracks': 2,
    };
    final doc = AnnotDocument.fromJson(json);
    expect(doc.objects[1].shape, isA<UnknownShape>());
    expect(doc.objects[1].shape.kind, 'sticker');
    expect(_decode(jsonEncode(doc.toJson())), json);
    // An edit to a shape keeps its unknown keys.
    final moved = doc.objects[0].shape.translate(1, 1);
    expect(moved.toJson()['in'], 1.5);
  });

  test('commands write the shapes the core pins', () {
    expect(
      jsonEncode(const EditCommand.move(3, 4, -2).toJson()),
      '{"kind":"move","id":3,"dx":4.0,"dy":-2.0}',
    );
    expect(
      jsonEncode(const EditCommand.setCrop(null).toJson()),
      '{"kind":"set_crop","crop":null}',
    );
    expect(jsonEncode(const EditCommand.clear().toJson()), '{"kind":"clear"}');
    for (final json in [
      '{"kind":"add","shape":{"kind":"step","center":{"x":40.0,"y":40.0},'
          '"radius":22.0,"fill":"#ff3b30ff","color":"#ffffffff",'
          '"opacity":1.0}}',
      '{"kind":"add","shape":{"kind":"blur","rect":{"x":0.0,"y":0.0,'
          '"w":9.0,"h":9.0},"radius":12.0},"index":0}',
      '{"kind":"update","id":3,"shape":{"kind":"highlight","rect":'
          '{"x":0.0,"y":0.0,"w":9.0,"h":9.0},"color":"#ffe600ff",'
          '"opacity":1.0}}',
      '{"kind":"remove","id":3}',
      '{"kind":"reorder","id":3,"index":0}',
      '{"kind":"set_crop","crop":{"x":0.0,"y":0.0,"w":100.0,"h":50.0}}',
    ]) {
      final decoded = _decode(json)! as Map<String, Object?>;
      expect(EditCommand.fromJson(decoded).toJson(), decoded, reason: json);
    }
  });

  test('EditState reads full and slim replies', () {
    final full = EditState.fromJson(
      _decode(
            '{"session":4,"id":"01J","revision":9,"document":$_document,'
            '"bounds":{"10":{"x":22.0,"y":22.0,"w":36.0,"h":36.0}},'
            '"step_numbers":{"10":1},"output_width_px":300,'
            '"output_height_px":200,"can_undo":true,"can_redo":false}',
          )!
          as Map<String, Object?>,
    );
    expect(full.isFull, isTrue);
    expect(full.bounds, {10: const PixelRect(22, 22, 36, 36)});
    expect(full.stepNumbers, {10: 1});
    expect(full.document!.crop, const PixelRect(10, 20, 300, 200));
    final slim = EditState.fromJson(
      _decode(
            '{"session":4,"id":"01J","revision":9,"output_width_px":800,'
            '"output_height_px":600,"can_undo":true,"can_redo":false,'
            '"touched":1,"touched_bounds":{"x":22.0,"y":22.0,"w":36.0,'
            '"h":36.0},"something_new":1}',
          )!
          as Map<String, Object?>,
    );
    expect(slim.isFull, isFalse);
    expect(slim.touched, 1);
    expect(slim.touchedBounds, const PixelRect(22, 22, 36, 36));
  });

  test('edit events decode', () {
    final changed =
        CoreEvent.fromWire('edit.changed', {
              'session': 4,
              'revision': 9,
              'can_undo': true,
              'can_redo': false,
            })
            as EditChanged;
    expect(changed.revision, 9);
    final closed =
        CoreEvent.fromWire('edit.closed', {'session': 4, 'id': '01J'})
            as EditClosed;
    expect(closed.id, '01J');
    expect(CoreErrorCode.fromWire('engine'), CoreErrorCode.engine);
  });

  test('estimated geometry follows showoff-annot', () {
    const arrow = ArrowShape(from: PixelPoint(0, 0), to: PixelPoint(100, 0));
    // Head 24 long (4 x 6), 12 wide each side.
    expect(arrow.estimatedBounds(), const PixelRect(-12, -12, 124, 24));
    expect(arrow.hit(const PixelPoint(50, 2), 0), isTrue);
    expect(arrow.hit(const PixelPoint(50, 10), 0), isFalse);
    expect(arrow.hit(const PixelPoint(95, 10), 0), isTrue);
    const open = RectangleShape(rect: PixelRect(0, 0, 100, 100));
    expect(open.hit(const PixelPoint(50, 50), 2), isFalse);
    expect(open.hit(const PixelPoint(1, 50), 0), isTrue);
    const text = TextShape(
      origin: PixelPoint(0, 0),
      text: 'abcd',
      fontSize: 10,
    );
    expect(text.estimatedBounds().w, closeTo(4 * 5.6, 1e-9));
    expect(text.estimatedBounds().h, closeTo(12.1, 1e-9));
    const free = FreehandShape(
      points: [PixelPoint(0, 0), PixelPoint(10, 20)],
      stroke: Stroke(width: 2),
    );
    final scaled = free.withBox(const PixelRect(0, 0, 20, 10));
    expect(scaled.points.last, const PixelPoint(20, 10));
  });
}
