/// Raw `@Native` bindings to the C ABI. Private to this package: no `Pointer`
/// reaches the public API.
///
/// Only `soAbiVersion` is a leaf call. The rest take a lock that core worker
/// threads also take, and none is on a hot path.
library;

import 'dart:ffi';

import 'package:ffi/ffi.dart';

const _asset = 'package:showoff_core/showoff_core_ffi';

/// `so_abi_version`.
@Native<Uint32 Function()>(
  symbol: 'so_abi_version',
  assetId: _asset,
  isLeaf: true,
)
external int soAbiVersion();

/// `so_core_init`: creates the core, idempotently. The config is JSON,
/// `{"data_dir"?: string}`.
@Native<Int32 Function(Pointer<Uint8>, Size)>(
  symbol: 'so_core_init',
  assetId: _asset,
)
external int soCoreInit(Pointer<Uint8> configJson, int len);

/// `so_init_dart`.
@Native<Int32 Function(Pointer<Void>)>(symbol: 'so_init_dart', assetId: _asset)
external int soInitDart(Pointer<Void> postCObject);

/// `so_attach_dart_port`.
@Native<Int32 Function(Int64, Pointer<Uint32>)>(
  symbol: 'so_attach_dart_port',
  assetId: _asset,
)
external int soAttachDartPort(int port, Pointer<Uint32> outSink);

/// `so_detach`.
@Native<Int32 Function(Uint32)>(symbol: 'so_detach', assetId: _asset)
external int soDetach(int sink);

/// `so_call`.
@Native<Int32 Function(Uint32, Uint64, Uint32, Pointer<Uint8>, Size)>(
  symbol: 'so_call',
  assetId: _asset,
)
external int soCall(
  int sink,
  int requestId,
  int op,
  Pointer<Uint8> payload,
  int len,
);

/// `so_last_error`.
@Native<Pointer<Utf8> Function()>(symbol: 'so_last_error', assetId: _asset)
external Pointer<Utf8> soLastError();

/// `so_free_string`.
@Native<Void Function(Pointer<Utf8>)>(symbol: 'so_free_string', assetId: _asset)
external void soFreeString(Pointer<Utf8> string);
