import 'dart:convert';
import 'dart:math';

import 'package:crypto/crypto.dart';

import 'channel_clipboard.dart' show channelProcessingField;
import 'processor_presets.dart';
import 'send_receipt.dart' show SendReceipt;

enum ChannelSegment {
  eq('EQ'),
  hpf('Low cut'),
  gate('Gate'),
  compressor('Comp');

  const ChannelSegment(this.label);
  final String label;
}

const kChannelPresetMaxNameLength = kProcessorPresetMaxNameLength;
String? validateChannelPresetName(String name) =>
    validateProcessorPresetName(name);

const _invalid = FormatException('This channel preset cannot be read.');
const _maxFields = 256;
final _token = RegExp(r'^[a-zA-Z0-9_.-]{1,64}$');
final _fingerprint = RegExp(r'^[0-9a-f]{64}$');
final _id = RegExp(r'^[a-zA-Z0-9_-]{22}$');

ChannelSegment _segment(Object? name) =>
    ChannelSegment.values.where((s) => s.name == name).singleOrNull ??
    (throw _invalid);

bool _value(Object? value) =>
    value is bool || SendReceipt.number(value) != null;

/// One spelling for a number. A browser keeps no difference between `1` and
/// `1.0`, so the fingerprint would be another one there.
Object? _plain(Object? value) => switch (value) {
  final num n when n.isFinite && n.abs() < 1e15 && n == n.truncateToDouble() =>
    n.toInt(),
  Map() => {for (final entry in value.entries) entry.key: _plain(entry.value)},
  List() => [for (final item in value) _plain(item)],
  _ => value,
};

String _digest(Object? value) =>
    sha256.convert(utf8.encode(jsonEncode(_plain(value)))).toString();

/// The values that each list of choices of a setting offers, in their order.
/// Their names can change without a word, the values cannot.
List<List<num>> _choices(Map param) {
  final all = <List<num>>[];
  final lists = param['presentations'] ?? const [];
  if (lists is! List) throw _invalid;
  for (final list in lists) {
    final choices = list is Map ? list['choices'] ?? const [] : null;
    if (choices is! List) throw _invalid;
    if (choices.isEmpty) continue;
    all.add([
      for (final choice in choices)
        if (choice case {'value': final num value} when value.isFinite)
          value
        else
          throw _invalid,
    ]);
  }
  return all;
}

/// Read exactly one current, provider-segmented channel block. Coupling,
/// endpoint and lock witnesses belong to a live review only. The fingerprint
/// covers what decides whether values fit: the settings, their kinds, ranges
/// and choices, and the segment each belongs to. It has no names in it, so
/// that another word never hides a saved preset.
final class ChannelPresetScope {
  final String driver, family, domain;
  final Map<String, ChannelSegment> _fields;
  final Map<String, Object> values;
  final Set<ChannelSegment> segments;
  final Map<String, ({String kind, num? min, num? max})> _limits;

  ChannelPresetScope._(
    this.driver,
    this.family,
    this.domain,
    this._fields,
    Map<String, Object> values,
    this._limits,
  ) : values = Map.unmodifiable(values),
      segments = Set.unmodifiable(
        ChannelSegment.values.where(_fields.values.contains),
      );

  factory ChannelPresetScope.fromSnapshot(
    ProcessorPresetTarget target,
    Map<String, dynamic> snapshot,
    Iterable<String> fields,
  ) {
    final ids = fields.toSet();
    final context = snapshot['engine_context'];
    final rows = snapshot['rows'];
    final descriptors = snapshot['domain'];
    if (snapshot['processor'] != 'channel_processing' ||
        snapshot['provider'] != target.driver ||
        snapshot['ch'] != target.channel ||
        context is! Map ||
        context['key'] != target.key ||
        context['driver'] != target.driver ||
        context['params'] is! List ||
        ids.isEmpty ||
        ids.length > _maxFields ||
        ids.length != fields.length ||
        rows is! List ||
        rows.length != ids.length ||
        descriptors is! List ||
        descriptors.length != ids.length) {
      throw _invalid;
    }
    final metadata = <String, Map>{};
    for (final param in context['params'] as List) {
      if (param is! Map || param['id'] is! String) throw _invalid;
      final id = param['id'] as String;
      if (!ids.contains(id)) continue;
      if (metadata.containsKey(id)) throw _invalid;
      metadata[id] = param;
    }
    final groups = <String, ChannelSegment>{};
    final limits = <String, ({String kind, num? min, num? max})>{};
    for (final row in descriptors) {
      if (row is! Map || row['id'] is! String) throw _invalid;
      final id = row['id'] as String;
      final meta = metadata[id];
      final kind = meta?['kind'];
      if (meta == null ||
          !channelProcessingField(id) ||
          groups.containsKey(id) ||
          kind is! String ||
          !const {'float', 'enum', 'bool'}.contains(kind) ||
          row['kind'] is! String ||
          (row['kind'] as String).toLowerCase() != kind) {
        throw _invalid;
      }
      final min = meta['min'], max = meta['max'];
      if (kind != 'bool' &&
          (min is! num ||
              max is! num ||
              !min.isFinite ||
              !max.isFinite ||
              min > max)) {
        throw _invalid;
      }
      limits[id] = (
        kind: kind,
        min: min is num ? min : null,
        max: max is num ? max : null,
      );
      groups[id] = _segment(row['segment']);
    }
    final values = <String, Object>{};
    for (final row in rows) {
      if (row is! Map || row['id'] is! String) throw _invalid;
      final id = row['id'] as String;
      if (!groups.containsKey(id) ||
          values.containsKey(id) ||
          !_value(row['value'])) {
        throw _invalid;
      }
      values[id] = row['value'] as Object;
    }
    final facts = [
      for (final id in ids.toList()..sort())
        [
          id,
          groups[id]!.name,
          limits[id]!.kind,
          limits[id]!.min,
          limits[id]!.max,
          _choices(metadata[id]!),
        ],
    ];
    final scope = ChannelPresetScope._(
      target.driver,
      target.family,
      _digest(facts),
      groups,
      values,
      limits,
    );
    if (!scope._valid(values)) throw _invalid;
    return scope;
  }

  bool _valid(Map<String, Object> values) => values.entries.every((entry) {
    final range = _limits[entry.key];
    final value = entry.value;
    if (range == null) return false;
    if (range.kind == 'bool') return value is bool;
    return value is num &&
        value >= range.min! &&
        value <= range.max! &&
        (range.kind != 'enum' || value == value.truncate());
  });

  bool matches(ChannelPresetScope other) =>
      other.driver == driver &&
      other.family == family &&
      other.domain == domain;

  bool fits(SavedChannelPreset saved) =>
      saved.driver == driver &&
      saved.family == family &&
      saved.domain == domain &&
      segments.containsAll(saved.segments) &&
      _valid(saved.values) &&
      _fields.entries.every(
        (entry) =>
            saved.values.containsKey(entry.key) ==
            saved.segments.contains(entry.value),
      );

  SavedChannelPreset capture(String name, Set<ChannelSegment> selection) {
    if (selection.isEmpty || !segments.containsAll(selection)) {
      throw StateError('Select available processing.');
    }
    final error = validateChannelPresetName(name);
    if (error != null) throw StateError(error);
    final random = Random.secure();
    return SavedChannelPreset.fromJson({
      'id': base64Url
          .encode(List.generate(16, (_) => random.nextInt(256)))
          .replaceAll('=', ''),
      'revision': 1,
      'name': name.trim(),
      'driver': driver,
      'family': family,
      'domain': domain,
      'segments': [for (final segment in selection) segment.name],
      'values': {
        for (final entry in _fields.entries)
          if (selection.contains(entry.value)) entry.key: values[entry.key],
      },
    });
  }

  /// Always merge into the destination's fresh full guard. Unsaved and
  /// deselected controls never come from the source channel.
  Map<String, Object> merge(
    SavedChannelPreset item,
    Set<ChannelSegment> selection,
  ) {
    if (selection.isEmpty ||
        !item.segments.containsAll(selection) ||
        !fits(item)) {
      throw StateError('Choose a compatible preset.');
    }
    return Map.unmodifiable({
      ...values,
      for (final entry in item.values.entries)
        if (selection.contains(_fields[entry.key])) entry.key: entry.value,
    });
  }
}

/// A compact, device-local subset. No source identity, link, active owner,
/// model address or approval survives capture.
final class SavedChannelPreset {
  final String id, name, driver, family, domain;
  final int revision;
  final Set<ChannelSegment> segments;
  final Map<String, Object> values;

  const SavedChannelPreset._(
    this.id,
    this.name,
    this.driver,
    this.family,
    this.domain,
    this.revision,
    this.segments,
    this.values,
  );

  factory SavedChannelPreset.fromJson(Object? value) {
    if (value is! Map || value.length != 8) throw _invalid;
    final id = value['id'], name = value['name'], driver = value['driver'];
    final family = value['family'],
        domain = value['domain'],
        revision = value['revision'];
    final raw = value['segments'], fields = value['values'];
    if (id is! String ||
        !_id.hasMatch(id) ||
        name is! String ||
        name.trim() != name ||
        validateChannelPresetName(name) != null ||
        driver is! String ||
        !_token.hasMatch(driver) ||
        family is! String ||
        !_token.hasMatch(family) ||
        domain is! String ||
        !_fingerprint.hasMatch(domain) ||
        revision is! int ||
        revision < 1 ||
        revision > 0x7fffffff ||
        raw is! List ||
        raw.isEmpty ||
        raw.length > ChannelSegment.values.length ||
        fields is! Map ||
        fields.length < raw.length ||
        fields.length > _maxFields) {
      throw _invalid;
    }
    final selected = raw.map(_segment).toSet();
    if (selected.length != raw.length) throw _invalid;
    final values = <String, Object>{};
    for (final entry in fields.entries) {
      final field = entry.key;
      if (field is! String ||
          !channelProcessingField(field) ||
          !_value(entry.value)) {
        throw _invalid;
      }
      values[field] = entry.value as Object;
    }
    return SavedChannelPreset._(
      id,
      name,
      driver,
      family,
      domain,
      revision,
      Set.unmodifiable(ChannelSegment.values.where(selected.contains)),
      Map.unmodifiable(values),
    );
  }

  SavedChannelPreset renamed(String next) => SavedChannelPreset.fromJson({
    ...toJson(),
    'name': next.trim(),
    'revision': revision + 1,
  });

  Map<String, Object> toJson() => {
    'id': id,
    'name': name,
    'driver': driver,
    'family': family,
    'domain': domain,
    'revision': revision,
    'segments': [for (final segment in segments) segment.name],
    'values': values,
  };

  bool sameRecord(SavedChannelPreset other) =>
      jsonEncode(toJson()) == jsonEncode(other.toJson());
}
