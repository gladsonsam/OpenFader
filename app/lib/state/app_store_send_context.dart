part of 'app_store.dart';

typedef _SendRoute = ({
  int epoch,
  String from,
  String to,
  int generation,
  int sourceRevision,
  int targetRevision,
  int assignmentRevision,
});

/// A shared send may move both source strips and both bus leaves in one
/// gesture. A stereo return is already one strip. A pan is local to its
/// source even when both buses must authorize it.
extension _SendContext on _AppStoreContext {
  static final _sendId = RegExp(r'^send([1-9]\d*)_(\w+)$');

  Map? _sendProfile(int ch, String field) {
    if (!field.startsWith('send') || _explicitStripScope(ch, field) != null) {
      return null;
    }
    final rows = engine.parameterMetadata[field]?['presentations'];
    if (rows is! List) return null;
    final profiles = rows.whereType<Map>().where((r) => r.containsKey('send_fields'));
    if (profiles.isEmpty) return null;
    return profiles.singleOrNull ?? const {};
  }

  _MixSend? _sendRoute(int slot) {
    final address = _sendDestination(slot);
    return address == null ? null : _routes[address.$2 ?? address.$1];
  }

  String _modeIdentity(_InputScope scope) =>
      jsonEncode([scope.mode, scope.generation, scope.revision]);

  DestinationControlVm? _sendMode(int slot, [_MixSend? route]) {
    route ??= _sendRoute(slot);
    final target = route?.target ?? _sendDestination(slot)?.$1;
    if (target == null) return null;
    final mode = route?.destination['mode_control'];
    if (route?.reviewed == true && (mode is! Map || mode['id'] is! String)) {
      return null;
    }
    final epoch = engine.syncEpoch;
    if (epoch == null) return null;
    final destination = engine.destinationControls
        .where(
          (row) => mode is Map
              ? row.target == target && row.id == mode['id']
              : (row.surface == 'bus_link' || row.surface == 'bus_link_state') &&
                  row.members.contains(target) ||
              row.surface == 'fx' && row.id == 'insert_mode' && row.target == target,
        )
        .singleOrNull;
    if (destination == null ||
        destination.epoch != epoch ||
        !destination.available ||
        destination.authority != 'verified' ||
        destination.generation == null ||
        destination.revision == null ||
        _destinationHasPending(destination.target) ||
        destination.value == null ||
        mode == null && destination.value != 0 && destination.value != 1) {
      return null;
    }
    return destination;
  }

  String? _inactiveSendMode(int slot) {
    final control = _sendMode(slot);
    return control != null && control.surface == 'fx' && control.value == 1
        ? control.valueLabel
        : null;
  }

  _InputScope? _sendScope(int ch, String field, _InputScope source, Map profile) {
    final match = _sendId.firstMatch(field);
    final epoch = engine.syncEpoch;
    final leaves = profile['send_fields'];
    final control = profile['linked_control'];
    if (match == null ||
        epoch == null ||
        control is! Map ||
        leaves is! List ||
        !const ['shared', 'independent'].contains(control['mode']) ||
        leaves.any((id) => id is! String || id.isEmpty) ||
        leaves.toSet().length != leaves.length ||
        leaves.isNotEmpty && !leaves.contains(match[2])) {
      return null;
    }
    final slot = int.parse(match[1]!);
    final route = _sendRoute(slot);
    final destination = _sendMode(slot, route);
    if (destination == null) return null;
    final reviewed = route != null && route.reviewed;
    if (reviewed && !route.active(destination)) return null;
    final paired = !reviewed && destination.surface != 'fx' && destination.value == 1;
    final independent = control['mode'] == 'independent';
    final fields = <String>[];
    if (paired && !independent) {
      if (destination.members.length != 2) return null;
      for (final key in destination.members) {
        final peer = _routes[key];
        if (peer == null) return null;
        final id = 'send${peer.slot}_${match[2]}';
        final row = _sendProfile(ch, id);
        if (row?['send_fields'] is! List || !listEquals(row!['send_fields'] as List, leaves)) {
          return null;
        }
        fields.add(id);
      }
      if (fields.toSet().length != 2 || !fields.contains(field)) return null;
    } else {
      fields.add(field);
    }
    return (
      members: source.members,
      native: true,
      fields: fields,
      paired: paired,
      witnesses: leaves.cast<String>(),
      mode: reviewed ? destination.target : null,
      route: null,
      generation: destination.generation,
      revision: destination.revision,
    );
  }

  // Individually granted returns have two independent rack rows. The
  // assignment controls share a revision, including changed-back selectors.
  _InputScope? _returnScope(String key, String field, _InputScope source) {
    final match = _sendId.firstMatch(field);
    if (match == null) return source;
    final route = _sendRoute(int.parse(match[1]!));
    final mode = route?.destination['mode_control'];
    if (route == null || mode is! Map || mode['assignment'] == null) return source;
    final epoch = engine.syncEpoch;
    final id = mode['id'], selector = mode['assignment'];
    if (epoch == null || id is! String || selector is! String ||
        source.native || source.members.length != 1) {
      return null;
    }
    DestinationControlVm? from, to;
    int? generation, assignments;
    for (final row in engine.destinationControls) {
      if (row.id == selector) {
        if (row.epoch != epoch || row.revision == null || row.generation == null ||
            assignments != null && assignments != row.revision ||
            generation != null && generation != row.generation) {
          return null;
        }
        assignments = row.revision;
        generation = row.generation;
      } else if (row.id == id) {
        if (row.target == route.target) to = row;
        if (row.members.contains(key)) {
          if (from != null) return null;
          from = row;
        }
      }
    }
    bool ready(DestinationControlVm row) =>
        row.epoch == epoch && row.generation == generation &&
        row.revision != null && row.available && row.authority == 'verified' &&
        !_destinationHasPending(row.target);
    if (from == null || to == null || from.target == to.target ||
        generation == null || assignments == null || !ready(from) || !ready(to)) {
      return null;
    }
    return (
      members: source.members,
      fields: source.fields,
      native: false,
      paired: null,
      witnesses: const [],
      mode: null,
      generation: generation,
      revision: to.revision,
      route: (
        epoch: epoch, from: from.target, to: to.target, generation: generation,
        sourceRevision: from.revision!, targetRevision: to.revision!,
        assignmentRevision: assignments,
      ),
    );
  }

  // Bind menus and typed entries to the exact participants at open. Hot
  // drags do not need a review snapshot and compare only the live scope.
  ({Object context, bool paired})? _sendEditContext(int ch, String field) {
    final scope = _inputScope(ch, field);
    if (scope == null || scope.paired == null && scope.route == null) return null;
    // Level changes use strip notifiers and need no structural rebuild.
    // The choice menu captures that separate value when it actually opens.
    final before = jsonEncode([
      for (final member in scope.members)
        for (final leaf in scope.fields)
          if (scope.witnesses.isEmpty)
            [_maps.confirmed[member]?[leaf], ps.optimisticValue(_maps, member, leaf)]
          else
            for (final name in scope.witnesses.where((id) => id != 'level'))
              _maps.confirmed[member]?['${leaf.split('_').first}_$name'],
    ]);
    return (
      context: (
        engine.syncEpoch,
        field,
        scope.members.join(','),
        scope.fields.join(','),
        scope.paired,
        scope.route,
        scope.generation,
        scope.revision,
        before,
      ),
      paired: scope.members.length > 1,
    );
  }

  // A tap or subgroup assignment can reveal a dormant mix. Include the
  // stored values even when the corresponding controls are currently hidden.
  String? _sendSnapshot(_InputScope scope) {
    final rows = <String, Map<String, Object>>{};
    final first = <String, Object>{};
    for (final member in scope.members) {
      final row = <String, Object>{};
      for (final target in scope.fields) {
        if (!_accessParamAllowed(member, target)) return null;
        final prefix = target.split('_').first;
        for (final leaf in scope.witnesses) {
          final id = '${prefix}_$leaf';
          final v = _maps.confirmed[member]?[id];
          if (!_stripParamApplies(member, id) ||
              !engine.valueKnown(member, id) ||
              _presetVerifiedFields[member]?.contains(id) != true ||
              _presetEditingBlocked(member, id) ||
              ps.isPending(_maps, member, id) ||
              !(v is bool || v is num && v.isFinite)) {
            return null;
          }
          if (first.putIfAbsent(leaf, () => v as Object) != v) return null;
          row[id] = v as Object;
        }
      }
      rows['$member'] = row;
    }
    return jsonEncode(rows);
  }
}
