import 'package:flutter/foundation.dart';
import 'destination_controls.dart';

class RouteStrip {
  final int strip;
  final String id;
  final String name;
  final String src;
  final (String, int)? sourceKey;
  bool isRoutedFrom(RouteSrcTile source) =>
      sourceKey == (source.group, source.index);
  final String? tapLabel;
  // The same mode index can select a different local source on every row.
  final List<RouteSrcTile> modes;
  final bool hasOptions;
  String get sourceDetail => tapLabel == null ? src : '$src · $tapLabel';

  const RouteStrip({
    required this.strip,
    required this.id,
    required this.name,
    required this.src,
    required this.sourceKey,
    this.tapLabel,
    this.modes = const [],
    this.hasOptions = true,
  });
}

class RouteSrcTile {
  final String label;
  final String? batchLabel;
  final String group;
  final int index;
  final bool current;
  final bool mode;

  /// What the mixer starts with, among the modes of a strip.
  final bool normal;
  final String? operationKey;

  const RouteSrcTile({
    required this.label,
    required this.group,
    required this.index,
    this.batchLabel,
    this.operationKey,
    this.current = false,
    this.mode = false,
    this.normal = false,
  });
}

class RoutePatchTarget {
  final String key, label;
  final bool clearable;
  const RoutePatchTarget(this.key, this.label, this.clearable);
}

class RouteChange {
  final RouteStrip destination;
  final RouteSrcTile source;
  final String guard;
  const RouteChange(this.destination, this.source, this.guard);
  bool get changes => !destination.isRoutedFrom(source);
}

class RouteProgress {
  final int applied;
  final String? issue;
  const RouteProgress(this.applied, [this.issue]);
}

// Implemented by the shell over the engine or a fixture sim.
abstract class RoutingStore extends ChangeNotifier {
  List<RouteStrip> get strips;
  List<RoutePatchTarget> get targets;
  String get target;
  bool get canClear;
  String? get operationKey;
  void selectTarget(String target);
  String groupLabel(String group);
  List<String> get groups;
  String get group;
  int? get selectedStrip;
  String get selectedName;

  List<RouteSrcTile> get srcTiles;
  List<RouteSrcTile> get allSrcTiles => srcTiles;
  bool get routingSupported;

  /// The mixer has not told what it can route yet.
  bool get loading => false;

  /// Why the selected plane has nothing to route on this mixer.
  String? get unavailableReason => null;
  bool get isModeSelector;
  bool get canPatch => routingSupported;
  int get controlAccessEpoch => 0;
  // Provider-owned routing controls for the selected destination. Opaque
  // descriptors: surface == 'routing' and target == selected destination id.
  List<DestinationControlVm> get routingControls => [
        ?tapControl,
      ];
  bool routingControlIsCurrent(DestinationControlVm control) =>
      control == tapControl && tapIsCurrent(control);
  Future<String?> setRoutingControl(
          DestinationControlVm control, double value) async =>
      control == tapControl
          ? setTapControl(control, value)
          : 'Routing is not available now.';
  DestinationControlVm? get tapControl => null;
  bool tapIsCurrent(DestinationControlVm control) => false;
  Future<String?> setTapControl(
          DestinationControlVm control, double value) async =>
      'The tap point is not available now.';

  void selectStrip(int strip);

  /// Whether the change was sent. False when it is not allowed any more.
  bool patch(RouteSrcTile tile);
  bool clearPatch(int strip, {String? operationKey});
  List<RouteChange>? planMappings(List<(int, RouteSrcTile)> mappings);
  bool planIsCurrent(List<RouteChange> plan);
  Future<RouteProgress> applyPlan(List<RouteChange> plan,
      {required bool Function() stopped,
      required ValueChanged<int> onProgress});
}
