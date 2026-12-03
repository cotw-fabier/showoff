import 'package:flutter_test/flutter_test.dart';
import 'package:showoff_core_api/showoff_core_api.dart';
import 'package:showoff_flutter/features/editor/editor_controller.dart';
import 'package:showoff_flutter/features/editor/selection_geometry.dart';

void main() {
  const frame = PixelRect(0, 0, 100, 50);

  group('resizeEdges', () {
    test('a corner moves its two edges', () {
      expect(resizeEdges(frame, Handle.bottomRight, 20, 10), (
        l: 0.0,
        t: 0.0,
        r: 120.0,
        b: 60.0,
      ));
      expect(resizeEdges(frame, Handle.topLeft, 10, 5), (
        l: 10.0,
        t: 5.0,
        r: 100.0,
        b: 50.0,
      ));
    });

    test('Shift keeps the proportion, the larger factor wins', () {
      expect(resizeEdges(frame, Handle.bottomRight, 100, 0, keepRatio: true), (
        l: 0.0,
        t: 0.0,
        r: 200.0,
        b: 100.0,
      ));
      // An edge handle scales the other side about its middle.
      expect(resizeEdges(frame, Handle.right, 100, 0, keepRatio: true), (
        l: 0.0,
        t: -25.0,
        r: 200.0,
        b: 75.0,
      ));
    });

    test('Option scales from the centre', () {
      expect(resizeEdges(frame, Handle.bottomRight, 10, 10, fromCenter: true), (
        l: -10.0,
        t: -10.0,
        r: 110.0,
        b: 60.0,
      ));
      expect(
        resizeEdges(
          frame,
          Handle.topLeft,
          -50,
          0,
          fromCenter: true,
          keepRatio: true,
        ),
        (l: -50.0, t: -25.0, r: 150.0, b: 75.0),
      );
    });
  });

  group('scaleShape', () {
    final map = FrameMap(frame, (l: 0, t: 0, r: 200, b: 100));

    test('geometry scales, stroke width does not', () {
      const line = LineShape(
        from: PixelPoint(10, 10),
        to: PixelPoint(50, 40),
        stroke: Stroke(width: 4),
      );
      final out = scaleShape(line, line.estimatedBounds(), map) as LineShape;
      expect(out.from, const PixelPoint(20, 20));
      expect(out.to, const PixelPoint(100, 80));
      expect(out.stroke.width, 4);

      const ink = FreehandShape(points: [PixelPoint(0, 0), PixelPoint(10, 20)]);
      expect(
        (scaleShape(ink, ink.estimatedBounds(), map) as FreehandShape).points,
        const [PixelPoint(0, 0), PixelPoint(20, 40)],
      );

      const callout = CalloutShape(
        rect: PixelRect(10, 10, 20, 10),
        tip: PixelPoint(15, 40),
        text: 'Hi',
      );
      final c =
          scaleShape(callout, callout.estimatedBounds(), map) as CalloutShape;
      expect(c.rect, const PixelRect(20, 20, 40, 20));
      expect(c.tip, const PixelPoint(30, 80));
      expect(c.fontSize, callout.fontSize);
    });

    test('a blur keeps its radius; a text and a step keep their size', () {
      const blur = BlurShape(rect: PixelRect(10, 10, 20, 20), radius: 12);
      final out = scaleShape(blur, blur.estimatedBounds(), map) as BlurShape;
      expect(out.rect, const PixelRect(20, 20, 40, 40));
      expect(out.radius, 12);

      const text = TextShape(
        origin: PixelPoint(10, 10),
        text: 'Hello',
        width: 40,
        fontSize: 24,
      );
      final t = scaleShape(text, text.estimatedBounds(), map) as TextShape;
      expect(t.fontSize, 24);
      expect(t.origin, const PixelPoint(20, 20));
      expect(t.width, 80);

      const step = StepShape(center: PixelPoint(30, 20));
      final s = scaleShape(step, step.estimatedBounds(), map) as StepShape;
      expect(s.center, const PixelPoint(60, 40));
      expect(s.radius, step.radius);
    });
  });

  test('touches counts a marquee of zero height', () {
    expect(touches(frame, const PixelRect(-10, 20, 30, 0)), isTrue);
    expect(touches(frame, const PixelRect(101, 0, 10, 10)), isFalse);
  });
}
