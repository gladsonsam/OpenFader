import 'mixer_file.dart';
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
  /// Reads the settings of [kind] from the mixer and asks where to save them.
  /// What to tell, or null when the person closed the dialog. This and the
  /// ones below throw a sentence for the person.
  Future<String?> exportMixerFile(NativeArchiveKind kind, {int? slot});

  /// The open mixer, if this device may change all of it.
  MixerIdentity writableMixer();

  /// Null when the person closed the dialog.
  Future<PickedMixerFile?> pickMixerFile();

  /// What the import replaces is kept on this device first.
  Future<String> importMixerFile(PickedMixerFile file);

  /// What imports to this kind of mixer replaced, newest first.
  List<MixerFileBackup> get mixerFileBackups;

  /// Changes nothing when [mixer] is not the open one any more.
  Future<String> putBackMixerFile(MixerFileBackup backup, MixerIdentity mixer);
  bool get hasNativeFile;
  Future<void> importNativeFile();
  Future<void> exportNativeFile();
}
