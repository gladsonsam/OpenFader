import '../mixer/layout_file.dart';

/// A layout file someone chose, not used yet.
typedef PickedLayout = ({String name, LayoutFile file});

/// Moves the layout of the mixer page between devices and mixers.
abstract interface class LayoutFileStore {
  /// Why a layout cannot be saved or opened now.
  String? get unavailable;

  bool get hasPrevious;

  /// Whether this device has a share sheet for files.
  bool get canShare;

  /// Both return false when the person closed the dialog.
  Future<bool> save();
  Future<bool> share();

  /// Null when nothing was chosen. Throws a [StateError] in plain words when
  /// the file cannot be used. Changes nothing.
  Future<PickedLayout?> pick();

  /// Returns what to say: that it is open, and what this mixer does not have.
  Future<String> open(LayoutFile file);

  /// Swaps the present layout with the one from before.
  Future<void> goBack();
}
