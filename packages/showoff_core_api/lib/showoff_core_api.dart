/// The interface and DTOs every ShowOff front-end codes against.
///
/// Widgets depend on this package only. The real core
/// (`package:showoff_core`) and the in-memory fake
/// (`package:showoff_core_fake`) both implement [CoreApi].
library;

export 'src/annot.dart';
export 'src/core_api.dart';
export 'src/dto.dart';
