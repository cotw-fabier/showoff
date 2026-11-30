import 'package:showoff_core_api/showoff_core_api.dart';

/// One edit op the fake received, for tests to read back.
typedef EditCall = ({
  String op,
  int session,
  EditCommand? command,
  int? gesture,
});

class _Entry {
  _Entry(this.before, this.gesture);

  final AnnotDocument before;
  int? gesture;
}

/// An edit session in memory: the document, its undo history (the same
/// rules as `showoff_annot::History`) and a revision counter. It cannot
/// render; bounds and hit tests are `showoff-annot`'s estimates.
class FakeEditSession {
  /// Opens a session on [document].
  FakeEditSession(this.session, this.id, this.document);

  /// The session number.
  final int session;

  /// The capture.
  final String id;

  /// The document now.
  AnnotDocument document;

  /// Counts the changes, from 0.
  int revision = 0;

  /// The texture attached last, if any.
  int? texture;

  final _undo = <_Entry>[];
  final _redo = <AnnotDocument>[];

  static const _limit = 200;

  /// Whether there is a step to undo.
  bool get canUndo => _undo.isNotEmpty;

  /// Whether there is a step to redo.
  bool get canRedo => _redo.isNotEmpty;

  /// The state as the core replies it; [full] adds the document.
  EditState state({bool full = true, int? touched}) {
    final out = document.outputRect;
    final bounds = {
      for (final o in document.objects) o.id: o.shape.estimatedBounds(),
    };
    return EditState(
      session: session,
      id: id,
      revision: revision,
      document: full ? document : null,
      bounds: full ? bounds : null,
      stepNumbers: full ? document.stepNumbers() : null,
      outputWidthPx: out.w.round().clamp(1, 1 << 31),
      outputHeightPx: out.h.round().clamp(1, 1 << 31),
      canUndo: canUndo,
      canRedo: canRedo,
      touched: touched,
      touchedBounds: touched == null ? null : bounds[touched],
    );
  }

  /// Applies [command]; see `History::apply_in_gesture`.
  EditState apply(EditCommand command, int? gesture) {
    final (next, touched) = applyCommand(document, command);
    if (next != document) {
      final joins =
          gesture != null &&
          _redo.isEmpty &&
          _undo.lastOrNull?.gesture == gesture;
      if (!joins) {
        _undo.add(_Entry(document, gesture));
        if (_undo.length > _limit) _undo.removeAt(0);
      }
      _redo.clear();
      document = next;
      revision++;
    }
    return state(full: gesture == null, touched: touched);
  }

  /// Ends the current gesture.
  EditState endGesture() {
    _undo.lastOrNull?.gesture = null;
    return state();
  }

  /// Undoes one step.
  EditState undo() {
    final e = _undo.isEmpty ? null : _undo.removeLast();
    if (e != null) {
      final after = document;
      document = e.before.copyWith(
        nextId: e.before.nextId > after.nextId ? e.before.nextId : after.nextId,
      );
      _redo.add(after);
      revision++;
    }
    return state();
  }

  /// Redoes one step.
  EditState redo() {
    final d = _redo.isEmpty ? null : _redo.removeLast();
    if (d != null) {
      final before = document;
      document = d.copyWith(
        nextId: d.nextId > before.nextId ? d.nextId : before.nextId,
      );
      _undo.add(_Entry(before, null));
      revision++;
    }
    return state();
  }

  /// Clears the objects and the crop as one step.
  EditState revert() {
    _undo.lastOrNull?.gesture = null;
    final next = document.copyWith(objects: const [], noCrop: true);
    if (next != document) {
      _undo.add(_Entry(document, null));
      _redo.clear();
      document = next;
      revision++;
    }
    return state();
  }

  /// The objects under [p], topmost first.
  List<int> hitTest(PixelPoint p, double tolerance) => [
    for (final o in document.objects.reversed)
      if (o.shape.hit(p, tolerance)) o.id,
  ];
}

CoreException _refused(String why) =>
    CoreException(CoreErrorCode.invalidArgument, 'edit.apply: $why');

/// [command] applied to [doc], with the id it touched; throws
/// `invalid_argument` where `Document::apply` refuses.
(AnnotDocument, int?) applyCommand(AnnotDocument doc, EditCommand command) {
  final objects = [...doc.objects];
  int indexOf(int id) {
    final i = doc.indexOf(id);
    if (i < 0) throw _refused('no object with id $id');
    return i;
  }

  switch (command) {
    case AddCommand(:final shape, :final index):
      _validate(shape);
      final at = index ?? objects.length;
      if (at < 0 || at > objects.length) {
        throw _refused('index $at is out of range for ${objects.length}');
      }
      final id = doc.nextId;
      objects.insert(at, AnnotObject(id, shape));
      return (doc.copyWith(objects: objects, nextId: id + 1), id);
    case UpdateCommand(:final id, :final shape):
      _validate(shape);
      objects[indexOf(id)] = AnnotObject(id, shape);
      return (doc.copyWith(objects: objects), id);
    case MoveCommand(:final id, :final dx, :final dy):
      if (!dx.isFinite || !dy.isFinite) {
        throw _refused('coordinates must be finite');
      }
      final i = indexOf(id);
      objects[i] = AnnotObject(id, objects[i].shape.translate(dx, dy));
      return (doc.copyWith(objects: objects), id);
    case RemoveCommand(:final id):
      objects.removeAt(indexOf(id));
      return (doc.copyWith(objects: objects), id);
    case ReorderCommand(:final id, :final index):
      final i = indexOf(id);
      if (index < 0 || index >= objects.length) {
        throw _refused('index $index is out of range for ${objects.length}');
      }
      objects.insert(index, objects.removeAt(i));
      return (doc.copyWith(objects: objects), id);
    case SetCropCommand(:final crop):
      if (crop == null) return (doc.copyWith(noCrop: true), null);
      final fitted = fitCrop(doc.base, crop);
      if (fitted == null) throw _refused('the crop does not overlap the image');
      return (doc.copyWith(crop: fitted), null);
    case ClearCommand():
      return (doc.copyWith(objects: const []), null);
  }
}

/// [crop] rounded to whole pixels and clipped to the image, or null.
PixelRect? fitCrop(BaseImage base, PixelRect crop) {
  if (![crop.x, crop.y, crop.w, crop.h].every((v) => v.isFinite)) return null;
  final c = crop.normalized();
  final whole = PixelRect.fromEdges(
    c.x.roundToDouble(),
    c.y.roundToDouble(),
    c.right.roundToDouble(),
    c.bottom.roundToDouble(),
  );
  return whole.intersect(base.rect);
}

const _units = {'opacity', 'dim'};
const _sizes = {
  'width', 'radius', 'font_size', 'corner_radius', 'cell_size', 'feather', //
};

void _validate(AnnotShape shape) {
  void walk(Object? value, String? key) {
    switch (value) {
      case num():
        if (!value.isFinite) throw _refused('coordinates must be finite');
        if (_units.contains(key) && (value < 0 || value > 1)) {
          throw _refused('$key must be between 0 and 1');
        }
        if (_sizes.contains(key) && value < 0) {
          throw _refused('$key must not be negative');
        }
      case Map():
        for (final MapEntry(:key, :value) in value.entries) {
          walk(value, key as String);
        }
      case List():
        for (final v in value) {
          walk(v, null);
        }
    }
  }

  if (shape is UnknownShape) throw _refused('unknown kind ${shape.kind}');
  walk(shape.toJson(), null);
}
