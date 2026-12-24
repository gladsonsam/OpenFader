// Shell adapter: provider routing contract. The shell owns polling.
import 'dart:convert';

import 'package:flutter/foundation.dart' show ValueChanged;

import '../core/access_limits.dart';
import '../core/destination_controls.dart';
import '../core/mixer_provider_policy.dart';
import '../core/routing_access.dart';
import '../core/routing_store.dart';
import 'store_adapter.dart';

class ShellRoutingStore extends ShellStoreAdapter implements RoutingStore {
  ShellRoutingStore(super.app);

  List _list(Object? value) => value is List ? value : const [];

  /// Without those that have nothing to route on this mixer, as long as there
  /// are others.
  List<Map> get _planes {
    final all = [
      for (final p in _list(engine.routingCaps['planes']))
        if (p is Map && p['key'] is String && p['label'] is String) p,
    ];
    final open = all.where((p) => p['unavailable'] == null).toList();
    return open.isEmpty ? all : open;
  }

  Map? get _plane => _planes.where((p) => p['key'] == target).firstOrNull;
  List<Map> get _destinations => [
        for (final d in _list(_plane?['destinations']))
          if (d is Map &&
              d['id'] is String &&
              d['key'] is String &&
              d['label'] is String &&
              d['target'] is String &&
              d['strip'] is int &&
              (d['strip'] as int) >= 0 &&
              engine.hasConnector(d['strip'] as int))
            d,
      ];
  Map? _destination(int? strip) =>
      _destinations.where((d) => d['strip'] == strip).firstOrNull;
  Map? get _selected => _destination(_sel);
  List<Map> get _groups => _sourceGroups(_selected ?? _destinations.firstOrNull);
  List<Map> _sourceGroups(Map? destination) => [
        for (final g in _list(destination?['source_groups']))
          if (g is Map &&
              g['key'] is String &&
              g['label'] is String &&
              g['count'] is int &&
              (g['count'] as int) > 0 &&
              (g['count'] as int) <= 255)
            g,
      ];
  String _target = '';
  final String _group = '';
  int? _sel;
  String? _selection;
  int _sequence = 0;
  @override
  String? get operationKey => _selection;

  @override
  List<RoutePatchTarget> get targets => [
        for (final p in _planes)
          RoutePatchTarget(p['key'] as String, p['label'] as String, false),
      ];
  @override
  String get target => targets.any((t) => t.key == _target)
      ? _target
      : targets.firstOrNull?.key ?? '';
  @override
  bool get routingSupported =>
      engine.routingCaps['supported'] == true && _planes.isNotEmpty;

  @override
  bool get loading => !engine.capsReady;

  @override
  String? get unavailableReason => _plane?['unavailable'] as String?;

  @override
  bool get isModeSelector {
    final groups = _destinations.expand(_sourceGroups);
    return groups.isNotEmpty && groups.every((g) => g['mode'] == true);
  }

  @override
  int get controlAccessEpoch => app.controlAccessEpoch;

  // Route and destination frames arrive separately. Do not combine a new
  // port with an old tap while a provider's shared guard is out of sync.
  List<DestinationControlVm>? _controlsFor(Map destination, Map? route) {
    final policy = mixerProviderPolicy(engine.driver);
    final controls = <DestinationControlVm>[];
    for (final control in engine.destinationControls) {
      if (control.target != destination['id'] || control.surface != 'routing') {
        continue;
      }
      if (!policy.routingControlMatches(control, route?['guard'])) return null;
      controls.add(control);
    }
    return List.unmodifiable(controls);
  }

  @override
  List<DestinationControlVm> get routingControls {
    final destination = _selected;
    if (destination == null) return const [];
    return _controlsFor(destination, _route(destination)) ?? const [];
  }

  @override
  bool routingControlIsCurrent(DestinationControlVm control) =>
      canPatch &&
      routingControls.contains(control) &&
      app.destinationControlIsCurrent(control);

  @override
  Future<String?> setRoutingControl(
          DestinationControlVm control, double value) =>
      routingControlIsCurrent(control)
          ? app.setDestinationControl(control, value)
          : Future.value('The routing changed. Open this again.');

  @override
  DestinationControlVm? get tapControl {
    return routingControls.where((control) => control.id == 'tap').firstOrNull;
  }

  @override
  bool tapIsCurrent(DestinationControlVm control) =>
      control.id == 'tap' && routingControlIsCurrent(control);

  @override
  Future<String?> setTapControl(DestinationControlVm control, double value) =>
      control.id == 'tap'
          ? setRoutingControl(control, value)
          : Future.value('The tap point is not available now.');

  Map? _route(Map d) {
    final route = engine.routing
        .where((p) =>
            p['destination'] == d['id'] &&
            p['key'] == d['key'] &&
            p['strip'] == d['strip'] &&
            (p['target'] ?? '') == d['target'])
        .firstOrNull;
    if (route == null ||
        route['group'] is! String ||
        route['index'] is! int ||
        route['label'] is! String) {
      return null;
    }
    final group = route['group'] as String;
    final index = route['index'] as int;
    if (group.isEmpty && index == 0 && route['label'] == '-') return route;
    final allowed = _list(d['source_groups']).whereType<Map>().any((g) =>
        g['key'] == group &&
        g['count'] is int &&
        index > 0 &&
        index <= (g['count'] as int));
    // Display and command expectation must describe the same source socket.
    final parts = (route['label'] as String).split(' ');
    if (!allowed ||
        parts.length != 2 ||
        parts.first != group ||
        int.tryParse(parts.last) != index) {
      return null;
    }
    return route;
  }

  // Capture identity, session, access policy and current state together. A stale
  // callback cannot silently retarget after reconnect, reselect or a desk edit.
  String? _identity(Map? d) {
    if (d == null || engine.routingCaps['epoch'] is! int) return null;
    final route = _route(d);
    if (route == null ||
        (d['output'] == true
            ? route['authority'] != 'verified' || route['guard'] is! Map
            : route['authority'] != 'provider_display')) {
      return null;
    }
    return jsonEncode([
      _sequence,
      engine.session,
      engine.driver,
      engine.routingCaps['epoch'],
      app.controlAccessEpoch,
      d['id'],
      d['key'],
      d['strip'],
      d['source_groups'],
      route['group'],
      route['index'],
      route['guard'],
    ]);
  }

  @override
  bool get canPatch =>
      _canEdit(_selected) &&
      _selection != null &&
      _selection == _identity(_selected);

  bool _canEdit(Map? d) =>
      d != null &&
      !isDisposed &&
      routingSupported &&
      engine.connected &&
      _identity(d) != null &&
      app.accessFamilyAllowed(d['output'] == true
          ? AccessFamily.outputRouting
          : AccessFamily.inputRouting) &&
      _membersAllowed(d);

  bool _membersAllowed(Map? d) {
    if (d == null) return false;
    if (d['output'] != true) {
      final reviewed = app.reviewedInputAllowed(_route(d));
      if (reviewed != null) return reviewed;
      if (engine.locks.containsKey(d['strip'])) return false;
    }
    if (!app.accessTargetAllowed(d['key'] as String)) return false;
    if (d['output'] == true) return _controlsFor(d, _route(d)) != null;
    // Backend owns provider control_members. Conservatively protect both sides
    // while stereo state is linked or unknown, including peer local limits.
    final pair =
        engine.stereoPairs.where((p) => p.contains(d['strip'])).firstOrNull;
    if (pair == null ||
        pair.every((ch) => engine.params[ch]?['link'] == false)) {
      return true;
    }
    return pair.every((ch) {
      final key = engine.strips.where((s) => s.ch == ch).firstOrNull?.key;
      return key != null &&
          app.accessTargetAllowed(key) &&
          !engine.locks.containsKey(ch);
    });
  }

  @override
  bool get canClear => canPatch && _selected?['clearable'] == true;
  @override
  void selectTarget(String value) {
    if (!targets.any((t) => t.key == value)) return;
    _sequence++;
    _target = value;
    _sel = null;
    _selection = null;
    notifyListeners();
  }

  String _stripName(Map d) =>
      engine.strips
          .where((s) => s.key == d['key'] && s.ch == d['strip'])
          .map(engine.givenName)
          .where((n) => n.isNotEmpty)
          .firstOrNull ??
      d['label'] as String;

  // Collapse a shared bank only when every member advertises the same
  // projection and selected source. Stored patches stay independent.
  List<Map> _sharedRows(Map d) {
    if (d['output'] == true) return [d];
    final route = _route(d);
    final members = inputRouteMembers(route);
    if (members == null || members.length < 2) return [d];
    final rows = <Map>[];
    for (final member in members) {
      final other = _destination(member);
      if (other == null) return [d];
      final peer = _route(other);
      final scope = inputRouteMembers(peer);
      if (scope == null || scope.length != members.length ||
          !scope.toSet().containsAll(members) ||
          peer?['group'] != route?['group'] || peer?['index'] != route?['index']) {
        return [d];
      }
      rows.add(other);
    }
    return rows..sort((a, b) => (a['strip'] as int).compareTo(b['strip'] as int));
  }

  String _name(Map d) => _sharedRows(d).map(_stripName).join(' / ');

  String _sourceLabel(Map? route, {Map? destination}) {
    if (route == null) return 'Unknown';
    final group = route['group'] as String;
    final index = (route['index'] as num).toInt();
    if (group.isEmpty && index == 0) return '-';
    final groups = destination == null ? _groups : _sourceGroups(destination);
    final descriptor = groups.where((g) => g['key'] == group).firstOrNull;
    final options = _list(descriptor?['options']);
    final label = descriptor?['label'] as String? ?? group;
    final name =
        index > 0 && index <= options.length && options[index - 1] is String
            ? options[index - 1] as String
            : descriptor?['count'] == 1 ? label : '$label $index';
    return destination?['output'] == true
        ? name
        : engine.withSocket(name, group, index);
  }

  RouteStrip _strip(Map d) {
    final route = _route(d);
    final controls = _controlsFor(d, route) ?? const [];
    final tap = controls.where((c) => c.id == 'tap').firstOrNull;
    return RouteStrip(
      strip: d['strip'] as int,
      id: d['id'] as String,
      name: _name(d),
      src: _sourceLabel(route, destination: d),
      sourceKey: route == null
          ? null
          : (route['group'] as String, (route['index'] as num).toInt()),
      tapLabel: tap?.valueLabel,
      modes: _sourceGroups(d).any((g) => g['mode'] == true)
          ? _tilesFor(d, modesOnly: true)
          : const [],
      hasOptions:
          (d['clearable'] == true || controls.any((c) => !c.readOnly)) &&
              _canEdit(d),
    );
  }

  @override
  List<RouteStrip> get strips => [
        for (final d in _destinations)
          if (_sharedRows(d).first['id'] == d['id']) _strip(d),
      ];
  @override
  String groupLabel(String group) =>
      _groups.where((g) => g['key'] == group).firstOrNull?['label']
          as String? ??
      group;
  @override
  List<String> get groups => [for (final g in _groups) g['key'] as String];
  @override
  String get group =>
      groups.contains(_group) ? _group : groups.firstOrNull ?? '';
  @override
  int? get selectedStrip => _selected == null ? null : _sel;
  @override
  String get selectedName => _selected == null ? '' : _name(_selected!);

  @override
  List<RouteSrcTile> get srcTiles =>
      allSrcTiles.where((tile) => tile.group == group).toList();

  @override
  List<RouteSrcTile> get allSrcTiles {
    final d = _selected ?? _destinations.firstOrNull;
    return d == null ? const [] : _tilesFor(d);
  }

  List<RouteSrcTile> _tilesFor(Map d, {bool modesOnly = false}) {
    final current = _route(d);
    final identity = _identity(d);
    final policy = mixerProviderPolicy(engine.driver);
    final result = <RouteSrcTile>[];
    for (final descriptor in _sourceGroups(d)) {
      final mode = descriptor['mode'] == true;
      if (modesOnly && !mode) continue;
      final group = descriptor['key'] as String;
      final count = descriptor['count'] as int;
      final options = _list(descriptor['options']);
      final missing = _list(descriptor['unavailable']);
      for (var i = 1; i <= count; i++) {
        final selected = current?['group'] == group && current?['index'] == i;
        // This mixer has no such connector. Show it only while it is selected.
        if (missing.contains(i) && !selected) continue;
        if (mode &&
            (i > options.length ||
                options[i - 1] is! String ||
                (options[i - 1] as String).trim().isEmpty)) {
          continue;
        }
        result.add(RouteSrcTile(
          label: _sourceLabel({'group': group, 'index': i}, destination: d),
          batchLabel: mode ? policy.commonModeLabel(group, i) : null,
          group: group,
          index: i,
          mode: mode,
          normal: mode && policy.normalRouteMode(group) == i,
          operationKey: identity,
          current: selected,
        ));
      }
    }
    return List.unmodifiable(result);
  }
  @override
  void selectStrip(int strip) {
    final d = _destination(strip);
    if (d == null) return;
    _sequence++;
    _sel = strip;
    _selection = _identity(d);
    notifyListeners();
  }

  bool _write(Map<String, Object>? source) {
    final d = _selected;
    if (!canPatch || d == null || (source == null && !canClear)) return false;
    send(
      jsonEncode({
        'cmd': 'route_patch',
        'driver': engine.driver,
        'epoch': engine.routingCaps['epoch'],
        'destination': d['id'],
        'expected': _route(d)!['label'],
        if (_route(d)!['guard'] != null) 'guard': _route(d)!['guard'],
        'source': source,
      }),
    );
    // Require a fresh selection before another operation, without optimistic
    // authority or treating an unrelated event as an acknowledgement.
    _selection = null;
    notifyListeners();
    return true;
  }

  @override
  bool patch(RouteSrcTile tile) {
    if (tile.operationKey == null ||
        tile.operationKey != _selection ||
        !allSrcTiles.any(
          (t) =>
              t.group == tile.group &&
              t.index == tile.index &&
              t.operationKey == tile.operationKey,
        )) {
      return false;
    }
    return _write({'group': tile.group, 'index': tile.index});
  }

  bool _sourceAllowed(Map d, RouteSrcTile source) =>
      _list(d['source_groups']).whereType<Map>().any((g) =>
          g['key'] == source.group &&
          g['count'] is int &&
          source.index > 0 &&
          source.index <= (g['count'] as int));

  @override
  List<RouteChange>? planMappings(List<(int, RouteSrcTile)> mappings) {
    final plan = <RouteChange>[];
    final seen = <int>{};
    for (final (strip, source) in mappings) {
      final d = _destination(strip);
      if (d == null || !_sourceAllowed(d, source) ||
          _sharedRows(d).any((row) => !seen.add(row['strip'] as int))) {
        return null;
      }
      // A row that already matches is part of the review. Keep its
      // identity through every subsequent write, but never send a no-op.
      if (!_canEdit(d)) return null;
      final identity = _identity(d);
      if (identity == null) return null;
      final resolved = _tilesFor(d)
          .where((t) => t.group == source.group && t.index == source.index)
          .singleOrNull;
      if (resolved == null) return null;
      plan.add(RouteChange(_strip(d), resolved, identity));
    }
    return List.unmodifiable(plan);
  }

  @override
  bool planIsCurrent(List<RouteChange> plan) =>
      !isDisposed &&
      plan.every((change) {
        final d = _destination(change.destination.strip);
        return d != null &&
            d['id'] == change.destination.id &&
            _canEdit(d) &&
            _sourceAllowed(d, change.source) &&
            _identity(d) == change.guard;
      });

  @override
  Future<RouteProgress> applyPlan(List<RouteChange> plan,
      {required bool Function() stopped,
      required ValueChanged<int> onProgress}) async {
    final reviewed = plan.toList();
    final plane = target;
    final sequence = _sequence;
    var applied = 0;
    RouteProgress interrupted() => RouteProgress(applied, 'Routing changed');
    try {
      for (final (index, step) in plan.indexed) {
        if (!step.changes) continue;
        if (stopped()) return RouteProgress(applied, 'Stopped');
        if (plane != target || !planIsCurrent(reviewed)) return interrupted();
        final result = await app.applyRouteStep(plane, step.destination.id, [
          for (final row in reviewed) _wireRow(row),
        ]);
        if (result != null) return RouteProgress(applied, result);
        applied++;
        onProgress(applied);
        if (isDisposed || plane != target || sequence != _sequence) {
          return interrupted();
        }
        // Advance just the acknowledged row. A different change anywhere
        // else in the selection invalidates the rest of the operator review.
        final current = _destination(step.destination.strip);
        final fresh = _identity(current);
        if (current == null || current['id'] != step.destination.id ||
            fresh == null || !_strip(current).isRoutedFrom(step.source)) {
          return interrupted();
        }
        reviewed[index] = RouteChange(_strip(current), step.source, fresh);
        if (!planIsCurrent(reviewed)) return interrupted();
      }
      return RouteProgress(applied);
    } finally {
      if (!isDisposed && _sequence == sequence) {
        _sequence++;
        _selection = null;
        notifyListeners();
      }
    }
  }

  Map<String, Object> _wireRow(RouteChange change) {
    final route = _route(_destination(change.destination.strip)!)!;
    return {
      'destination': change.destination.id,
      'expected': route['label'] as String,
      if (route['guard'] != null) 'guard': route['guard'] as Object,
      'source': {'group': change.source.group, 'index': change.source.index},
    };
  }

  @override
  bool clearPatch(int strip, {String? operationKey}) {
    if (strip != _sel || operationKey == null || operationKey != _selection) {
      return false;
    }
    return _write(null);
  }
}
