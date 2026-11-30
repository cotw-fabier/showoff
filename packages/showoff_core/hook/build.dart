// Builds rust/crates/showoff-ffi and bundles it as the code asset
// `package:showoff_core/showoff_core_ffi`.

import 'package:code_assets/code_assets.dart';
import 'package:hooks/hooks.dart';
import 'package:native_toolchain_rust/native_toolchain_rust.dart';

/// The app's macOS minimum (spec section 3). Keep in step with
/// `MACOSX_DEPLOYMENT_TARGET` in showoff_flutter/macos.
const _macOSMajor = 26;

void main(List<String> args) async {
  await build(args, (input, output) async {
    if (!input.config.buildCodeAssets) return;
    final code = input.config.code;
    await RustBuilder(
      assetName: 'showoff_core_ffi',
      cratePath: '../../rust/crates/showoff-ffi',
      extraCargoEnvironmentVariables: {
        // Without this the C in dependencies is compiled for the SDK's own
        // version while rustc links for its default.
        if (code.targetOS == OS.macOS)
          'MACOSX_DEPLOYMENT_TARGET': '$_macOSMajor.0',
      },
    ).run(input: input, output: output);
  });
}
