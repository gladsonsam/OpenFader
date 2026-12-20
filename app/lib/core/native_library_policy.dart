import 'native_library.dart';

/// Provider-specific descriptions of native operations. The fallback makes no
/// claim about file formats, readback, or the effects of an unfamiliar desk.
abstract class NativeLibraryPolicy {
  const NativeLibraryPolicy();

  // Stepping requires a read-only slot refresh and a provider that can
  // guard the last selection and the target's exact name and scope.
  bool get supportsSnapshotSteps => false;
  bool acceptsStepInventory(NativeLibraryVm view) => false;

  String get refreshTitle => 'Refresh provider reports?';
  String get refreshDescription =>
      'Request the current provider library reports. Current mixer edits and restoration are not verified.';
  String get recallDescription => 'This can change live levels and routing.';
  String get replaceLabel => 'Replace';
  String replaceDescription(bool mixer) => mixer
      ? 'Replace this provider snapshot with current mixer settings. Coverage and audio state are not verified. No automatic retry.'
      : 'Overwrite this memory-only capture with current simulated fader, mute, pan and name values. No native file is created.';
  String deleteDescription(bool mixer) => mixer
      ? 'Delete this provider snapshot permanently. Refresh before another operation. No automatic retry.'
      : 'Delete this memory-only simulated strip capture? It cannot be undone.';
}

class XairNativeLibraryPolicy extends NativeLibraryPolicy {
  const XairNativeLibraryPolicy();

  @override
  bool get supportsSnapshotSteps => true;

  @override
  bool acceptsStepInventory(NativeLibraryVm view) {
    final last = view.guard['last_slot'];
    final reserved = view.guard['restricted_slots'];
    // Only the ordinary, contiguous rows preceding the protected last
    // position can be stepped. Never consult a private slot review here.
    return view.authority == 'mixer' &&
        view.connected &&
        view.readOnlyRefresh &&
        view.supports('recall') &&
        last is int && last >= 1 && last <= view.capacity &&
        reserved is List && reserved.length == 1 &&
        reserved.single['slot'] == view.capacity &&
        view.slots.length == view.capacity - 1 &&
        view.slots.indexed.every((item) =>
            item.$2['slot'] == item.$1 + 1 &&
            item.$2['write_warning'] == null &&
            item.$2['needs_review'] != true &&
            view.hasScope(item.$2));
  }

  @override
  String get refreshTitle => 'Read snapshot names and scopes?';
  @override
  String get refreshDescription =>
      'Read snapshot names and recall scopes reported by the mixer.';
  @override
  String get recallDescription =>
      'Levels and routing may change. Stored FX paths can’t be checked for feedback.';
  @override
  String get replaceLabel => 'Save to slot';
  @override
  String replaceDescription(bool mixer) =>
      'Save current mixer settings to this slot, replacing its contents. The mixer’s snapshot scope applies.';
  @override
  String deleteDescription(bool mixer) =>
      'Delete this mixer snapshot. Refresh the slot names before another change.';
}

class Dl32sNativeLibraryPolicy extends NativeLibraryPolicy {
  const Dl32sNativeLibraryPolicy();
  @override
  String get refreshTitle => 'Download current show?';
  @override
  String get refreshDescription =>
      'Download and inspect the stored-show ZIP. This does not save a file or certify current unsaved edits or native restoration. The stored snapshot index is refreshed; current edits remain unverified.';
  @override
  String replaceDescription(bool mixer) => mixer
      ? 'Store current mixer state over this user position. The provider verifies stored files by readback. Current-edit coverage and safes remain unverified. No automatic retry.'
      : super.replaceDescription(mixer);
  @override
  String deleteDescription(bool mixer) => mixer
      ? 'Delete this stored snapshot permanently. Later native positions compact; refresh before another operation. No automatic retry.'
      : super.deleteDescription(mixer);
}

class GenericNativeLibraryPolicy extends NativeLibraryPolicy {
  const GenericNativeLibraryPolicy();
}

NativeLibraryPolicy nativeLibraryPolicy(Object? provider) => switch (provider) {
      'xair' => const XairNativeLibraryPolicy(),
      'dl32s' => const Dl32sNativeLibraryPolicy(),
      _ => const GenericNativeLibraryPolicy(),
    };
