part of 'app_store.dart';

typedef _LinkedEdit = ({
  ({Object context, bool paired}) identity,
  Object scope,
  Map<String, Map<String, Object>> rows,
  Object observed,
  Map<String, Object> expected,
});

/// Resolve a single gesture against the controls the provider says can move.
/// A linked strip's key source can still be independent of its peer's.
extension _LinkedEdits on _AppStoreContext {
  List<String>? _linkedEditFields(String field) {
    final rows = engine.parameterMetadata[field]?['presentations'];
    if (rows is! List) return null;
    final matches = rows.whereType<Map>().where(
      (row) => row.containsKey('linked_fields'),
    );
    if (matches.isEmpty) return null;
    final row = matches.singleOrNull;
    final fields = row?['linked_fields'];
    if (row?['linked_control'] is! Map ||
        fields is! List ||
        !fields.contains(field) ||
        fields.any((id) => id is! String || id.isEmpty) ||
        fields.toSet().length != fields.length) {
      return const [];
    }
    return fields.cast<String>();
  }

  _LinkedEdit? _linkedEdit(int ch, String field, List<String> fields,
      {bool settling = false}) {
    final epoch = engine.syncEpoch;
    final strip = engine.strips.where((s) => s.ch == ch).singleOrNull;
    if (fields.isEmpty ||
        !engine.connected ||
        !engine.capsReady ||
        epoch == null ||
        strip == null ||
        !engine.supportedParams.containsAll(fields)) {
      return null;
    }
    final links = engine.destinationControls.where(
      (control) =>
          (control.surface == 'bus_link' ||
              control.surface == 'bus_link_state') &&
          control.members.contains(strip.key),
    );
    final output = links.singleOrNull;
    List<int>? outputPair;
    bool? outputLinked;
    if (links.isNotEmpty || _presetFamily(ch)?['kind'] == 'bus') {
      if (output == null ||
          output.epoch != epoch ||
          !output.available ||
          output.authority != 'verified' ||
          output.generation == null ||
          output.revision == null ||
          _destinationHasPending(output.target) ||
          output.value != 0 && output.value != 1 ||
          output.members.length != 2) {
        return null;
      }
      outputPair = engine.strips
          .where((s) => output.members.contains(s.key))
          .map((s) => s.ch)
          .toList(growable: false);
      if (outputPair.toSet().length != 2 || !outputPair.contains(ch)) {
        return null;
      }
      outputLinked = output.value == 1;
    }
    final scope = _inputScope(
      ch,
      field,
      outputPair: outputPair,
      outputLinked: outputLinked,
    );
    final canLink = outputPair != null || _stripParamApplies(ch, 'link');
    if (scope == null ||
        canLink && !scope.native ||
        !scope.members.contains(ch)) {
      return null;
    }
    final linked =
        outputLinked ?? (canLink ? (engine.params[ch]?['link']) : false);
    if (linked is! bool) return null;

    final observed = _maps.confirmed[ch]?[field];
    if (observed == null) return null;
    final rows = <String, Map<String, Object>>{};
    for (final member in scope.members) {
      final target = engine.strips.where((s) => s.ch == member).singleOrNull;
      final holder = engine.locks[member];
      if (target == null ||
          !accessTargetAllowed(target.key) ||
          !_accessParamAllowed(member, field) ||
          holder != null && holder != engine.clientId ||
          _presetEditingBlocked(member, field)) {
        return null;
      }
      final row = <String, Object>{};
      for (final id in fields) {
        if (!_stripParamApplies(member, id)) continue;
        final value = _maps.confirmed[member]?[id];
        if (!(value is bool ||
                value is num && value.isFinite ||
                id == 'name' && value is String) ||
            !engine.valueKnown(member, id) ||
            _presetVerifiedFields[member]?.contains(id) != true ||
            ps.isPending(_maps, member, id)) {
          return null;
        }
        row[id] = value as Object;
      }
      if (!settling && row[field] != observed) return null;
      if (field == 'eq_on' && outputProcessingTarget != null) {
        final mode = mixerProviderPolicy(engine.driver).outputEqSelector(
          engine.destinationControls.where((r) => r.target == target.key),
        );
        if (mode == null || mode.active == null) return null;
        if (mode.active == OutputEqKind.graphic) {
          final selector = mode.control;
          if (selector.value == null ||
              selector.authority != 'verified' ||
              selector.value != outputEqSelector?.control.value ||
              !selector.members.contains(strip.key)) {
            return null;
          }
          row[selector.id] = selector.value!;
        }
      }
      rows[member.toString()] = row;
    }
    final members = jsonEncode(rows);
    final target = (
      connectionEpoch,
      controlAccessEpoch,
      epoch,
      strip.key,
      field,
      linked,
      scope.generation,
      scope.revision,
      output?.generation,
      output?.revision,
      field.startsWith('eq') ? _outputEqFor(strip.key)?.control : null,
    );
    return (
      identity: (
        paired: scope.members.length > 1,
        context: (target, members),
      ),
      scope: target,
      rows: rows,
      observed: observed,
      expected: {'epoch': epoch.toString(), 'link': linked, 'members': members},
    );
  }
}
