// Bindings to the Rust cdylib built by hook/build.dart (native asset id
// `package:flutter_windows/src/hello_ffi.dart`).
import 'dart:ffi';

import 'package:ffi/ffi.dart';

@Native<Int32 Function(Int32, Int32)>(symbol: 'spike_add')
external int spikeAdd(int a, int b);

@Native<Pointer<Utf8> Function()>(symbol: 'spike_hello')
external Pointer<Utf8> _spikeHello();

String spikeHello() => _spikeHello().toDartString();
