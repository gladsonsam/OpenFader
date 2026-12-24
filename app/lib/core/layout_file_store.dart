import '../mixer/layout_file.dart';
import '../mixer/layout_setups.dart';
import '../mixer/start_layout.dart';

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

  /// How a layout or a setup of another mixer fits this one, to say before it
  /// is used. Null when all of it is here as it was.
  String? fitOf(LayoutFile file);

  /// The mixer that is open, to ask about before one of these two.
  String get mixer;

  /// Returns what to say: that it is open, and what this mixer does not have.
  /// Changes nothing when [on] is not the mixer that is open now.
  Future<String> open(LayoutFile file, {required String on});

  /// Replaces the layout with one to start from. [on] as for [open].
  Future<void> startFrom(StartLayout start, {required String on});

  /// Swaps the present layout with the one from before.
  Future<void> goBack();

  /// Layouts under a name for the mixer that is open, to switch between.
  /// A change always belongs to the one in use.
  List<LayoutSetup> get setups;

  /// The id of the one in use.
  String get setup;
  Future<void> useSetup(LayoutSetup setup);

  /// Adds a copy of the present layout and uses it.
  Future<void> addSetup(String name);
  Future<void> renameSetup(LayoutSetup setup, String name);
  Future<void> deleteSetup(LayoutSetup setup);

  /// All of them with their layouts, for a backup.
  List<LayoutSetup> get backupSetups;

  /// Adds setups of a backup beside the present ones.
  Future<void> addSetups(List<LayoutSetup> setups);

  /// Kept by themselves before each change, newest first.
  List<LayoutBackup> get backups;
}
