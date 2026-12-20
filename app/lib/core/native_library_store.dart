import 'native_library.dart';

/// Returned by the specific request, independently of the last UI notice.
enum NativeActionResult { confirmed, rejected, uncertain, interrupted }

/// Connection hints for operator review. They cannot prove physical identity.
typedef NativeEndpoint = ({
  Object owner,
  String driver,
  String address,
  String model,
  String name,
});

abstract interface class NativeLibraryStore {
  NativeLibraryVm? get nativeLibrary;
  String? get nativeStatus;
  String? get nativeNotice;
  bool get nativeBusy;
  bool get nativeLastConfirmed;
  bool get nativeWritable;
  Object get nativeContext;
  NativeEndpoint? get nativeEndpoint;
  Future<NativeActionResult> nativeAction(
      Map<String, dynamic> action, Object captured);
  void cancelNativeAction();
  bool get hasNativeFile;
  Future<void> importNativeFile();
  Future<void> exportNativeFile();
}
