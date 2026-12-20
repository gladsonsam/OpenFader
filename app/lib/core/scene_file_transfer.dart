part of 'scene_file.dart';

Set<String> _transferIds(Object? raw) {
  if (raw is! List ||
      raw.any((id) => id is! String || id.trim().isEmpty) ||
      raw.toSet().length != raw.length) {
    throw _invalid;
  }
  return Set<String>.unmodifiable(raw.cast<String>());
}

/// A complete provider-defined group of editable values. A relative slot
/// takes the channel identity from the other file.
class SceneTransferSlot {
  final String key;
  final String processor;
  final String label;
  final Set<String> fieldIds;
  // Absolute channel controls absent from the relative file. These never
  // form part of the transferred fields, even when they differ.
  final Map<String, String> preserved;
  final bool relative;
  final String? sourceReason;

  const SceneTransferSlot._(
    this.key,
    this.processor,
    this.label,
    this.fieldIds,
    this.preserved,
    this.relative,
    this.sourceReason,
  );

  factory SceneTransferSlot._parse(Object? raw) {
    if (raw is! Map<String, dynamic>) throw _invalid;
    final key = raw['key'];
    final processor = raw['processor'];
    final label = raw['label'];
    final ids = _transferIds(raw['field_ids']);
    final preserved = raw.containsKey('preserved')
        ? raw['preserved']
        : const <String, dynamic>{};
    final relative = raw['relative'];
    final allowed = raw['can_source'];
    final reason = raw['source_reason'];
    if (key is! String ||
        key.isEmpty ||
        processor is! String ||
        processor.isEmpty ||
        label is! String ||
        label.trim().isEmpty ||
        ids.isEmpty ||
        raw['field_count'] != ids.length ||
        relative is! bool ||
        preserved is! Map<String, dynamic> ||
        (relative && preserved.isNotEmpty) ||
        preserved.entries.any(
          (e) =>
              e.key.trim().isEmpty ||
              ids.contains(e.key) ||
              e.value is! String ||
              (e.value as String).trim().isEmpty,
        ) ||
        allowed is! bool ||
        (allowed
            ? reason != null
            : reason is! String || reason.trim().isEmpty)) {
      throw _invalid;
    }
    return SceneTransferSlot._(
      key,
      processor,
      label,
      ids,
      Map<String, String>.unmodifiable(preserved),
      relative,
      reason as String?,
    );
  }

  static List<SceneTransferSlot> _read(
    Object? raw,
    Map<(String, String), Map<String, dynamic>> editable,
  ) {
    if (raw is! List) throw _invalid;
    final seen = <(String, String)>{};
    return List.unmodifiable(
      raw.map((item) {
        final slot = SceneTransferSlot._parse(item);
        // The transfer command names one absolute target. Multiple
        // relative groups would require an additional selector.
        if ((slot.relative && raw.length != 1) ||
            !seen.add((slot.key, slot.processor)) ||
            slot.fieldIds
                .followedBy(slot.preserved.keys)
                .any((id) => !editable.containsKey((slot.key, id)))) {
          throw _invalid;
        }
        return slot;
      }),
    );
  }

  bool _sameFields(SceneTransferSlot other) =>
      processor == other.processor &&
      fieldIds.length == other.fieldIds.length &&
      fieldIds.containsAll(other.fieldIds);
}

/// A single proposed transfer. The source and destination are immutable
/// editor snapshots, never references to a mixer or writable file handles.
class SceneFileTransfer {
  final SceneFileReport source;
  final SceneFileReport destination;
  final SceneTransferSlot from;
  final SceneTransferSlot to;

  const SceneFileTransfer._(this.source, this.destination, this.from, this.to);

  SceneTransferSlot get channel => from.relative ? to : from;

  static List<SceneFileTransfer> choices(
    SceneFileReport source,
    SceneFileReport destination,
  ) {
    if (source.format.provider != destination.format.provider ||
        !destination.format.transferFrom.contains(source.format.format)) {
      throw _invalid;
    }
    final choices = <SceneFileTransfer>[];
    String? unavailable;
    for (final from in source.transferSlots) {
      for (final to in destination.transferSlots) {
        if (from.relative == to.relative || !from._sameFields(to)) continue;
        if (from.sourceReason != null) {
          unavailable ??= from.sourceReason;
          continue;
        }
        choices.add(SceneFileTransfer._(source, destination, from, to));
      }
    }
    if (choices.isEmpty) {
      throw SceneFileException(
        unavailable ?? 'No matching processor and key filter.',
      );
    }
    return choices;
  }

  Map<String, dynamic> action() => {
    'op': 'transfer',
    'provider': destination.format.provider,
    'format': destination.format.format,
    'text': destination.text,
    'source': {
      'provider': source.format.provider,
      'format': source.format.format,
      'text': source.text,
    },
    'key': channel.key,
  };

  /// Verify the complete typed change set. Return only those values so the
  /// editor can reapply them on top of its untouched original and prior edits.
  Map<(String, String), Object> verify(Object? raw) {
    final report = SceneFileReport.parse(destination.format, raw);
    final metadata = (raw as Map<String, dynamic>)['transfer'];
    final slot = SceneTransferSlot._parse(metadata);
    if (metadata['source_format'] != source.format.format ||
        slot.relative ||
        slot.key != channel.key ||
        !slot._sameFields(channel) ||
        slot.preserved.length != channel.preserved.length ||
        slot.preserved.entries.any(
          (e) => channel.preserved[e.key] != e.value,
        ) ||
        report.fields.length != destination.fields.length ||
        report.lineCount != destination.lineCount) {
      throw _invalid;
    }
    final incoming = {
      for (final field in source.fields)
        if (field['key'] == from.key && from.fieldIds.contains(field['id']))
          (to.key, field['id'] as String): field['value'] as Object,
    };
    final changes = {
      for (final row in report.changes)
        (row['key'] as String, row['id'] as String): row,
    };
    final updates = <(String, String), Object>{};
    for (final (i, field) in destination.fields.indexed) {
      final key = (field['key'] as String, field['id'] as String);
      final expected = incoming[key] ?? field['value'];
      final after = report.fields[i];
      if (after['key'] != key.$1 ||
          after['id'] != key.$2 ||
          after['line'] != field['line'] ||
          after['path'] != field['path'] ||
          after['value'] != expected) {
        throw _invalid;
      }
      if (expected == field['value']) continue;
      // The report parser already checks the destination value and address.
      if (changes[key]?['from'] != field['value']) throw _invalid;
      updates[key] = expected;
    }
    if (updates.length != changes.length) throw _invalid;
    return updates;
  }
}
