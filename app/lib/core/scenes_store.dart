import 'package:flutter/foundation.dart';
import '../engine.dart' show NativeSnapshotsVm;
import 'layer_action.dart';
import 'native_library.dart';
import 'native_library_store.dart';

class SceneEntryVm {
  final int number;
  final String name;
  final bool current;

  const SceneEntryVm({
    required this.number,
    required this.name,
    this.current = false,
  });
}

/// A channel or mix that a show can leave as it is. A linked pair is one.
typedef ProtectedStrip = ({List<String> keys, String label, bool chosen});

typedef LocalRecallNotice = ({String text, bool pending, bool warning});

/// Asked before every full recall, wherever it is started.
String recallTitle(String target) => 'Recall $target?';
String sceneTarget(String name, String? show) => '“$name” in “$show”';
String snapshotTarget(int number, String name) =>
    '${number.toString().padLeft(3, '0')} · $name';
const recallDetail =
    'Changes live levels and routing, also on locked strips.';
const recallLabel = 'Recall';

/// How long the levels can take on a full recall, in ms.
const usualFade = 400;
const recallFades = [
  (0, 'At once'),
  (usualFade, '0.4 s'),
  (1000, '1 s'),
  (2000, '2 s'),
  (5000, '5 s'),
  (10000, '10 s'),
];

extension RecallNote on ScenesStore {
  /// What a full recall can do, for the question before it. [show] is null for
  /// a snapshot, which changes everything.
  String recallNote([String? show]) {
    final ms = fadeMs;
    final kept = show == null ? 0 : protectedIn(show);
    return [
      recallDetail,
      if (kept == 1) '1 protected channel stays as it is.',
      if (kept > 1) '$kept protected channels stay as they are.',
      if (ms != null && ms > usualFade) 'Levels move in ${ms ~/ 1000} s.',
    ].join('\n');
  }
}

// Implemented by the shell over the engine or a fixture sim.
abstract class ScenesStore extends ChangeNotifier
    implements NativeLibraryStore {
  /// Which strip this is, whatever its name, such as "Ch 5".
  String placeOf(String key);
  @override
  NativeLibraryVm? get nativeLibrary => null;
  @override
  String? get nativeStatus => null;
  @override
  String? get nativeNotice => null;
  @override
  bool get nativeBusy => false;
  @override
  bool get nativeLastConfirmed => false;
  @override
  bool get nativeWritable => false;
  @override
  Object get nativeContext => actionContext;
  @override
  NativeEndpoint? get nativeEndpoint => null;
  @override
  Future<NativeActionResult> nativeAction(
      Map<String, dynamic> action, Object captured) async =>
      NativeActionResult.rejected;
  @override
  void cancelNativeAction() {}
  List<SceneEntryVm> get entries;
  List<String> get shows;
  List<String> get showScenes;
  bool get showOrderSupported => false;

  /// The scene of the open show that was recalled here last, and the ones
  /// around it. Without one the show starts at its first scene. There is
  /// nothing after the last scene and nothing before the first.
  String? get lastScene => null;
  String? get nextScene => null;
  String? get previousScene => null;
  bool get canDeleteEmptyShow => false;
  bool get busy;
  String? get libraryDescription => online ? null : 'Read only';
  bool get showLibraryActions => online;

  /// Whether the full recall and what belongs to it are there. As
  /// [showLibraryActions], they stay while they cannot be used for a moment.
  bool get showRecall => canRecall;

  /// Why the saved shows and snapshots cannot be read at all.
  String? get libraryProblem => null;

  /// Why nothing can be changed or recalled for the moment.
  String? get heldReason => null;
  bool get canBrowseShows => online && !busy && shows.isNotEmpty;
  String? get show; // active show for capture/recall, null = numbered only
  bool get online;
  bool get canRecall => online;

  /// Whether single settings of a scene can be recalled on this mixer.
  bool get selectiveRecallOffered => true;
  String? get fullRecallUnavailable => 'Unavailable';

  /// How long the levels take, in ms. Null where that cannot be chosen.
  int? get fadeMs => null;
  void setFade(int ms) {}

  /// What the open show can leave as it is on a recall. Empty where that
  /// cannot be chosen.
  List<ProtectedStrip> get protectable => const [];

  /// How many of them [show] leaves as they are on this mixer.
  int protectedIn(String show) => 0;

  /// The open show on this mixer, for [protect].
  Object? get protectedShow => null;

  /// Takes the strips in [changes] into what [show] leaves as it is, or out of
  /// it. What others changed in it meanwhile stays.
  void protect(Map<String, bool> changes, Object show) {}

  LocalRecallNotice? get recallNotice => null;
  void dismissRecallNotice() {}
  bool get canStopRecall => false;
  void stopRecall() {}

  /// Optional passive surface. Stores without native support remain honest.
  NativeSnapshotsVm get nativeSnapshots =>
      const NativeSnapshotsVm.unsupported();

  // Validation rejects stale targets without sending.
  Object get actionContext;
  bool validateActionContext(Object captured);
  bool captureWillOverwrite(String name, {required String inShow});
  Future<SceneRecallMenu> sceneControls(String name, Object captured, {int? number}) =>
      Future.value(const SceneRecallMenu.disabled());

  void save(String name);
  void recall(int number);
  void rename(int number, String name);
  void remove(int number);
  void clearAll();
  void selectShow(String show, Object captured);
  void captureShow(String name, {required String inShow});
  void recallShow(String name);
  void moveScene(String name, int index, Object captured);
  void deleteShow(String name);
  void deleteEmptyShow(String show, Object captured) {}
}
