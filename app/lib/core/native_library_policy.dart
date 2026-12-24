import 'native_library.dart';

/// Provider-specific descriptions of native operations. The fallback makes no
/// claim about file formats, readback, or the effects of an unfamiliar desk.
abstract class NativeLibraryPolicy {
  const NativeLibraryPolicy();

  // Stepping requires a read-only slot refresh and a provider that can
  // guard the last selection and the target's exact name and scope.
  bool get supportsSnapshotSteps => false;
  bool acceptsStepInventory(NativeLibraryVm view) => false;

  String get refreshTitle => 'Refresh snapshots?';
  String get refreshDescription =>
      'Ask the mixer for its snapshot list. Your current edits are not checked.';
  String get recallDescription => 'This can change live levels and routing.';
  String get replaceLabel => 'Replace';
  String replaceDescription(bool mixer) => mixer
      ? 'Replace this snapshot with the current mixer settings. What it holds is not checked.'
      : 'Overwrite this memory-only capture with current simulated fader, mute, pan and name values. No mixer file is made.';
  String deleteDescription(bool mixer) => mixer
      ? 'Delete this snapshot permanently. Refresh the list before the next change.'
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
      'Read the snapshot names and recall scopes from the mixer.';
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
      'Delete this mixer snapshot. It cannot be undone.';
}

class Dl32sNativeLibraryPolicy extends NativeLibraryPolicy {
  const Dl32sNativeLibraryPolicy();
  @override
  String get refreshTitle => 'Download current show?';
  @override
  String get refreshDescription =>
      'Download the saved show from the mixer and read its snapshot list. No file is saved here. Edits not saved on the mixer are not included.';
  @override
  String replaceDescription(bool mixer) => mixer
      ? 'Save the current mixer state over this position. The saved show is read back to check it. Safe channels are not checked.'
      : super.replaceDescription(mixer);
  @override
  String deleteDescription(bool mixer) => mixer
      ? 'Delete this snapshot permanently. Later positions move up. Refresh the list before the next change.'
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
