part of 'app_store.dart';

// A capability on each applicable field opts a provider in. The two sides
// always participate in verification, even when one link policy is off.
class _PresetPair {
  const _PresetPair(
    this.channel,
    this.key,
    this.fields,
    this.shared,
    this.context,
    this.cue,
  );
  final int channel;
  final String key;
  final Set<String> fields;
  final Set<String> shared;
  final String context;
  final String? cue;

  void verify(ProcessorPresetTarget target, Map<String, dynamic> snapshot) {
    const message = 'Input pair changed. Reopen presets.';
    final peer = snapshot['pair'];
    final owner = snapshot['engine_context'];
    if (peer is! Map ||
        peer['ch'] != channel ||
        peer['identity'] is! Map ||
        owner is! Map ||
        owner['pair'] is! Map ||
        owner['pair']['members'] is! List ||
        !listEquals(owner['pair']['members'] as List, [
          target.channel,
          channel,
        ])) {
      throw StateError(message);
    }
    final coupled = peer['shared'];
    if (coupled is! List ||
        coupled.length != shared.length ||
        !setEquals(coupled.toSet(), shared)) {
      throw StateError(message);
    }
    Map<String, Object> block(Object? rows) {
      if (rows is! List || rows.length != fields.length) {
        throw StateError(message);
      }
      final values = <String, Object>{};
      for (final row in rows) {
        if (row is! Map ||
            row['id'] is! String ||
            !fields.contains(row['id']) ||
            values.containsKey(row['id']) ||
            row['revision'] is! int ||
            !ps.validValue(row['value'])) {
          throw StateError(message);
        }
        values[row['id'] as String] = row['value'] as Object;
      }
      return values;
    }

    final left = block(snapshot['rows']);
    final right = block(peer['rows']);
    if (shared.any((id) => left[id] != right[id])) {
      throw StateError('Check both linked inputs.');
    }
  }
}

extension _PairedPresetRows on _AppStoreContext {
  /// What the mixer says about [field] in presets for a linked pair.
  Map<Object?, Object?>? _pairedPresetRow(String field) {
    final rows = engine.parameterMetadata[field]?['presentations'];
    if (rows is! List) return null;
    return rows
        .whereType<Map<Object?, Object?>>()
        .where((r) => r['paired_preset'] == true)
        .singleOrNull;
  }
}

extension _InputPresetPairs on _AppStorePresets {
  _PresetPair? _readPresetPair(int channel, ProcessorPresetKind kind,
      {bool processing = false}) {
    final pair = engine.stereoPairs
        .where((p) => p.contains(channel))
        .singleOrNull;
    if (pair == null ||
        pair.length != 2 ||
        pair.any(
          (member) =>
              engine.params[member]?['link'] != true ||
              _presetVerifiedFields[member]?.contains('link') != true ||
              ps.isPending(_maps, member, 'link'),
        )) {
      return null;
    }
    final peer = pair.where((member) => member != channel).singleOrNull;
    final other = engine.strips.where((s) => s.ch == peer).singleOrNull;
    final selected = engine.strips.where((s) => s.ch == channel).singleOrNull;
    if (peer == null ||
        other == null ||
        selected == null ||
        other.key.isEmpty ||
        selected.key == other.key ||
        _presetFamily(channel)?['key'] != _presetFamily(peer)?['key']) {
      return null;
    }
    final fields = <String>{};
    final shared = <String>{};
    final policies = <Object, _InputScope>{};
    for (final field in engine.supportedParams) {
      final included = processing
          ? channelProcessingField(field)
          : _presetProcessorField(kind, field);
      if (!included || !_stripParamApplies(channel, field)) {
        continue;
      }
      final row = _pairedPresetRow(field);
      if (row == null ||
          (processing && row['paired_channel'] != true) ||
          !_stripParamApplies(peer, field)) {
        return null;
      }
      final descriptor = row['linked_control'];
      if (descriptor == null) {
        // The recall sets both sides of the pair.
        fields.add(field);
        shared.add(field);
        continue;
      }
      if (descriptor is! Map) return null;
      final id = (
        descriptor['mode'],
        descriptor['target'],
        descriptor['control'],
        descriptor['shared'],
        descriptor['independent'],
      );
      final policy = policies[id] ?? _inputScope(channel, field);
      if (policy == null ||
          !policy.native ||
          !policy.members.contains(channel)) {
        return null;
      }
      policies[id] = policy;
      fields.add(field);
      if (policy.members.contains(peer)) shared.add(field);
    }
    if (fields.isEmpty) return null;
    final coupled = shared.where((f) => processing || processorPresetField(kind, f));
    final peerLabel = engine.placeOf(other);
    final selectedLabel = engine.placeOf(selected);
    final cue = coupled.isEmpty
        ? null
        : coupled.every((f) => f.startsWith('hpf_'))
        ? 'Low cut + $peerLabel'
        : !processing && kind == ProcessorPresetKind.eq &&
              fields.contains('hpf_freq') &&
              !shared.contains('hpf_freq')
        ? 'EQ + $peerLabel · Low cut $selectedLabel'
        : '$selectedLabel + $peerLabel';
    final context = jsonEncode([
      engine.syncEpoch,
      controlAccessEpoch,
      [channel, selected.key, selected.name],
      [peer, other.key, other.name],
      for (final p in policies.values) [p.members, p.generation, p.revision],
      for (final route in engine.routing)
        if (pair.contains(route['strip']) &&
            (route['key'] == selected.key || route['key'] == other.key))
          [route['destination'], route['group'], route['index']],
    ]);
    return _PresetPair(peer, other.key, fields, shared, context, cue);
  }
}
