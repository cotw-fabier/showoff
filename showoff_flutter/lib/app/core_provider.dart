import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:showoff_core_api/showoff_core_api.dart';

/// The core. Overridden in `main` with the real one and in tests with the
/// fake; nothing below this imports `package:showoff_core`.
final coreProvider = Provider<CoreApi>(
  (ref) => throw UnimplementedError('coreProvider must be overridden'),
);
